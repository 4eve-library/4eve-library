//! Volunteer preservation, opt-in (J-PRESERVE). A person who chooses to help keeps verified
//! copies of collections in a folder they choose, fetched from sources they name (a copy on
//! removable media or a node's bundle view) and authenticated with a trusted reference they
//! obtained separately; every file is checked before it is kept. Storage per collection and data
//! per update are capped, automatic updates run only while the app is open, on the schedule chosen
//! and outside quiet hours, and each collection can be paused, checked or stopped. Nothing is
//! served to the network from this computer.
//!
//! The folder is an ordinary 4eve workspace with one operator identity, [`ACTOR`], so the CLI
//! and a node read it like any other (`4eve follow list --root <folder>`).

use crate::library::{Check, report_check};
use crate::node::{Tools, cli_command, error_message};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The identity that follows collections on the volunteer's behalf.
pub const ACTOR: &str = "volunteer";
/// Automatic update intervals offered, in hours.
pub const INTERVALS: [u32; 2] = [6, 24];
const FILE: &str = "volunteer.json";

/// Serializes changes to the volunteer file (commands and the automatic updater run in parallel).
static FILE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Update automatically every this many hours while the app is open; otherwise only on request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_hours: Option<u32>,
    /// Most bytes fetched by one update; the next update continues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_bytes: Option<u64>,
    /// No automatic update from the first hour up to the second (local time, 0–23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<[u8; 2]>,
}

impl Limits {
    pub fn validate(&self) -> Result<(), String> {
        if self.every_hours.is_some_and(|h| !INTERVALS.contains(&h)) {
            return Err(format!("automatic updates are offered every {INTERVALS:?} hours"));
        }
        if self.run_bytes == Some(0) {
            return Err("desktop.volunteer.error.number".into());
        }
        match self.quiet {
            Some([from, to]) if from > 23 || to > 23 => Err("quiet hours are 0 to 23".into()),
            Some([from, to]) if from == to => Err("desktop.volunteer.error.quiet".into()),
            _ => Ok(()),
        }
    }
}

/// One collection's result of an update, as `4eve follow sync` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Synced {
    pub name: String,
    /// `up_to_date`, `updated`, `repaired`, `incomplete`, `frozen`, `needs_trust`, `unreachable`
    /// or `paused`.
    pub outcome: String,
    /// The release in use after the update.
    pub release: Option<u64>,
    pub bytes_fetched: u64,
    /// Codes of the problems found (for example `QUOTA_EXCEEDED`: the release is larger than the
    /// storage allowed for the collection).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
}

/// The volunteer's choices, kept on this computer only; absent while not helping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volunteer {
    /// The folder holding the copies.
    pub folder: String,
    #[serde(default)]
    pub limits: Limits,
    /// When the last automatic update started (seconds since 1970, UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_auto: Option<u64>,
    /// What it did, or why it did not work.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub last_auto_result: Vec<Synced>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_auto_error: Option<String>,
}

pub fn load(dir: &Path) -> Option<Volunteer> {
    std::fs::read(dir.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// Change the volunteer file under the lock; `None` removes it (not helping).
pub fn change(dir: &Path, edit: impl FnOnce(&mut Option<Volunteer>)) -> Result<Option<Volunteer>, String> {
    let _guard = FILE_LOCK.lock().map_err(|e| e.to_string())?;
    let mut current = load(dir);
    edit(&mut current);
    match &current {
        None => match std::fs::remove_file(dir.join(FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        },
        Some(v) => {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let tmp = dir.join(format!("{FILE}.tmp"));
            std::fs::write(&tmp, serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, dir.join(FILE)).map_err(|e| e.to_string())?;
        }
    }
    Ok(current)
}

/// Run the CLI on the volunteer folder; its JSON answer, or its error.
fn cli(tools: &Tools, folder: &Path, args: &[&str]) -> Result<Value, String> {
    let out = cli_command(&tools.cli).args(args).arg("--root").arg(folder).output().map_err(|e| e.to_string())?;
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    match serde_json::from_str::<Value>(stdout.trim()) {
        Ok(v) if v.get("error").is_none() => Ok(v),
        _ => Err(error_message(&stdout, &stderr)),
    }
}

/// Make `folder` ready for copies: a new workspace with the volunteer identity in an empty or new
/// folder, or a folder prepared this way before. Anything else (a curator's workspace, a folder
/// with other files) is refused and left untouched.
pub fn prepare(tools: &Tools, folder: &Path) -> Result<PathBuf, String> {
    if folder.as_os_str().is_empty() {
        return Err("desktop.error.pathRequired".into());
    }
    if folder.join("4eve-workspace.json").is_file() {
        let identities = cli(tools, folder, &["identity", "list"])?;
        let ours =
            identities.as_array().into_iter().flatten().any(|i| i["name"] == ACTOR && i["roles"].as_array().is_some_and(|r| r.iter().any(|x| x == "operator")));
        return if ours { Ok(folder.to_path_buf()) } else { Err("desktop.volunteer.error.otherWorkspace".into()) };
    }
    if folder.exists() && std::fs::read_dir(folder).map_err(|e| e.to_string())?.next().is_some() {
        return Err("desktop.volunteer.error.notEmpty".into());
    }
    cli(tools, folder, &["init"])?;
    cli(tools, folder, &["identity", "create", ACTOR, "--role", "operator"])?;
    Ok(folder.to_path_buf())
}

/// A collection kept in the volunteer folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Copy {
    /// The local name (`mirrors/<name>/`).
    pub name: String,
    pub title: String,
    /// `following`, `paused`, `frozen` or `needs_trust`.
    pub state: String,
    pub release: Option<u64>,
    pub newest: Option<u64>,
    /// Newer authenticated releases not in use yet.
    pub lag: u64,
    pub bytes: u64,
    pub quota_bytes: Option<u64>,
    pub last_success: Option<String>,
    pub last_outcome: Option<String>,
    pub sources: Vec<String>,
}

pub fn copies(tools: &Tools, folder: &Path) -> Result<Vec<Copy>, String> {
    let list = cli(tools, folder, &["follow", "list"])?;
    let text = |v: &Value| v.as_str().map(str::to_owned);
    Ok(list["feeds"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| Copy {
            name: text(&f["name"]).unwrap_or_default(),
            title: text(&f["title"]).or_else(|| text(&f["name"])).unwrap_or_default(),
            state: text(&f["state"]).unwrap_or_default(),
            release: f["active"]["sequence"].as_u64(),
            newest: f["newest"]["sequence"].as_u64(),
            lag: f["lag"].as_u64().unwrap_or(0),
            bytes: f["bytes_total"].as_u64().unwrap_or(0),
            quota_bytes: f["quota_bytes"].as_u64(),
            last_success: text(&f["last_success"]),
            last_outcome: text(&f["last_outcome"]),
            sources: f["sources"].as_array().into_iter().flatten().filter_map(|s| text(&s["source"])).collect(),
        })
        .collect())
}

/// Update one collection, or all; each fetches at most `run_bytes`.
pub fn update(tools: &Tools, folder: &Path, name: Option<&str>, run_bytes: Option<u64>) -> Result<Vec<Synced>, String> {
    let cap = run_bytes.map(|b| b.to_string());
    let mut args = vec!["follow", "sync"];
    args.extend(name);
    if let Some(cap) = &cap {
        args.extend(["--max-bytes", cap]);
    }
    let out = cli(tools, folder, &args)?;
    Ok(out["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| Synced {
            name: r["name"].as_str().unwrap_or_default().to_owned(),
            outcome: r["report"]["outcome"].as_str().unwrap_or("unknown").to_owned(),
            release: r["report"]["active"]["sequence"].as_u64(),
            bytes_fetched: r["report"]["bytes_fetched"].as_u64().unwrap_or(0),
            findings: r["report"]["findings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|f| f["severity"] == "error")
                .filter_map(|f| f["code"].as_str().map(str::to_owned))
                .collect(),
        })
        .collect())
}

/// Follow a collection (authenticated by `trust`, fetched from `source`) and fetch it at once.
pub fn add(tools: &Tools, folder: &Path, trust: &str, source: &str, quota_bytes: Option<u64>, run_bytes: Option<u64>) -> Result<Synced, String> {
    if trust.trim().is_empty() || source.trim().is_empty() {
        return Err("desktop.volunteer.error.required".into());
    }
    let quota = quota_bytes.map(|q| q.to_string());
    let mut args = vec!["follow", "add", "--as", ACTOR, "--trust", trust.trim(), "--source", source.trim()];
    if let Some(quota) = &quota {
        args.extend(["--quota-bytes", quota]);
    }
    let added = cli(tools, folder, &args)?;
    let name = added["name"].as_str().or_else(|| added["feed"]["name"].as_str()).ok_or("the collection was followed but its name was not reported")?.to_owned();
    update(tools, folder, Some(&name), run_bytes)?.into_iter().next().ok_or_else(|| format!("{name} was not updated"))
}

pub fn set_paused(tools: &Tools, folder: &Path, name: &str, paused: bool) -> Result<(), String> {
    cli(tools, folder, &["follow", if paused { "pause" } else { "resume" }, name, "--as", ACTOR]).map(|_| ())
}

/// Stop following; the copy is deleted unless `keep` (then its files stay in the folder).
pub fn remove(tools: &Tools, folder: &Path, name: &str, keep: bool) -> Result<(), String> {
    let mut args = vec!["follow", "remove", name, "--as", ACTOR];
    if keep {
        args.push("--keep-copy");
    }
    cli(tools, folder, &args).map(|_| ())
}

/// Read every file of a kept copy and authenticate it (`4eve audit`). Damaged files are set aside
/// as evidence, so the next update fetches verified copies of them again.
pub fn check(tools: &Tools, folder: &Path, name: &str) -> Result<Check, String> {
    let out = cli_command(&tools.cli).args(["audit", "--collection", name]).arg("--root").arg(folder).output().map_err(|e| e.to_string())?;
    report_check(&String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr))
}

/// Whether `hour` (local, 0–23) falls in the quiet hours `[from, until)`, which may span midnight.
pub fn quiet(hours: Option<[u8; 2]>, hour: u8) -> bool {
    match hours {
        Some([from, until]) if from < until => (from..until).contains(&hour),
        Some([from, until]) if from > until => hour >= from || hour < until,
        _ => false,
    }
}

/// Whether an automatic update is due at `now` (seconds since 1970, UTC) and local `hour`.
pub fn due(v: &Volunteer, now: u64, hour: u8) -> bool {
    let Some(every) = v.limits.every_hours else { return false };
    !quiet(v.limits.quiet, hour) && v.last_auto.is_none_or(|last| now.saturating_sub(last) >= u64::from(every) * 3600)
}

/// Run the automatic update if one is due; whether it ran. Its start is recorded first, so a
/// failing update is not retried before the next interval; its result or error afterwards.
pub fn auto_update(tools: &Tools, dir: &Path, now: u64, hour: u8) -> Result<bool, String> {
    let Some(v) = load(dir) else { return Ok(false) };
    if !due(&v, now, hour) {
        return Ok(false);
    }
    change(dir, |s| {
        if let Some(s) = s {
            s.last_auto = Some(now);
        }
    })?;
    let result = update(tools, Path::new(&v.folder), None, v.limits.run_bytes);
    change(dir, |s| {
        if let Some(s) = s.as_mut().filter(|s| s.folder == v.folder) {
            match &result {
                Ok(done) => (s.last_auto_result, s.last_auto_error) = (done.clone(), None),
                Err(e) => (s.last_auto_result, s.last_auto_error) = (Vec::new(), Some(e.clone())),
            }
        }
    })?;
    result.map(|_| true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::tests::{demo, tools};

    #[test]
    fn quiet_hours_and_the_schedule_decide_when_automatic_updates_run() {
        assert!(quiet(Some([22, 7]), 23) && quiet(Some([22, 7]), 3) && !quiet(Some([22, 7]), 7) && !quiet(Some([22, 7]), 12));
        assert!(quiet(Some([9, 17]), 9) && !quiet(Some([9, 17]), 17) && !quiet(None, 3));
        let mut v = Volunteer { folder: "f".into(), limits: Limits::default(), last_auto: None, last_auto_result: Vec::new(), last_auto_error: None };
        assert!(!due(&v, 100_000, 12), "only on request unless a schedule is chosen");
        v.limits = Limits { every_hours: Some(6), run_bytes: None, quiet: Some([22, 7]) };
        assert!(due(&v, 100_000, 12) && !due(&v, 100_000, 23), "never in quiet hours");
        v.last_auto = Some(100_000);
        assert!(!due(&v, 100_000 + 6 * 3600 - 1, 12) && due(&v, 100_000 + 6 * 3600, 12));
        assert!(Limits { every_hours: Some(5), ..Limits::default() }.validate().is_err());
        assert_eq!(Limits { quiet: Some([3, 3]), ..Limits::default() }.validate().expect_err("same hours"), "desktop.volunteer.error.quiet");
        assert!(Limits { run_bytes: Some(0), ..Limits::default() }.validate().is_err());
        assert!(Limits { every_hours: Some(24), run_bytes: Some(1), quiet: Some([23, 0]) }.validate().is_ok());
    }

    #[test]
    fn a_volunteer_keeps_a_verified_copy_within_limits_and_can_pause_check_and_stop() {
        let tmp = tempfile::tempdir().expect("tmp");
        let workdir = demo(tmp.path());
        let tools = tools();
        let trust = workdir.join("trusted-reference").join("trust.json").display().to_string();
        let source = workdir.join("media").join("export").display().to_string();

        // Only an empty folder, or one prepared before, holds the copies.
        let busy = tmp.path().join("busy");
        std::fs::create_dir_all(&busy).expect("dir");
        std::fs::write(busy.join("notes.txt"), "mine").expect("file");
        assert_eq!(prepare(&tools, &busy).expect_err("not empty"), "desktop.volunteer.error.notEmpty");
        assert_eq!(prepare(&tools, &workdir.join("library")).expect_err("a curator workspace"), "desktop.volunteer.error.otherWorkspace");
        let folder = prepare(&tools, &tmp.path().join("copies")).expect("prepare");
        assert_eq!(prepare(&tools, &folder).expect("again"), folder, "a folder prepared before is reused");

        // A cap below the release fetches nothing and says so; within limits the release is
        // fetched and verified.
        assert!(add(&tools, &folder, &trust, "", None, None).is_err());
        let refused = add(&tools, &folder, &trust, &source, Some(10), None).expect("followed");
        assert_eq!((refused.outcome.as_str(), refused.release), ("incomplete", None), "{refused:?}");
        assert!(refused.findings.iter().any(|f| f == "QUOTA_EXCEEDED"), "{refused:?}");
        remove(&tools, &folder, &refused.name, false).expect("remove");
        let added = add(&tools, &folder, &trust, &source, Some(50_000_000), Some(10_000_000)).expect("add");
        assert_eq!((added.outcome.as_str(), added.release), ("updated", Some(1)), "{added:?}");
        let list = copies(&tools, &folder).expect("list");
        assert_eq!(list.len(), 1);
        let copy = &list[0];
        assert_eq!((copy.state.as_str(), copy.release, copy.lag, copy.quota_bytes), ("following", Some(1), 0, Some(50_000_000)));
        assert!(copy.bytes > 0 && copy.sources == vec![source.clone()] && copy.title.contains("Recovery fixture"), "{copy:?}");
        let checked = check(&tools, &folder, &copy.name).expect("check");
        assert_eq!(checked.outcome, "valid", "{checked:?}");

        // Paused collections are not contacted; resumed ones are current.
        set_paused(&tools, &folder, &copy.name, true).expect("pause");
        assert_eq!(copies(&tools, &folder).expect("list")[0].state, "paused");
        assert_eq!(update(&tools, &folder, None, None).expect("update")[0].outcome, "paused");
        set_paused(&tools, &folder, &copy.name, false).expect("resume");
        assert_eq!(update(&tools, &folder, Some(&copy.name), Some(1_000_000)).expect("update")[0].outcome, "up_to_date");

        // A damaged file is found by the check and fetched again by the next update.
        let objects = Path::new(&folder).join("mirrors").join(&copy.name).join("objects");
        let damaged = walk(&objects).into_iter().next().expect("an object");
        std::fs::write(&damaged, b"damaged").expect("damage");
        let problem = check(&tools, &folder, &copy.name).expect("check");
        assert_ne!(problem.outcome, "valid", "{problem:?}");
        let repaired = update(&tools, &folder, None, None).expect("update");
        assert!(repaired[0].outcome == "repaired" || repaired[0].outcome == "up_to_date", "{repaired:?}");
        assert_eq!(check(&tools, &folder, &copy.name).expect("check").outcome, "valid", "the damaged file was replaced");

        // The schedule runs the update on its own and records what it did.
        let config = tmp.path().join("config");
        change(&config, |v| {
            *v = Some(Volunteer {
                folder: folder.display().to_string(),
                limits: Limits { every_hours: Some(6), run_bytes: None, quiet: Some([22, 7]) },
                last_auto: None,
                last_auto_result: Vec::new(),
                last_auto_error: None,
            })
        })
        .expect("save");
        assert!(!auto_update(&tools, &config, 1_000_000, 23).expect("quiet"), "nothing runs in quiet hours");
        assert!(auto_update(&tools, &config, 1_000_000, 12).expect("due"));
        let recorded = load(&config).expect("saved");
        assert_eq!((recorded.last_auto, recorded.last_auto_result.len(), recorded.last_auto_error), (Some(1_000_000), 1, None));
        assert!(!auto_update(&tools, &config, 1_000_000 + 3600, 12).expect("not due"), "not again before the interval");

        // Stopping keeps the files when asked; the folder itself is never removed.
        remove(&tools, &folder, &copy.name, true).expect("remove");
        assert!(copies(&tools, &folder).expect("list").is_empty());
        assert!(Path::new(&folder).join("mirrors").join(&copy.name).is_dir(), "the files were kept");
        change(&config, |v| *v = None).expect("stop");
        assert!(load(&config).is_none() && folder.is_dir());
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() { found.extend(walk(&path)) } else { found.push(path) }
        }
        found.sort();
        found
    }
}
