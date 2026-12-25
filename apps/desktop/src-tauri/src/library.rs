//! Libraries in folders: what a folder holds, checking a copy against a trusted reference, and
//! the list of recently opened libraries (kept on this computer only).

use crate::node::{Tools, cli_command, error_message};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// At most this many recent libraries are remembered.
pub const MAX_RECENT: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A curator workspace (`4eve-workspace.json`): every collection it holds.
    Workspace,
    /// A bundle: a published copy, for example an export on removable media.
    Bundle,
    /// The folder of copies kept by this app's volunteer mode (a workspace of mirrors).
    Volunteer,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inspection {
    pub path: String,
    pub kind: Kind,
    /// A bundle that carries its own trusted reference (`local/trust.json`, written by restore).
    pub local_trust: bool,
    pub title: String,
}

pub fn inspect(path: &Path) -> Inspection {
    let kind = if path.join("4eve-workspace.json").is_file() {
        Kind::Workspace
    } else if path.join("format.json").is_file() && path.join("collection.json").is_file() {
        Kind::Bundle
    } else {
        Kind::Unknown
    };
    let from_pointer = || -> Option<String> {
        let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path.join("collection.json")).ok()?).ok()?;
        value["title"].as_str().map(str::to_owned)
    };
    let folder = || path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    Inspection {
        path: path.display().to_string(),
        kind,
        local_trust: path.join("local").join("trust.json").is_file(),
        title: if kind == Kind::Bundle { from_pointer().unwrap_or_else(folder) } else { folder() },
    }
}

/// The result of reading every file of a copy and authenticating it with a trusted reference.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Check {
    /// `valid`, `incomplete` or `invalid` (as `4eve verify` reports).
    pub outcome: String,
    pub collection: Option<String>,
    pub release: Option<u64>,
    pub objects_expected: u64,
    pub objects_valid: u64,
    pub objects_missing: u64,
    pub objects_corrupt: u64,
    /// The first problems found, in the verifier's words.
    pub problems: Vec<String>,
}

/// Verify a copy with `4eve verify` (every byte is read; nothing is written).
pub fn check_copy(tools: &Tools, path: &Path, trust: &Path) -> Result<Check, String> {
    let out = cli_command(&tools.cli).arg("verify").arg(path).arg("--trust").arg(trust).output().map_err(|e| e.to_string())?;
    report_check(&String::from_utf8_lossy(&out.stdout), &String::from_utf8_lossy(&out.stderr))
}

/// A verification report (`4eve verify`, `4eve audit`), summarized; the CLI's error otherwise.
pub fn report_check(stdout: &str, stderr: &str) -> Result<Check, String> {
    let report = match serde_json::from_str::<serde_json::Value>(stdout.trim()) {
        Ok(v) if v.get("outcome").is_some() => v,
        _ => return Err(error_message(stdout, stderr)),
    };
    let count = |k: &str| report["counts"][k].as_u64().unwrap_or(0);
    let mut problems: Vec<String> = report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["severity"] == "error")
        .filter_map(|f| f["message"].as_str().map(str::to_owned))
        .take(5)
        .collect();
    for (key, label) in [("missing", "missing"), ("corrupt", "damaged")] {
        for item in report[key].as_array().into_iter().flatten().take(5) {
            let name = item["described_as"].as_array().and_then(|a| a.first()).and_then(|s| s.as_str()).or_else(|| item["path"].as_str()).unwrap_or("a file");
            problems.push(format!("{label}: {name}"));
        }
    }
    Ok(Check {
        outcome: report["outcome"].as_str().unwrap_or("invalid").to_owned(),
        collection: report["collection_title"].as_str().map(str::to_owned),
        release: report["active_release"]["sequence"].as_u64(),
        objects_expected: count("objects_expected"),
        objects_valid: count("objects_valid"),
        objects_missing: count("objects_missing"),
        objects_corrupt: count("objects_corrupt"),
        problems,
    })
}

/// A library opened before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub path: String,
    pub title: String,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
    /// The port its node last used: the same port keeps the reader's saved books and notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Seconds since 1970 (UTC).
    pub opened: u64,
}

fn recent_file(dir: &Path) -> PathBuf {
    dir.join("recent.json")
}

pub fn load_recent(dir: &Path) -> Vec<Recent> {
    std::fs::read(recent_file(dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_recent(dir: &Path, list: &[Recent]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("recent.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, recent_file(dir)).map_err(|e| e.to_string())
}

/// Record that a library was opened (most recent first).
pub fn remember(dir: &Path, mut entry: Recent) -> Result<(), String> {
    entry.opened = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut list: Vec<Recent> = load_recent(dir).into_iter().filter(|r| r.path != entry.path).collect();
    list.insert(0, entry);
    list.truncate(MAX_RECENT);
    save_recent(dir, &list)
}

/// Remove a library from the list; its folder is never touched.
pub fn forget(dir: &Path, path: &str) -> Result<(), String> {
    let list: Vec<Recent> = load_recent(dir).into_iter().filter(|r| r.path != path).collect();
    save_recent(dir, &list)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// `en` (the default) or `ro`.
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { language: "en".into() }
    }
}

pub fn load_settings(dir: &Path) -> Settings {
    std::fs::read(dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_settings(dir: &Path, settings: &Settings) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("settings.json"), serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::tests::{demo, tools};

    #[test]
    fn folders_are_recognized_and_copies_are_checked_against_the_trusted_reference() {
        let tmp = tempfile::tempdir().expect("tmp");
        let workdir = demo(tmp.path());
        let tools = tools();
        assert_eq!(inspect(&workdir.join("library")).kind, Kind::Workspace);
        let export = inspect(&workdir.join("media").join("export"));
        assert_eq!((export.kind, export.local_trust), (Kind::Bundle, false));
        assert!(inspect(&workdir.join("restored")).local_trust, "a restored copy carries its reference");
        assert_eq!(inspect(tmp.path()).kind, Kind::Unknown);

        let trust = workdir.join("trusted-reference").join("trust.json");
        let valid = check_copy(&tools, &workdir.join("media").join("export"), &trust).expect("check");
        assert_eq!(valid.outcome, "valid");
        assert!(valid.objects_expected > 0 && valid.objects_valid == valid.objects_expected, "{valid:?}");
        let incomplete = check_copy(&tools, &workdir.join("media").join("copy-a"), &trust).expect("check");
        assert_eq!(incomplete.outcome, "incomplete");
        assert!(incomplete.objects_missing >= 1 && incomplete.problems.iter().any(|p| p.starts_with("missing")), "{incomplete:?}");
        let tampered = check_copy(&tools, &workdir.join("media").join("copy-c-tampered"), &trust).expect("check");
        assert_eq!(tampered.outcome, "invalid", "{tampered:?}");
        assert!(check_copy(&tools, &workdir.join("media").join("export"), &tmp.path().join("missing.json")).is_err());
    }

    #[test]
    fn recent_libraries_are_kept_newest_first_and_forgetting_never_touches_folders() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path().join("config");
        let entry = |path: &str| Recent { path: path.into(), title: path.into(), kind: Kind::Bundle, trust: None, port: Some(5000), opened: 0 };
        for i in 0..(MAX_RECENT + 3) {
            remember(&dir, entry(&format!("lib-{i}"))).expect("remember");
        }
        remember(&dir, entry("lib-3")).expect("again");
        let list = load_recent(&dir);
        assert_eq!(list.len(), MAX_RECENT);
        assert_eq!(list[0].path, "lib-3", "reopening moves a library to the top without a duplicate");
        assert_eq!(list.iter().filter(|r| r.path == "lib-3").count(), 1);
        let folder = tmp.path().join("lib-keep");
        std::fs::create_dir_all(&folder).expect("dir");
        remember(&dir, entry(&folder.display().to_string())).expect("remember");
        forget(&dir, &folder.display().to_string()).expect("forget");
        assert!(folder.is_dir() && !load_recent(&dir).iter().any(|r| r.path == folder.display().to_string()));
        assert_eq!(load_settings(&dir).language, "en", "English by default");
        save_settings(&dir, &Settings { language: "ro".into() }).expect("save");
        assert_eq!(load_settings(&dir).language, "ro");
    }
}
