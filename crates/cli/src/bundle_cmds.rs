//! Commands that work on a workspace collection or a bare bundle.

use crate::common::{Out, Target, root_or_cwd};
use crate::{CatalogCmd, CiteArgs, ReadArgs, RestoreArgs, SearchArgs, ServeArgs};
use four_eve_catalog::cite::{CitationFormat, CitationInput, render};
use four_eve_catalog::extract::extract_text;
use four_eve_catalog::index::{IndexInput, build_index};
use four_eve_catalog::index_path;
use four_eve_catalog::normalize::fold;
use four_eve_catalog::search::{Index, SearchRequest, SortOrder};
use four_eve_core::bundle::read_limited;
use four_eve_core::digest::{FileCheck, Sha256Digest, check_file};
use four_eve_core::error::{Code, Error, Result, Severity, exit};
use four_eve_core::fsutil::{FixedSpaceProbe, FsSpaceProbe, SpaceProbe, copy_verified};
use four_eve_core::model::{ArtifactRecord, EditionRecord, ReleaseDoc, TrustDoc, action};
use four_eve_core::restore::{FaultPlan, RestoreRequest, discard_staging, restore as run_restore};
use four_eve_core::verify::{VerificationReport, VerifyOptions, verify_bundle};
use four_eve_policy::records_for_artifact;
use std::path::{Path, PathBuf};

pub const MAX_TEXT_BYTES: u64 = 64 * 1024 * 1024;

/// Read an artifact's bytes after checking size and SHA-256.
pub fn verified_bytes(target: &Target, artifact: &ArtifactRecord) -> Result<Vec<u8>> {
    let path = target
        .object_path(&artifact.sha256, artifact.included)
        .ok_or_else(|| Error::new(Code::ContentUnavailable, "the bytes are not held in this bundle (metadata-only listing)"))?;
    match check_file(&path, &artifact.sha256, artifact.bytes) {
        FileCheck::Valid => read_limited(&path, artifact.bytes.max(1)).map_err(|e| Error::io(path.display(), &e)),
        FileCheck::Missing => Err(Error::new(Code::ObjectMissing, format!("{} is missing from this copy; run an audit and restore it", artifact.sha256))),
        other => Err(Error::new(Code::ObjectDigestMismatch, format!("{} failed fixity ({other:?}); it will not be used", artifact.sha256))),
    }
}

pub(crate) fn text_for(target: &Target) -> impl Fn(&ArtifactRecord) -> Option<String> + '_ {
    move |a: &ArtifactRecord| {
        if a.bytes > MAX_TEXT_BYTES {
            return None;
        }
        verified_bytes(target, a).ok().and_then(|bytes| extract_text(&a.media_type, &bytes))
    }
}

pub fn build_catalog(target: &Target, audience: &str, purpose: Option<&str>, interrupt: Option<usize>) -> Result<four_eve_catalog::index::IndexStats> {
    let ctx = target.context(audience, purpose, None)?;
    let extractor = text_for(target);
    build_index(
        &index_path(&target.bundle, audience),
        &IndexInput {
            release: &target.release,
            release_digest: &target.digest,
            catalog: &target.catalog,
            context: &ctx,
            text_for: &extractor,
            built_at: ctx.clock.now,
            fail_after: interrupt,
        },
    )
}

pub fn catalog(root: Option<&Path>, cmd: &CatalogCmd, out: &Out) -> Result<u8> {
    let CatalogCmd::Build { collection, trust, audience, purpose, test_interrupt_after } = cmd;
    let target = Target::open(root, collection.as_deref(), trust.as_deref(), false)?;
    out.progress(&format!("Building the {audience} search index for release {} of {}...", target.release.sequence, target.release.collection.title));
    let stats = build_catalog(&target, audience, purpose.as_deref(), *test_interrupt_after)?;
    out.emit(&stats, || {
        format!(
            "Indexed {} editions ({} with permitted full text); {} not visible to audience {}.\nSnapshot: release {} sha256:{}\nIndex: {}",
            stats.editions_indexed, stats.fulltext_indexed, stats.editions_hidden, stats.audience, stats.release_sequence, stats.release_sha256, stats.path
        )
    });
    Ok(exit::OK)
}

/// Locate a bundle without full verification (fast path for search).
fn resolve_bundle(root: Option<&Path>, collection: Option<&str>) -> Result<PathBuf> {
    let root = root_or_cwd(root);
    if four_eve_storage::Workspace::is_workspace(&root) {
        let ws = crate::common::open_workspace(Some(&root))?;
        let slug = match collection {
            Some(c) => four_eve_storage::identity::load_collection(&ws, c)?.slug,
            None => match four_eve_storage::identity::list_collections(&ws)?.as_slice() {
                [one] => one.slug.clone(),
                _ => return Err(Error::new(Code::Usage, "choose a collection with --collection")),
            },
        };
        return Ok(ws.collection_dir(&slug));
    }
    if root.join("format.json").is_file() {
        return Ok(root);
    }
    Err(Error::new(Code::WorkspaceNotFound, format!("{} is neither a 4Eve workspace nor a bundle", root.display())))
}

/// Digest of the newest release manifest, used to detect a stale index.
pub fn active_manifest_digest(bundle: &Path) -> Result<Sha256Digest> {
    let (seqs, _) = four_eve_core::bundle::list_releases(bundle);
    let last = seqs.last().ok_or_else(|| Error::new(Code::ReleaseMissing, "no releases"))?;
    let bytes = std::fs::read(bundle.join(ReleaseDoc::manifest_path(*last))).map_err(|e| Error::io("release manifest", &e))?;
    Ok(Sha256Digest::of_bytes(&bytes))
}

pub fn open_index(bundle: &Path, audience: &str) -> Result<Index> {
    let index = Index::open(&index_path(bundle, audience))?;
    if index.snapshot().release_sha256 != active_manifest_digest(bundle)?.hex() {
        return Err(Error::new(Code::IndexStale, "the search index was built from another release; run `4eve catalog build` again"));
    }
    Ok(index)
}

pub fn search(root: Option<&Path>, args: &SearchArgs, out: &Out) -> Result<u8> {
    let bundle = resolve_bundle(root, args.collection.as_deref())?;
    let index = open_index(&bundle, &args.audience)?;
    // A workspace's withdrawals and interim restrictions apply before the next release.
    let mut exclude = std::collections::BTreeSet::new();
    let root_path = root_or_cwd(root);
    if four_eve_storage::Workspace::is_workspace(&root_path) {
        let ws = crate::common::open_workspace(Some(&root_path))?;
        let active = four_eve_storage::cases::active_restrictions(&ws, &index.snapshot().collection_id)?;
        exclude.extend(active.withdrawn);
        exclude.extend(active.disputed.into_keys());
    }
    let (year_from, year_to) = match &args.year {
        Some(y) => match y.split_once("..") {
            Some((a, b)) => (a.parse().ok(), b.parse().ok()),
            None => (y.parse().ok(), y.parse().ok()),
        },
        None => (None, None),
    };
    let sort = match args.sort.as_str() {
        "relevance" => SortOrder::Relevance,
        "title" => SortOrder::Title,
        "year" | "year-asc" => SortOrder::YearAsc,
        "year-desc" => SortOrder::YearDesc,
        other => return Err(Error::new(Code::Usage, format!("unknown sort {other}; use relevance, title, year-asc or year-desc"))),
    };
    let request = SearchRequest {
        query: args.query.clone().unwrap_or_default(),
        languages: args.languages.clone(),
        formats: args.formats.clone(),
        subjects: vec![],
        year_from,
        year_to,
        readable_only: args.readable,
        sort,
        page_size: args.page_size,
        cursor: args.cursor.clone(),
        exclude,
    };
    let response = index.search(&request)?;
    out.emit(&response, || {
        let mut s = String::new();
        if let Some(c) = &response.corrected_query {
            s.push_str(&format!("No results for \"{}\". Showing results for \"{c}\".\n", response.query));
        }
        s.push_str(&format!(
            "{} edition(s) in {} work(s) — {} release {} ({} µs)\n",
            response.total_editions, response.total_works, response.snapshot.collection_title, response.snapshot.release_sequence, response.elapsed_us
        ));
        if !response.interpretation.is_empty() {
            s.push_str(&format!("Interpreted as: {}\n", response.interpretation.join("; ")));
        }
        for group in &response.groups {
            s.push_str(&format!("\n{}\n", group.work_title));
            for e in &group.editions {
                let why: Vec<String> =
                    e.reasons.iter().map(|r| format!("{}{}", r.field, r.note.as_ref().map(|n| format!(" ({n})")).unwrap_or_default())).collect();
                s.push_str(&format!(
                    "  {:>3}. {} [{}] {} {}\n       {} | {} | matched: {}\n",
                    e.rank,
                    e.title,
                    e.language,
                    e.year.map(|y| y.to_string()).unwrap_or_else(|| "n.d.".into()),
                    if e.readable { "readable" } else { "metadata only" },
                    e.edition_id,
                    e.formats.join(","),
                    if why.is_empty() { "-".into() } else { why.join(", ") }
                ));
            }
        }
        if let Some(next) = &response.next_cursor {
            s.push_str(&format!("\nMore results: --cursor {next}\n"));
        }
        s
    });
    Ok(exit::OK)
}

pub fn find_edition<'a>(target: &'a Target, query: &str) -> Result<&'a EditionRecord> {
    if let Some(e) = target.catalog.editions.get(query) {
        return Ok(e);
    }
    let q = fold(query);
    let mut hits: Vec<&EditionRecord> = target.catalog.editions.values().filter(|e| !q.is_empty() && fold(&e.title).contains(&q)).collect();
    hits.sort_by(|a, b| (fold(&a.title) != q).cmp(&(fold(&b.title) != q)).then(a.title.cmp(&b.title)).then(a.id.cmp(&b.id)));
    match hits.as_slice() {
        [] => Err(Error::new(Code::NotFound, format!("no edition matches {query:?}"))),
        [one] => Ok(one),
        [first, rest @ ..] if fold(&first.title) == q && rest.iter().all(|r| fold(&r.title) != q) => Ok(first),
        many => Err(Error::new(
            Code::Usage,
            format!(
                "{} editions match {query:?}; use an edition id: {}",
                many.len(),
                many.iter().map(|e| format!("{} ({}, {})", e.id, e.title, e.language)).collect::<Vec<_>>().join("; ")
            ),
        )),
    }
}

pub fn read(root: Option<&Path>, args: &ReadArgs, out: &Out) -> Result<u8> {
    let target = Target::open(root, args.collection.as_deref(), args.trust.as_deref(), false)?;
    let edition = find_edition(&target, &args.edition)?;
    let ctx = target.context("public", args.purpose.as_deref(), args.territory.as_deref())?;
    let wanted = if args.output.is_some() { action::DOWNLOAD } else { action::READ };
    // Texts first; the newest correction before the texts it replaced, machine OCR last.
    let mut artifacts: Vec<&ArtifactRecord> = four_eve_core::model::reading_order(target.catalog.artifacts_of(&edition.id));
    if artifacts.is_empty() {
        return Err(Error::new(Code::ContentUnavailable, format!("{} is a metadata-only listing", edition.title)));
    }
    if let Some(wanted_id) = &args.artifact {
        artifacts.retain(|a| &a.id == wanted_id);
        if artifacts.is_empty() {
            return Err(Error::new(Code::NotFound, format!("{wanted_id} is not a file of {}", edition.title)));
        }
    }
    let mut last_denial = None;
    let restrictions = target.restrictions()?;
    for artifact in artifacts {
        let restriction = restrictions.of(&[&edition.id, &edition.work_id, &artifact.id]);
        let decision = four_eve_policy::evaluate_restricted(wanted, &records_for_artifact(&target.catalog, artifact), &ctx, restriction);
        if !decision.allowed {
            last_denial = Some(decision);
            continue;
        }
        if let Some(output) = &args.output {
            let path =
                target.object_path(&artifact.sha256, artifact.included).ok_or_else(|| Error::new(Code::ContentUnavailable, "bytes are not held here"))?;
            copy_verified(&path, output, &artifact.sha256, artifact.bytes)?;
            out.emit(&serde_json::json!({"edition": edition.id, "artifact": artifact.id, "sha256": artifact.sha256, "output": output}), || {
                format!(
                    "Wrote the exact verified bytes of {} ({}) to {}{}",
                    edition.title,
                    artifact.media_type,
                    output.display(),
                    decision.attribution.as_ref().map(|a| format!("\nAttribution required: {a}")).unwrap_or_default()
                )
            });
            return Ok(exit::OK);
        }
        let bytes = verified_bytes(&target, artifact)?;
        let Some(text) = extract_text(&artifact.media_type, &bytes) else { continue };
        let header = format!(
            "# {}\n# {} | {} | sha256 verified {}\n{}{}",
            edition.title,
            artifact.label.as_deref().unwrap_or(&artifact.id),
            artifact.media_type,
            artifact.sha256,
            decision.attribution.as_ref().map(|a| format!("# Attribution: {a}\n")).unwrap_or_default(),
            match artifact.text_access.as_deref() {
                Some("ocr-uncertain") | Some("image-only") =>
                    "# NOTE: machine OCR of a scanned image; the text may contain errors. The scan is the primary source.\n",
                _ => "",
            }
        );
        out.emit(
            &serde_json::json!({"edition": edition.id, "artifact": artifact.id, "sha256": artifact.sha256, "text": text, "attribution": decision.attribution}),
            || format!("{header}\n{text}"),
        );
        return Ok(exit::OK);
    }
    match last_denial {
        Some(d) => Err(Error::new(Code::PolicyDenied, format!("{}: {} ({})", edition.title, d.explanation, d.reason_code))),
        None => Err(Error::new(
            Code::ContentUnavailable,
            format!("{} has no text that can be shown in a terminal; use --output to save a permitted file", edition.title),
        )),
    }
}

pub fn cite(root: Option<&Path>, args: &CiteArgs, out: &Out) -> Result<u8> {
    let target = Target::open(root, args.collection.as_deref(), args.trust.as_deref(), false)?;
    let edition = find_edition(&target, &args.edition)?;
    let format = CitationFormat::parse(&args.format).ok_or_else(|| Error::new(Code::Usage, "formats: text, bibtex, ris, csl-json"))?;
    let text = render(
        format,
        &CitationInput {
            edition,
            work: target.catalog.works.get(&edition.work_id),
            release: &target.release,
            release_sha256: target.digest.hex(),
            locator: args.locator.as_deref(),
        },
    );
    out.emit(&serde_json::json!({"format": format, "citation": text}), || text.clone());
    Ok(exit::OK)
}

fn print_report(out: &Out, report: &VerificationReport) {
    out.emit(report, || {
        let mut s = format!("Outcome: {:?}\nBundle: {}\n", report.outcome, report.bundle).to_uppercase().replacen("BUNDLE: ", "Bundle: ", 1);
        if let Some(t) = &report.collection_title {
            s.push_str(&format!("Collection: {t} ({})\n", report.collection_id.as_deref().unwrap_or("?")));
        }
        if let Some(r) = &report.active_release {
            s.push_str(&format!(
                "Active release: {} sha256:{} ({})\n",
                r.sequence,
                r.sha256,
                report.authentication.as_ref().and_then(|a| a.method.clone()).unwrap_or_else(|| "not authenticated".into())
            ));
        }
        if let Some(auth) = &report.authentication {
            match auth.delegation.as_ref().filter(|d| d.accepted) {
                Some(d) => s.push_str(&format!(
                    "Signed by delegate {} ({}) under a delegation signed by {} of {} custodians, valid {} to {}\n",
                    d.delegate.as_deref().unwrap_or("unnamed"),
                    d.delegate_key_id.as_deref().unwrap_or("?"),
                    d.custodian_signers,
                    d.threshold,
                    d.valid_from.map(|t| t.format()).unwrap_or_default(),
                    d.valid_until.map(|t| t.format()).unwrap_or_default()
                )),
                None => s.push_str(&format!("Custodian signatures: {} of {} required\n", auth.valid_signers, auth.threshold)),
            }
        }
        let c = &report.counts;
        s.push_str(&format!(
            "Objects: {} expected, {} valid, {} missing, {} altered ({} of {} bytes verified)\n",
            c.objects_expected, c.objects_valid, c.objects_missing, c.objects_corrupt, c.bytes_verified, c.bytes_expected
        ));
        for m in &report.missing {
            s.push_str(&format!("  MISSING {} {}\n", m.path, m.described_as.join("; ")));
        }
        for m in &report.corrupt {
            s.push_str(&format!("  ALTERED {} {} ({:?})\n", m.path, m.described_as.join("; "), m.problem));
        }
        for f in report.findings.iter().filter(|f| f.severity != Severity::Info) {
            s.push_str(&format!("  {:?} {} {}: {}\n", f.severity, f.code, f.subject, f.message));
        }
        s
    });
}

pub fn verify(path: &Path, trust: &Path, out: &Out) -> Result<u8> {
    let trust = TrustDoc::load(trust)?;
    let report =
        verify_bundle(path, &trust, &VerifyOptions { now: four_eve_core::clock::Clock::now(&four_eve_core::clock::SystemClock), skip_object_digests: false });
    print_report(out, &report);
    Ok(report.exit_code())
}

pub fn audit(root: Option<&Path>, path: Option<&Path>, trust: Option<&Path>, collection: Option<&str>, out: &Out) -> Result<u8> {
    if let Some(path) = path {
        let trust = trust.ok_or_else(|| Error::new(Code::Usage, "auditing a copy requires --trust with the trusted reference"))?;
        return verify(path, trust, out);
    }
    let mut ws = crate::common::open_workspace(root)?;
    let slug = collection.ok_or_else(|| Error::new(Code::Usage, "use --collection, or give a copy path and --trust"))?;
    if four_eve_storage::identity::load_collection(&ws, slug).is_err() && four_eve_storage::feeds::find(&ws, slug).is_ok() {
        // A followed collection: its mirror is read in full against the feed's own reference.
        let report = four_eve_storage::feeds::audit_mirror(&mut ws, slug)?;
        if !out.json {
            print_report(out, &report);
        }
        out.emit(&report, || format!("Mirror {slug}: {:?}", report.outcome));
        return Ok(report.exit_code());
    }
    let audit = four_eve_storage::release::audit_collection(&mut ws, slug)?;
    if !out.json {
        print_report(out, &audit.bundle);
    }
    out.emit(&audit, || {
        format!(
            "Custody vault: {} checked, {} valid, {} problem(s)\n{}",
            audit.vault_checked,
            audit.vault_valid,
            audit.vault_problems.len(),
            audit.vault_problems.iter().map(|f| format!("  {} {}: {}", f.code, f.subject, f.message)).collect::<Vec<_>>().join("\n")
        )
    });
    Ok(if audit.vault_problems.is_empty() { audit.bundle.exit_code() } else { exit::VERIFICATION_FAILED })
}

pub fn restore(args: &RestoreArgs, out: &Out) -> Result<u8> {
    if args.discard_staging {
        let removed = discard_staging(&args.output)?;
        out.emit(&serde_json::json!({"discarded": removed}), || {
            if removed { "Discarded the interrupted restore; nothing was published.".into() } else { "No interrupted restore found.".into() }
        });
        return Ok(exit::OK);
    }
    let trust_path = args.trust.as_ref().ok_or_else(|| Error::new(Code::Usage, "--trust is required"))?;
    let trust = TrustDoc::load(trust_path)?;
    let probe: Box<dyn SpaceProbe> = match args.test_available_bytes {
        Some(n) => Box::new(FixedSpaceProbe(n)),
        None => Box::new(FsSpaceProbe),
    };
    out.progress(&format!("Restoring from {} source(s) into {}...", args.sources.len(), args.output.display()));
    let request = RestoreRequest {
        sources: args.sources.clone(),
        trust: &trust,
        output: args.output.clone(),
        collection: args.collection.clone(),
        salvage: args.salvage,
        resume: args.resume,
        space: probe.as_ref(),
        fault: FaultPlan { fail_after_items: args.test_interrupt_after },
        now: four_eve_core::clock::Clock::now(&four_eve_core::clock::SystemClock),
        generator: four_eve_core::generator(),
        post_stage: None,
    };
    match run_restore(&request) {
        Ok(mut report) => {
            let index_note = finish_restore(&args.output, trust_path, &mut report)?;
            out.emit(&report, || format!("{}\n{index_note}\nReport: {}", report.to_text(), args.output.join("local").join("restore-report.txt").display()));
            Ok(if report.outcome == "complete" { exit::OK } else { exit::INCOMPLETE })
        }
        Err((e, report)) => {
            report_failure(out, &e, &report);
            Ok(e.code.exit_code())
        }
    }
}

/// After a successful restore: keep the trusted reference beside the bundle (`local/trust.json`)
/// and rebuild its search index, so it can be served at once. Returns a note on the index.
pub fn finish_restore(output: &Path, trust_path: &Path, report: &mut four_eve_core::restore::RestoreReport) -> Result<String> {
    let trust_bytes =
        std::fs::read(if trust_path.is_dir() { trust_path.join("trust.json") } else { trust_path.to_path_buf() }).map_err(|e| Error::io("trust", &e))?;
    four_eve_core::fsutil::write_atomic(&output.join("local").join("trust.json"), &trust_bytes)?;
    Ok(match Target::open(Some(output), None, Some(trust_path), false).and_then(|t| build_catalog(&t, "public", None, None)) {
        Ok(stats) => format!("Search index rebuilt: {} editions.", stats.editions_indexed),
        Err(e) => {
            report.findings.push(four_eve_core::Finding::warning(e.code, "local/index", format!("search index not rebuilt: {}", e.message)));
            format!("Search index NOT rebuilt: {}", e.message)
        }
    })
}

/// Print one JSON document (the report plus the error) or the human report, and the error on stderr.
pub fn report_failure(out: &Out, err: &Error, report: &four_eve_core::restore::RestoreReport) {
    if out.json {
        let mut value = serde_json::to_value(report).unwrap_or_default();
        value["error"] = serde_json::json!({"code": err.code, "message": err.message, "subject": err.subject});
        println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
    } else {
        println!("{}", report.to_text().trim_end());
    }
    eprintln!("error {}: {}", err.code, err.message);
}

pub fn serve(root: Option<&Path>, args: &ServeArgs, out: &Out) -> Result<u8> {
    crate::server::run(root, args, out)
}

pub fn doctor(root: Option<&Path>, out: &Out) -> Result<u8> {
    let mut checks: Vec<(String, String, String)> = Vec::new();
    let mut push = |name: &str, status: &str, detail: String| checks.push((name.to_owned(), status.to_owned(), detail));
    push("4eve", "ok", four_eve_core::generator());
    let root = root_or_cwd(root);
    let kind = if four_eve_storage::Workspace::is_workspace(&root) {
        "workspace"
    } else if root.join("format.json").is_file() {
        "bundle"
    } else {
        "none"
    };
    push("target", if kind == "none" { "warn" } else { "ok" }, format!("{} is a {kind}", root.display()));
    match FsSpaceProbe.available(&root) {
        Ok(n) => push("free space", if n < 1024 * 1024 * 1024 { "warn" } else { "ok" }, format!("{:.1} GB available", n as f64 / 1e9)),
        Err(e) => push("free space", "warn", e.to_string()),
    }
    let clock = four_eve_core::clock::Clock::now(&four_eve_core::clock::SystemClock);
    push("clock", if clock.is_some() { "ok" } else { "fail" }, clock.map(|t| t.format()).unwrap_or_else(|| "unknown".into()));
    for python in ["python", "python3"] {
        match std::process::Command::new(python).args(["-c", "import sys;import cryptography;print(sys.version.split()[0], cryptography.__version__)"]).output()
        {
            Ok(o) if o.status.success() => {
                push("independent verifier", "ok", format!("{python} {} with cryptography", String::from_utf8_lossy(&o.stdout).trim()));
                break;
            }
            Ok(_) => push("independent verifier", "warn", format!("{python} found but the 'cryptography' package is missing; signatures would be NOT CHECKED")),
            Err(_) => continue,
        }
    }
    if kind == "bundle" || kind == "workspace" {
        match resolve_bundle(Some(&root), None).and_then(|b| open_index(&b, "public").map(|i| i.snapshot().clone())) {
            Ok(s) => push("search index", "ok", format!("release {} built {}", s.release_sequence, s.built_at)),
            Err(e) => push("search index", "warn", format!("{}: {}", e.code, e.message)),
        }
    }
    let failed = checks.iter().any(|c| c.1 == "fail");
    let list: Vec<serde_json::Value> = checks.iter().map(|(n, s, d)| serde_json::json!({"check": n, "status": s, "detail": d})).collect();
    out.emit(&list, || checks.iter().map(|(n, s, d)| format!("[{s:>4}] {n}: {d}")).collect::<Vec<_>>().join("\n"));
    Ok(if failed { exit::FAILURE } else { exit::OK })
}
