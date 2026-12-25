//! `4eve follow`: keep verified mirrors of other collections (spec/v1/SYNC.md), and the
//! HTTPS transport for them. Content is authenticated end to end by signatures and digests;
//! the transport only moves bytes.

use crate::FollowCmd;
use crate::common::{Out, open_workspace};
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::strict_json::{self, Limits};
use four_eve_core::sync::{DirSource, Head, Source, SyncOutcome};
use four_eve_storage::feeds::{self, FeedSource, FeedSync, NewFeed, SyncSettings};
use serde_json::json;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Another node's bundle view: `GET {base}/head` and `GET {base}/files/{path}` with ranges.
pub struct HttpSource {
    base: String,
    agent: ureq::Agent,
}

impl HttpSource {
    pub fn new(base: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_recv_body(Some(Duration::from_secs(600)))
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent(format!("4eve/{} (bundle sync)", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { base: base.trim_end_matches('/').to_owned(), agent }
    }

    fn url(&self, path: &str) -> String {
        let mut encoded = String::with_capacity(path.len());
        for b in path.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
                encoded.push(b as char);
            } else {
                encoded.push_str(&format!("%{b:02X}"));
            }
        }
        format!("{}/files/{encoded}", self.base)
    }

    fn get(&self, url: &str, range_from: u64) -> Result<ureq::http::Response<ureq::Body>> {
        let mut request = self.agent.get(url);
        if range_from > 0 {
            request = request.header("Range", &format!("bytes={range_from}-"));
        }
        request.call().map_err(|e| Error::new(Code::SourceUnreachable, format!("{url}: {e}")))
    }

    fn status_error(&self, url: &str, status: u16) -> Error {
        match status {
            403 | 404 | 410 => Error::new(Code::SourceWithheld, format!("{url}: the source does not share this file (HTTP {status})")),
            _ => Error::new(Code::SourceUnreachable, format!("{url}: HTTP {status}")),
        }
    }
}

impl Source for HttpSource {
    fn name(&self) -> String {
        self.base.clone()
    }

    fn head(&self) -> Result<Head> {
        let url = format!("{}/head", self.base);
        let mut response = self.get(&url, 0)?;
        let status = response.status().as_u16();
        if status != 200 {
            let code = if status == 404 { Code::SourceUnreachable } else { self.status_error(&url, status).code };
            return Err(Error::new(code, format!("{url}: HTTP {status} (is sharing enabled on that node, and is this its bundle view address?)")));
        }
        let limit = Limits::DOCUMENT.max_bytes as u64;
        let bytes = response.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| Error::new(Code::SourceUnreachable, format!("{url}: {e}")))?;
        strict_json::parse_typed(&bytes, &Limits::DOCUMENT).map_err(|e| Error::new(Code::SourceInvalid, format!("{url}: {}", e.message)))
    }

    fn read(&self, path: &str, limit: u64) -> Result<Vec<u8>> {
        let url = self.url(path);
        let mut response = self.get(&url, 0)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(self.status_error(&url, status));
        }
        let bytes = response.body_mut().with_config().limit(limit + 1).read_to_vec().map_err(|e| Error::new(Code::SourceUnreachable, format!("{url}: {e}")))?;
        if bytes.len() as u64 > limit {
            return Err(Error::new(Code::SourceInvalid, format!("{url}: larger than {limit} bytes")));
        }
        Ok(bytes)
    }

    fn fetch(&self, path: &str, dest: &Path, expected_len: u64) -> Result<u64> {
        let url = self.url(path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
        }
        let have = std::fs::metadata(dest).map_or(0, |m| m.len());
        if have >= expected_len {
            return Ok(0);
        }
        let response = self.get(&url, have)?;
        let status = response.status().as_u16();
        let (append, from) = match status {
            206 => (true, have),
            // The source ignored the range: start over.
            200 => (false, 0),
            416 => return Ok(0),
            other => return Err(self.status_error(&url, other)),
        };
        let mut file =
            std::fs::OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(dest).map_err(|e| Error::io(dest.display(), &e))?;
        let mut reader = response.into_body().into_reader().take(expected_len - from);
        let copied = std::io::copy(&mut reader, &mut file).map_err(|e| Error::new(Code::SourceUnreachable, format!("{url}: {e}")))?;
        file.flush().and_then(|()| file.sync_all()).map_err(|e| Error::io(dest.display(), &e))?;
        Ok(copied)
    }
}

/// Build the transport for a configured source; the HTTP rule is checked again at use.
pub fn source_for(s: &FeedSource) -> Result<Box<dyn Source>> {
    let lower = s.source.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        feeds::check_source(&s.source, s.allow_http)?;
        Ok(Box::new(HttpSource::new(&s.source)))
    } else {
        Ok(Box::new(DirSource::new(PathBuf::from(&s.source))))
    }
}

fn outcome_word(outcome: SyncOutcome) -> &'static str {
    match outcome {
        SyncOutcome::UpToDate => "up to date",
        SyncOutcome::Updated => "updated",
        SyncOutcome::Repaired => "completed",
        SyncOutcome::Incomplete => "incomplete",
        SyncOutcome::Frozen => "FROZEN",
        SyncOutcome::NeedsTrust => "needs a new trusted reference",
        SyncOutcome::Unreachable => "unreachable (unknown, not lost)",
        SyncOutcome::Paused => "paused",
    }
}

fn describe(r: &FeedSync) -> String {
    let rep = &r.report;
    if rep.dry_run {
        let newest =
            rep.newest.as_ref().map_or_else(|| "no newer authenticated release".to_owned(), |n| format!("newest authenticated release {}", n.sequence));
        let active = rep.active.as_ref().map_or_else(|| "none".to_owned(), |a| a.sequence.to_string());
        return format!(
            "{}: dry run, nothing changed — {newest}; in use {active}; would fetch {} file(s), {} bytes; would remove {} object(s); {} withdrawal(s) in force{}",
            r.name,
            rep.pending_files,
            rep.pending_bytes,
            rep.objects_removed,
            rep.withdrawn.len(),
            if rep.outcome == SyncOutcome::Frozen { "; the sources disagree: a real run would freeze this feed" } else { "" }
        );
    }
    let release = rep.active.as_ref().map_or_else(|| "no release yet".to_owned(), |a| format!("release {}", a.sequence));
    let mut line = format!("{}: {} — {release}", r.name, outcome_word(rep.outcome));
    if rep.objects_fetched > 0 || rep.bytes_fetched > 0 {
        line.push_str(&format!("; fetched {} object(s), {} bytes", rep.objects_fetched, rep.bytes_fetched));
    }
    if rep.objects_removed > 0 {
        line.push_str(&format!("; removed {} withdrawn or excluded object(s)", rep.objects_removed));
    }
    if !rep.unavailable.is_empty() {
        line.push_str(&format!("; {} file(s) unavailable from every source", rep.unavailable.len()));
    }
    if let Some(e) = &r.evidence {
        line.push_str(&format!("\n  evidence kept in {e}; review it and run `4eve follow resolve {}`", r.name));
    }
    for f in rep.findings.iter().filter(|f| f.severity != four_eve_core::Severity::Info) {
        line.push_str(&format!("\n  {}: {}", f.code, f.message));
    }
    line
}

pub fn exit_for(results: &[FeedSync]) -> u8 {
    results.iter().map(|r| r.report.exit_code()).max().unwrap_or(exit::OK)
}

pub fn follow(root: Option<&Path>, cmd: &FollowCmd, out: &Out) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    match cmd {
        FollowCmd::Add { trust, sources, name, collection, allow_http, actor, sync, quota_bytes } => {
            let feed = feeds::add(
                &mut ws,
                NewFeed { name: name.as_deref(), trust, collection: collection.as_deref(), sources, allow_http: *allow_http, quota_bytes: *quota_bytes, actor },
            )?;
            if *sync {
                let results = feeds::sync(&mut ws, Some(&feed.name), &source_for, &SyncSettings::default())?;
                let feed = feeds::find(&ws, &feed.feed_id)?;
                out.emit(&json!({"feed": feed, "sync": results}), || {
                    format!(
                        "Following {} ({}).\n{}",
                        feed.name,
                        feed.collection_id.as_deref().unwrap_or("?"),
                        results.iter().map(describe).collect::<Vec<_>>().join("\n")
                    )
                });
                return Ok(exit_for(&results));
            }
            out.emit(&feed, || {
                format!(
                    "Following {} ({}) from {} source(s). Nothing is fetched yet: run `4eve follow sync {}`.",
                    feed.name,
                    feed.collection_id.as_deref().unwrap_or("?"),
                    feed.sources.len(),
                    feed.name
                )
            });
            Ok(exit::OK)
        }
        FollowCmd::List => {
            let all = feeds::list(&ws)?;
            out.emit(&json!({"feeds": all}), || {
                if all.is_empty() {
                    return "No followed collections. Add one with `4eve follow add --trust <reference> --source <address or directory> --as <operator>`."
                        .to_owned();
                }
                all.iter()
                    .map(|f| {
                        format!(
                            "{}  {}  {}{}  last success {}",
                            f.name,
                            f.state,
                            f.active.as_ref().map_or_else(|| "no release yet".to_owned(), |a| format!("release {}", a.sequence)),
                            if f.lag > 0 { format!(" (newest {}, {} behind)", f.newest.as_ref().map_or(0, |n| n.sequence), f.lag) } else { String::new() },
                            f.last_success.as_deref().unwrap_or("never")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
            Ok(exit::OK)
        }
        FollowCmd::Show { name } => {
            let feed = feeds::find(&ws, name)?;
            out.emit(&feed, || serde_json::to_string_pretty(&feed).unwrap_or_default());
            Ok(exit::OK)
        }
        FollowCmd::Sync { name, parallel, retries, max_bytes, dry_run } => {
            let settings = SyncSettings { parallelism: *parallel, retries: *retries, max_bytes: *max_bytes, dry_run: *dry_run, ..SyncSettings::default() };
            let results = feeds::sync(&mut ws, name.as_deref(), &source_for, &settings)?;
            out.emit(&json!({"results": results}), || {
                if results.is_empty() { "No followed collections.".to_owned() } else { results.iter().map(describe).collect::<Vec<_>>().join("\n") }
            });
            Ok(exit_for(&results))
        }
        FollowCmd::Pause { name, actor } => {
            let feed = feeds::pause(&mut ws, name, actor)?;
            out.emit(&feed, || format!("{} is paused; its copy stays served. Resume it with `4eve follow resume {}`.", feed.name, feed.name));
            Ok(exit::OK)
        }
        FollowCmd::Resume { name, actor } => {
            let feed = feeds::resume(&mut ws, name, actor)?;
            out.emit(&feed, || format!("{} is following again.", feed.name));
            Ok(exit::OK)
        }
        FollowCmd::Trust { name, trust, actor } => {
            let feed = feeds::set_trust(&mut ws, name, trust, actor)?;
            out.emit(&feed, || format!("{} now uses the reference with SHA-256 {}. Run `4eve follow sync {}`.", feed.name, feed.trust_sha256, feed.name));
            Ok(exit::OK)
        }
        FollowCmd::Resolve { name, accept, trust, reason_code, actor } => {
            let feed = feeds::resolve(&mut ws, name, accept.as_deref(), trust.as_deref(), reason_code, actor)?;
            out.emit(&feed, || {
                format!(
                    "{} is following again. Run `4eve follow sync {}`; the evidence stays in {}.",
                    feed.name,
                    feed.name,
                    feed.evidence.last().map_or("-", String::as_str)
                )
            });
            Ok(exit::OK)
        }
        FollowCmd::Remove { name, actor, keep_copy } => {
            let feed = feeds::remove(&mut ws, name, actor, *keep_copy)?;
            out.emit(&json!({"removed": feed.name, "kept_copy": keep_copy}), || {
                format!("No longer following {}{}.", feed.name, if *keep_copy { format!("; the copy stays in {}", feed.bundle) } else { String::new() })
            });
            Ok(exit::OK)
        }
    }
}

/// `4eve sync`: the spec's command family, mapped onto followed collections. `--peer` keeps
/// only the sources that are that pinned peer's bundle view.
#[allow(clippy::too_many_arguments)]
pub fn sync_command(
    root: Option<&Path>,
    collection: Option<&str>,
    peer: Option<&str>,
    dry_run: bool,
    parallel: usize,
    retries: u32,
    max_bytes: Option<u64>,
    out: &Out,
) -> Result<u8> {
    let mut ws = open_workspace(root)?;
    let only_sources = match peer {
        Some(p) => {
            let peers = four_eve_storage::placement::list_peers(&ws)?;
            let found = peers
                .iter()
                .find(|x| x.node_id == p || x.operator.eq_ignore_ascii_case(p))
                .ok_or_else(|| Error::new(Code::PeerNotFound, format!("no pinned peer {p}; list them with `4eve peer list`")))?;
            Some(found.url.clone().ok_or_else(|| Error::new(Code::Usage, format!("{} has no bundle view address", found.operator)))?)
        }
        None => None,
    };
    let settings = SyncSettings { parallelism: parallel, retries, max_bytes, dry_run, only_sources, ..SyncSettings::default() };
    let results = feeds::sync(&mut ws, collection, &source_for, &settings)?;
    out.emit(&json!({"results": results}), || {
        if results.is_empty() { "No followed collections.".to_owned() } else { results.iter().map(describe).collect::<Vec<_>>().join("\n") }
    });
    Ok(exit_for(&results))
}

/// One pass of the node's follower: sync every feed; returns the names whose release changed.
pub fn follow_once(root: &Path) -> Result<Vec<String>> {
    let mut ws = open_workspace(Some(root))?;
    let results = feeds::sync(&mut ws, None, &source_for, &SyncSettings::default())?;
    Ok(results.into_iter().filter(|r| matches!(r.report.outcome, SyncOutcome::Updated | SyncOutcome::Repaired)).map(|r| r.name).collect())
}

#[cfg(test)]
mod tests {
    use super::HttpSource;

    #[test]
    fn bundle_paths_are_percent_encoded_except_portable_characters() {
        let s = HttpSource::new("http://127.0.0.1:9/bundle/v1/demo/");
        assert_eq!(s.url("objects/sha256/ab/abcd"), "http://127.0.0.1:9/bundle/v1/demo/files/objects/sha256/ab/abcd");
        assert_eq!(s.url("policies/a b.json"), "http://127.0.0.1:9/bundle/v1/demo/files/policies/a%20b.json");
        assert_eq!(s.url("licenses/ţ.txt"), "http://127.0.0.1:9/bundle/v1/demo/files/licenses/%C5%A3.txt");
    }
}
