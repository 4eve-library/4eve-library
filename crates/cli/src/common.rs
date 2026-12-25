//! Output helpers, exit codes, the embedded recovery kit and target resolution.

use four_eve_core::bundle::Catalog;
use four_eve_core::clock::{Clock, FixedClock, MonotonicGuard, SystemClock, Timestamp};
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result};
use four_eve_core::model::{ReleaseDoc, TrustDoc};
use four_eve_core::strict_json::{self, Limits};
use four_eve_core::verify::{VerificationReport, VerifyOptions, verify_bundle_detailed};
use four_eve_core::writer::SupportFile;
use four_eve_storage::Workspace;
use serde::Serialize;
use std::path::{Path, PathBuf};

pub struct Out {
    pub json: bool,
}

/// Write a line to standard output. A reader that went away (a closed pipe, `4eve … | head`, a
/// parent that stopped reading after a node reported its address) is not a reason to fail: the
/// work is done, and a node keeps serving.
pub fn print_line(text: &str) {
    use std::io::Write;
    let mut line = String::with_capacity(text.len() + 1);
    line.push_str(text);
    line.push('\n');
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(line.as_bytes()).and_then(|()| out.flush());
}

/// Write a line to standard error, under the same rule as [`print_line`].
pub fn print_error_line(text: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr().lock(), "{text}");
}

impl Out {
    /// Print a result: JSON on stdout when requested, otherwise the human text.
    pub fn emit<T: Serialize>(&self, value: &T, human: impl FnOnce() -> String) {
        if self.json {
            match serde_json::to_string_pretty(value) {
                Ok(s) => print_line(&s),
                Err(e) => print_error_line(&format!("error INTERNAL: {e}")),
            }
        } else {
            let text = human();
            if !text.is_empty() {
                print_line(text.trim_end());
            }
        }
    }

    pub fn progress(&self, message: &str) {
        print_error_line(message);
    }
}

/// Print an error in the stable format and return its exit code.
pub fn fail(out: &Out, err: &Error) -> u8 {
    if out.json {
        let v = serde_json::json!({"error": {"code": err.code, "message": err.message, "subject": err.subject}});
        print_line(&serde_json::to_string_pretty(&v).unwrap_or_default());
    }
    print_error_line(&format!("error {}: {}{}", err.code, err.message, err.subject.as_ref().map(|s| format!(" [{s}]")).unwrap_or_default()));
    err.code.exit_code()
}

/// The recovery kit embedded in every release: plain-text steps, an independent
/// verifier/reader and a browser reader that works from local files.
pub fn recovery_kit() -> Vec<SupportFile> {
    vec![
        SupportFile {
            path: "recovery/RECOVERY.txt".into(),
            role: "recovery-guide".into(),
            bytes: include_bytes!("../../../tools/recovery/RECOVERY.txt").to_vec(),
        },
        SupportFile {
            path: "recovery/four_eve_recovery.py".into(),
            role: "independent-verifier".into(),
            bytes: include_bytes!("../../../tools/recovery/four_eve_recovery.py").to_vec(),
        },
        SupportFile {
            path: "recovery/reader.html".into(),
            role: "offline-reader".into(),
            bytes: include_bytes!("../../../tools/recovery/reader.html").to_vec(),
        },
        SupportFile { path: "licenses/TEST-ONLY-PERMISSION.txt".into(), role: "license".into(), bytes: TEST_ONLY.as_bytes().to_vec() },
    ]
}

pub const TEST_ONLY: &str = "TEST-ONLY PERMISSION\n\nWorks marked with basis \"test-only\" are original texts written for the 4Eve Library\nsoftware project to exercise recovery, search and reading. The grants in their rights\nrecords are limited to the purposes \"test\" and \"demo\". They are not a public license\nand grant no rights outside testing and demonstration of this software.\n";

/// Clock selection: `FOUR_EVE_SIMULATED_TIME` (RFC 3339 UTC, or `unknown`) for tests and demos.
pub fn clock_from_env() -> Result<Box<dyn Clock>> {
    match std::env::var("FOUR_EVE_SIMULATED_TIME") {
        Ok(v) if v == "unknown" => Ok(Box::new(FixedClock(None))),
        Ok(v) => Ok(Box::new(FixedClock(Some(Timestamp::parse(&v)?)))),
        Err(_) => Ok(Box::new(SystemClock)),
    }
}

pub fn root_or_cwd(root: Option<&Path>) -> PathBuf {
    root.map(Path::to_path_buf).or_else(|| std::env::var_os("FOUR_EVE_ROOT").map(PathBuf::from)).unwrap_or_else(|| PathBuf::from("."))
}

pub fn open_workspace(root: Option<&Path>) -> Result<Workspace> {
    Workspace::open_with_clock(&root_or_cwd(root), clock_from_env()?)
}

/// A readable library target: a bundle directory with an authenticated catalog. Everything in it
/// is read-only after authentication and shared by concurrent requests, except the workspace's
/// database connection, which one caller uses at a time for short queries (see [`Target::ws`]).
pub struct Target {
    pub bundle: PathBuf,
    pub workspace: Option<std::sync::Mutex<Workspace>>,
    pub report: VerificationReport,
    pub release: ReleaseDoc,
    pub digest: Sha256Digest,
    pub catalog: Catalog,
    /// The trusted reference the release was authenticated with.
    pub trust: TrustDoc,
    /// `workspace` (derived from the workspace's curators) or `reference` (a trust.json file).
    pub trust_source: &'static str,
    /// SHA-256 of the reference file, to compare with the fingerprint the collection publishes.
    pub trust_fingerprint: Option<String>,
    /// A followed collection's mirror (`mirrors/<name>/`): this workspace holds no custody
    /// copies for it, and its restrictions come from the feed, not from local cases.
    pub mirror: bool,
}

/// SHA-256 of a trust reference file (or of `trust.json` inside a directory).
fn trust_fingerprint(path: &Path) -> Option<String> {
    let file = if path.is_dir() { path.join("trust.json") } else { path.to_path_buf() };
    std::fs::read(file).ok().map(|bytes| Sha256Digest::of_bytes(&bytes).hex().to_owned())
}

impl Target {
    /// Open a workspace collection or a bare bundle and authenticate its active release.
    /// `check_objects` re-hashes every object (slow); otherwise objects are checked on read.
    pub fn open(root: Option<&Path>, collection: Option<&str>, trust: Option<&Path>, check_objects: bool) -> Result<Target> {
        let root = root_or_cwd(root);
        let mut mirror = false;
        let (bundle, workspace, trust_doc, trust_source, trust_fingerprint) = if Workspace::is_workspace(&root) {
            let ws = Workspace::open_with_clock(&root, clock_from_env()?)?;
            let slug = match collection {
                Some(c) => match four_eve_storage::identity::load_collection(&ws, c) {
                    Ok(col) => col.slug,
                    Err(e) if e.code == Code::CollectionNotFound => {
                        let Some((bundle, reference, sha)) = four_eve_storage::feeds::mirror_for(&ws, c) else { return Err(e) };
                        mirror = true;
                        let doc = TrustDoc::load(&reference)?;
                        return Self::authenticate(bundle, Some(ws), doc, "reference", Some(sha), check_objects, mirror);
                    }
                    Err(e) => return Err(e),
                },
                None => {
                    let all = four_eve_storage::identity::list_collections(&ws)?;
                    match all.as_slice() {
                        [one] => one.slug.clone(),
                        [] => return Err(Error::new(Code::CollectionNotFound, "the workspace has no collections")),
                        _ => {
                            return Err(Error::new(
                                Code::Usage,
                                format!("choose a collection with --collection ({})", all.iter().map(|c| c.slug.as_str()).collect::<Vec<_>>().join(", ")),
                            ));
                        }
                    }
                }
            };
            let (t, source, fingerprint) = match trust {
                Some(p) => (TrustDoc::load(p)?, "reference", trust_fingerprint(p)),
                None => (four_eve_storage::release::own_trust(&ws, &slug, false)?, "workspace", None),
            };
            (ws.collection_dir(&slug), Some(ws), t, source, fingerprint)
        } else if root.join("format.json").is_file() {
            let path = trust.map(Path::to_path_buf).unwrap_or_else(|| root.join("local").join("trust.json"));
            let t =
                TrustDoc::load(&path).map_err(|e| Error::new(e.code, format!("{} (pass --trust with the trusted reference for this bundle)", e.message)))?;
            (root.clone(), None, t, "reference", trust_fingerprint(&path))
        } else {
            return Err(Error::new(Code::WorkspaceNotFound, format!("{} is neither a 4Eve workspace nor a bundle", root.display())));
        };
        Self::authenticate(bundle, workspace, trust_doc, trust_source, trust_fingerprint, check_objects, mirror)
    }

    fn authenticate(
        bundle: PathBuf,
        workspace: Option<Workspace>,
        trust_doc: TrustDoc,
        trust_source: &'static str,
        trust_fingerprint: Option<String>,
        check_objects: bool,
        mirror: bool,
    ) -> Result<Target> {
        let options = VerifyOptions { now: SystemClock.now(), skip_object_digests: !check_objects };
        let (report, verified) = verify_bundle_detailed(&bundle, &trust_doc, &options);
        let verified = verified.ok_or_else(|| {
            let first = report.findings.iter().find(|f| f.severity == four_eve_core::Severity::Error);
            Error::new(
                first.map_or(Code::ReleaseMissing, |f| f.code),
                format!("the bundle at {} does not authenticate: {}", bundle.display(), first.map(|f| f.message.clone()).unwrap_or_default()),
            )
        })?;
        Ok(Target {
            bundle,
            workspace: workspace.map(std::sync::Mutex::new),
            report,
            release: verified.release,
            digest: verified.digest,
            catalog: verified.catalog,
            trust: trust_doc,
            trust_source,
            trust_fingerprint,
            mirror,
        })
    }

    /// The workspace serving this target, locked for a short query; hold it no longer than needed.
    pub fn ws(&self) -> Option<std::sync::MutexGuard<'_, Workspace>> {
        self.workspace.as_ref().map(|w| w.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// Permission context: workspace settings, or bundle-local settings with overrides.
    pub fn context(&self, audience: &str, purpose: Option<&str>, territory: Option<&str>) -> Result<four_eve_policy::Context> {
        if let Some(ws) = self.ws() {
            let mut ctx = ws.policy_context(audience, purpose)?;
            if territory.is_some() {
                ctx.territory = territory.map(str::to_owned);
            }
            return Ok(ctx);
        }
        // Concurrent readers of one bundle update its clock guard one at a time.
        static CLOCK_GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _serial = CLOCK_GUARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let guard_path = self.bundle.join("local").join("clock.json");
        let mut guard: MonotonicGuard = std::fs::read(&guard_path).ok().and_then(|b| strict_json::parse_typed(&b, &Limits::DOCUMENT).ok()).unwrap_or_default();
        let clock = guard.observe(clock_from_env()?.as_ref());
        if let Ok(bytes) = strict_json::to_document_bytes(&guard) {
            let _ = four_eve_core::fsutil::write_atomic(&guard_path, &bytes);
        }
        Ok(four_eve_policy::Context {
            audience: audience.to_owned(),
            purpose: purpose.unwrap_or("reading").to_owned(),
            territory: territory.map(str::to_owned),
            operator: None,
            clock,
        })
    }

    /// Path of an artifact's bytes: the bundle object, or (workspace only) controlled custody.
    pub fn object_path(&self, sha256: &Sha256Digest, included: bool) -> Option<PathBuf> {
        if included {
            return Some(self.bundle.join(sha256.object_path()));
        }
        if self.mirror {
            return None;
        }
        self.ws().map(|ws| ws.vault_object(sha256.hex()))
    }

    /// Restrictions in force now: the release's own withdrawals and, when serving a workspace,
    /// withdrawals and interim case restrictions recorded since the release (they apply at once).
    pub fn restrictions(&self) -> Result<Restrictions> {
        let mut r = Restrictions::default();
        r.withdrawn.extend(self.release.withdrawn.iter().map(|w| w.target.clone()));
        if let Some(ws) = self.ws() {
            if self.mirror {
                // Withdrawals of a newer authenticated release apply before it is fully fetched.
                r.withdrawn.extend(four_eve_storage::feeds::pending_withdrawals(&ws, &self.release.collection.id)?);
            } else {
                let active = four_eve_storage::cases::active_restrictions(&ws, &self.release.collection.id)?;
                r.withdrawn.extend(active.withdrawn);
                r.disputed = active.disputed;
            }
        }
        Ok(r)
    }
}

/// Withdrawn and disputed identifiers (editions, works or files), loaded once per request.
#[derive(Debug, Default)]
pub struct Restrictions {
    pub withdrawn: std::collections::BTreeSet<String>,
    pub disputed: std::collections::BTreeMap<String, String>,
}

impl Restrictions {
    /// The strongest restriction applying to any of `ids` (withdrawal wins over a dispute).
    pub fn of(&self, ids: &[&str]) -> Option<four_eve_policy::Restriction> {
        if ids.iter().any(|i| self.withdrawn.contains(*i)) {
            Some(four_eve_policy::Restriction::Withdrawn)
        } else if ids.iter().any(|i| self.disputed.contains_key(*i)) {
            Some(four_eve_policy::Restriction::Disputed)
        } else {
            None
        }
    }
}
