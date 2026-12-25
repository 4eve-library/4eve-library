//! `4eve demo`: one guarded command that builds an isolated, fully explained demonstration.

use crate::bundle_cmds::build_catalog;
use crate::common::{Out, Target, clock_from_env, recovery_kit};
use crate::fixtures;
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::fsutil::{FsSpaceProbe, is_occupied};
use four_eve_core::model::TrustDoc;
use four_eve_core::restore::{FaultPlan, RestoreRequest, restore};
use four_eve_core::verify::{VerifyOptions, verify_bundle};
use four_eve_storage::identity::{NewCollection, create_collection, create_identity};
use four_eve_storage::import::{ImportLimits, import_directory};
use four_eve_storage::release::{create_release, export_collection, export_trust};
use four_eve_storage::review::{Decision, decide, review_list};
use four_eve_storage::{Deployment, Workspace};
use serde_json::{Value, json};
use std::path::Path;

fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    let (files, _) = four_eve_core::fsutil::list_files(src).map_err(|e| Error::io(src.display(), &e))?;
    for rel in files {
        let from = rel.split('/').fold(src.to_path_buf(), |a, c| a.join(c));
        let to = rel.split('/').fold(dst.to_path_buf(), |a, c| a.join(c));
        four_eve_storage::release::copy_any(&from, &to)?;
    }
    Ok(())
}

fn object_for(bundle: &Path, target: &Target, label: &str) -> Result<std::path::PathBuf> {
    let a = target.catalog.artifacts.values().find(|a| a.label.as_deref() == Some(label)).ok_or_else(|| fixtures::edition_key_error(label))?;
    Ok(bundle.join(a.sha256.object_path()))
}

pub fn run(workdir: &Path, out: &Out) -> Result<u8> {
    if is_occupied(workdir) {
        return Err(Error::new(Code::DestinationExists, format!("{} is not empty; the demo only writes to a new or empty directory", workdir.display())));
    }
    let mut log: Vec<Value> = Vec::new();
    let mut step = |name: &str, detail: Value| {
        eprintln!("[demo] {name}");
        log.push(json!({"step": name, "detail": detail}));
    };
    let fx_recovery = workdir.join("fixtures").join("recovery");
    let fx_library = workdir.join("fixtures").join("demo-library");
    fixtures::write_recovery(&fx_recovery)?;
    fixtures::write_demo_library(&fx_library)?;
    let legacy_digest = fixtures::write_legacy(&workdir.join("fixtures").join("legacy-v1"))?;
    step("fixtures written", json!({"recovery": fx_recovery, "library": fx_library, "legacy_trusted_digest": legacy_digest}));

    // Workspace, test identities and the recovery collection.
    let ws_root = workdir.join("library");
    let mut ws = Workspace::init(&ws_root, Deployment::Demo, clock_from_env()?)?;
    create_identity(&mut ws, "ana-curator", &["curator".into()])?;
    create_identity(&mut ws, "radu-reviewer", &["rights-reviewer".into()])?;
    step("test identities created", json!({"curator": "ana-curator", "reviewer": "radu-reviewer", "note": "local TEST identities; demo workspace only"}));
    create_collection(
        &mut ws,
        &NewCollection {
            slug: "recovery",
            title: "Recovery fixture: River, Lamp and Shelf",
            description: Some("Mandatory recovery fixture. Original test texts with test-only permission."),
            languages: &["en".into()],
            curators: &["ana-curator".into()],
            reviewers: &["radu-reviewer".into()],
            separation_of_duties: true,
            succession: Some("If the curator disappears, keep the last verified release and start a separately identified successor collection."),
            threshold: 1,
        },
    )?;
    let summary = import_directory(&mut ws, &fx_recovery, "recovery", "ana-curator", &ImportLimits::default())?;
    step("recovery fixture staged (not published)", json!({"staged": summary.staged.len(), "rejected": summary.rejected.len()}));
    for item in review_list(&ws, "recovery", &["staged"])? {
        decide(
            &mut ws,
            &item.item_id,
            Decision::Approve,
            "radu-reviewer",
            "Demo approval: test-only permission confirmed against fixtures/recovery/4eve-import.json",
        )?;
    }
    step("explicit approvals recorded by radu-reviewer (separation of duties)", json!({}));
    let release = create_release(&mut ws, "recovery", "ana-curator", &recovery_kit())?.published()?;
    step("release signed by ana-curator", json!({"sequence": release.sequence, "sha256": release.sha256}));
    let trusted = workdir.join("trusted-reference");
    let fingerprint = export_trust(&mut ws, "recovery", &trusted)?;
    step("trusted reference written separately", json!({"path": trusted, "fingerprint": fingerprint}));
    let export = workdir.join("media").join("export");
    export_collection(&mut ws, "recovery", &export, None).map_err(|(e, _)| e)?;
    step("bundle exported to media", json!({"path": export}));

    // Two incomplete copies: river removed from A; one byte of lamp changed in B.
    let trust = TrustDoc::load(&trusted)?;
    let target = Target::open(Some(&export), None, Some(&trusted), true)?;
    let copy_a = workdir.join("media").join("copy-a");
    let copy_b = workdir.join("media").join("copy-b");
    copy_tree(&export, &copy_a)?;
    copy_tree(&export, &copy_b)?;
    let river_a = object_for(&copy_a, &target, "river.txt")?;
    std::fs::remove_file(&river_a).map_err(|e| Error::io(river_a.display(), &e))?;
    let lamp_b = object_for(&copy_b, &target, "lamp.txt")?;
    let mut bytes = std::fs::read(&lamp_b).map_err(|e| Error::io(lamp_b.display(), &e))?;
    bytes[10] ^= 0x20;
    std::fs::write(&lamp_b, &bytes).map_err(|e| Error::io(lamp_b.display(), &e))?;
    step("copy A lost river.txt; copy B has one altered byte in lamp.txt (same size)", json!({"copy_a": copy_a, "copy_b": copy_b}));

    let now = four_eve_core::clock::Clock::now(&four_eve_core::clock::SystemClock);
    let audit_a = verify_bundle(&copy_a, &trust, &VerifyOptions { now, skip_object_digests: false });
    let audit_b = verify_bundle(&copy_b, &trust, &VerifyOptions { now, skip_object_digests: false });
    step("audit of copy A", json!({"outcome": audit_a.outcome, "missing": audit_a.missing.iter().map(|m| &m.described_as).collect::<Vec<_>>()}));
    step("audit of copy B", json!({"outcome": audit_b.outcome, "altered": audit_b.corrupt.iter().map(|m| &m.described_as).collect::<Vec<_>>()}));

    let restored = workdir.join("restored");
    let probe = FsSpaceProbe;
    let request = |sources: Vec<std::path::PathBuf>, output: std::path::PathBuf, salvage: bool| RestoreRequest {
        sources,
        trust: &trust,
        output,
        collection: None,
        salvage,
        resume: false,
        space: &probe,
        fault: FaultPlan::default(),
        now,
        generator: four_eve_core::generator(),
        post_stage: None,
    };
    let report = restore(&request(vec![copy_a.clone(), copy_b.clone()], restored.clone(), false)).map_err(|(e, _)| e)?;
    four_eve_core::fsutil::write_atomic(
        &restored.join("local").join("trust.json"),
        &std::fs::read(trusted.join("trust.json")).map_err(|e| Error::io("trust", &e))?,
    )?;
    let provenance: Vec<Value> =
        report.provenance.iter().filter(|p| p.kind == "object").map(|p| json!({"object": p.described_as, "from": p.source, "attempts": p.attempts})).collect();
    step("restored from A + B into a fresh destination", json!({"outcome": report.outcome, "provenance": provenance}));
    let target = Target::open(Some(&restored), None, None, true)?;
    let stats = build_catalog(&target, "public", Some("test"), None)?;
    step("search index rebuilt offline", json!({"editions": stats.editions_indexed}));

    // Final-copy loss: river also missing from B.
    let copy_b2 = workdir.join("media").join("copy-b-without-river");
    copy_tree(&copy_b, &copy_b2)?;
    std::fs::remove_file(object_for(&copy_b2, &target, "river.txt")?).map_err(|e| Error::io("river", &e))?;
    let failed = restore(&request(vec![copy_a.clone(), copy_b2.clone()], workdir.join("restored-should-not-exist"), false));
    let gap = match &failed {
        Err((e, report)) => {
            json!({"code": e.code, "missing": report.missing.iter().map(|m| &m.described_as).collect::<Vec<_>>(), "published": workdir.join("restored-should-not-exist").exists()})
        }
        Ok(_) => json!({"unexpected": "restore succeeded"}),
    };
    step("final valid copy of river.txt removed: full restore refused", gap);
    let salvage = restore(&request(vec![copy_a.clone(), copy_b2.clone()], workdir.join("salvage-partial"), true)).map_err(|(e, _)| e)?;
    step(
        "opt-in salvage produced a labeled partial copy",
        json!({"outcome": salvage.outcome, "missing_list": workdir.join("salvage-partial").join("salvage").join("missing.json")}),
    );

    // Tampered inventory: the release manifest changed in a third copy.
    let copy_c = workdir.join("media").join("copy-c-tampered");
    copy_tree(&export, &copy_c)?;
    let manifest = copy_c.join("releases").join("1").join("release.json");
    let text = std::fs::read_to_string(&manifest).map_err(|e| Error::io("manifest", &e))?;
    std::fs::write(&manifest, text.replacen("Recovery fixture", "Recovery fixture (tampered)", 1)).map_err(|e| Error::io("manifest", &e))?;
    let tampered = verify_bundle(&copy_c, &trust, &VerifyOptions { now, skip_object_digests: false });
    step(
        "tampered inventory refused",
        json!({"outcome": tampered.outcome, "codes": tampered.findings.iter().filter(|f| f.severity == four_eve_core::Severity::Error).map(|f| f.code).collect::<Vec<_>>()}),
    );

    // Product demo library: 13 works, a hold, two corrections (a title and a transcription) and a
    // withdrawal across two releases.
    create_collection(
        &mut ws,
        &NewCollection {
            slug: "demo",
            title: "4Eve demo collection",
            description: Some("Original sample works with fictional metadata and test-only permissions. Not a real library."),
            languages: &["en".into(), "ro".into(), "el".into()],
            curators: &["ana-curator".into()],
            reviewers: &["radu-reviewer".into()],
            separation_of_duties: true,
            succession: None,
            threshold: 1,
        },
    )?;
    let lib = import_directory(&mut ws, &fx_library, "demo", "ana-curator", &ImportLimits::default())?;
    for item in review_list(&ws, "demo", &["staged"])? {
        if item.rights_basis == "unknown" {
            decide(&mut ws, &item.item_id, Decision::Hold, "radu-reviewer", "Rights unknown; held for review")?;
        } else {
            decide(&mut ws, &item.item_id, Decision::Approve, "radu-reviewer", "Demo approval: original fixture with test-only permission")?;
        }
    }
    let r1 = create_release(&mut ws, "demo", "ana-curator", &recovery_kit())?.published()?;
    let withdrawn = review_list(&ws, "demo", &["published"])?.into_iter().find(|i| i.title == "The Withdrawn Map").map(|i| i.edition_id);
    if let Some(id) = &withdrawn {
        four_eve_storage::review::withdraw(&mut ws, id, "PUBLISHED_IN_ERROR", "ana-curator")?;
    }
    let corrected = review_list(&ws, "demo", &["published"])?.into_iter().find(|i| i.title == "Drumul spre Targu Jiu").map(|i| i.edition_id);
    if let Some(id) = &corrected {
        four_eve_storage::review::correct(
            &mut ws,
            id,
            "title",
            "Drumul spre Târgu Jiu",
            "Restored the diacritics missing from the title page transcription.",
            "ana-curator",
        )?;
    }
    let mill = review_list(&ws, "demo", &["published"])?.into_iter().find(|i| i.title == "Register of the Old Mill, 1887").map(|i| i.edition_id);
    if let Some(id) = &mill {
        four_eve_storage::transcribe::correct_text(
            &mut ws,
            &four_eve_storage::transcribe::NewText {
                edition: id,
                corrects: None,
                text: crate::demo_texts::MILL_PAGE_TEXT.as_bytes(),
                note: "Moved the transcriber's remark out of the page text; the page itself carries no such note.",
                actor: "radu-reviewer",
            },
        )?;
    }
    let picks = ["The Lighthouse Keeper's Almanac", "A Grammar of Small Things", "Register of the Old Mill, 1887", "Notes on Winter Bees"];
    let candidates = review_list(&ws, "demo", &["approved", "published"])?;
    let mut featured: Vec<String> = Vec::new();
    for title in picks {
        if let Some(item) = candidates.iter().filter(|i| i.title == title).min_by(|a, b| a.edition_id.cmp(&b.edition_id)) {
            featured.push(item.edition_id.clone());
        }
    }
    four_eve_storage::identity::set_featured(&mut ws, "demo", "ana-curator", &featured)?;
    let r2 = create_release(&mut ws, "demo", "ana-curator", &recovery_kit())?.published()?;
    drop(ws);
    let demo_target = Target::open(Some(&ws_root), Some("demo"), None, true)?;
    build_catalog(&demo_target, "public", None, None)?;
    #[cfg(feature = "intelligence")]
    {
        let built = crate::intel_cmds::build_passages(&demo_target, "public", None)?;
        step(
            "passage index for the research assistant (optional): only texts the public may index, read and have machine-processed",
            json!({"passages": built.passages, "editions": built.editions, "without_permitted_text": built.editions_without_permitted_text, "model": built.model}),
        );
    }
    let rec_target = Target::open(Some(&ws_root), Some("recovery"), None, true)?;
    build_catalog(&rec_target, "public", None, None)?;
    step(
        "demo library: two signed releases with a hold, corrections of a title and of a transcription, and a withdrawal",
        json!({"staged": lib.staged.len(), "release_1": r1.sequence, "release_2": r2.sequence, "editions": r2.editions, "metadata_only": r2.metadata_only.len(), "withdrawn": withdrawn, "corrected": corrected, "text_corrected": mill}),
    );

    let python = format!(
        "python {} verify {} --trust {}",
        restored.join("recovery").join("four_eve_recovery.py").display(),
        restored.display(),
        trusted.join("trust.json").display()
    );
    let next = vec![
        format!("4eve search river --root {}", restored.display()),
        format!("4eve read River --purpose test --root {}", restored.display()),
        python,
        format!("4eve serve --root {} --collection demo --listen 127.0.0.1:8080", ws_root.display()),
    ];
    #[cfg(feature = "intelligence")]
    let next = {
        let mut next = next;
        next.push(format!("4eve ask \"When is the lamp cleaned?\" --root {} --collection demo", ws_root.display()));
        next
    };
    step("next commands", json!(next));
    let result = json!({"workdir": workdir, "steps": log});
    four_eve_core::fsutil::write_atomic(&workdir.join("demo-report.json"), &four_eve_core::strict_json::to_document_bytes(&result)?)?;
    out.emit(&result, || {
        format!(
            "Demo complete in {}\n\nCopy A audit: {:?} (missing river.txt)\nCopy B audit: {:?} (altered lamp.txt)\nRestore A+B: {} -> {}\nFinal-copy loss: full restore refused; salvage produced a labeled PARTIAL copy\nTampered inventory: {:?}\nDemo library: release {} with {} editions\n\nTry next:\n  {}\n\nFull step log: {}",
            workdir.display(),
            audit_a.outcome,
            audit_b.outcome,
            report.outcome,
            restored.display(),
            tampered.outcome,
            r2.sequence,
            r2.editions,
            next.join("\n  "),
            workdir.join("demo-report.json").display()
        )
    });
    Ok(exit::OK)
}
