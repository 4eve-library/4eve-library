//! Optional OCR (feature `intelligence`): recognize the scans of an import directory with a
//! local engine, or take another engine's hOCR, and add the recognized text and an OCR layer
//! (page coordinates, per-word confidence) as separately attributed files derived from each
//! scan. The result is a new import directory that goes through review like any other.

use crate::OcrPrepareArgs;
use crate::common::{Out, clock_from_env};
use four_eve_core::clock::Timestamp;
use four_eve_core::error::{Code, Error, Result, exit};
use four_eve_core::ocr::{OCR_LAYER_MEDIA_TYPE, OcrLayer};
use four_eve_core::paths::{RelPath, sanitize_component};
use four_eve_core::strict_json::{self, Limits};
use four_eve_intelligence::ocr::{OcrProvider, Tesseract, parse_hocr};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;

const MANIFEST: &str = "4eve-import.json";

fn io(path: &Path, e: &std::io::Error) -> Error {
    Error::io(path.display(), e)
}

/// Copy a directory tree of regular files; links and special files are refused.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).map_err(|e| io(to, &e))?;
    for entry in std::fs::read_dir(from).map_err(|e| io(from, &e))? {
        let entry = entry.map_err(|e| io(from, &e))?;
        let kind = entry.file_type().map_err(|e| io(&entry.path(), &e))?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target).map_err(|e| io(&target, &e))?;
        } else {
            return Err(Error::new(Code::ImportUnsafeContent, format!("{} is a link or special file; it was not copied", entry.path().display())));
        }
    }
    Ok(())
}

fn base_type(media_type: &str) -> String {
    media_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// Whether an edition's declared rights include an `ocr` grant valid at `now`. Recognition is a
/// use of its own: reading or download permission never implies it. Unreadable dates count
/// against the grant. The rights review still decides before anything derived is published.
fn grants_ocr(rights: &Value, now: Option<Timestamp>) -> bool {
    let at = |field: &Value| field.as_str().map(Timestamp::parse);
    rights["grants"].as_array().is_some_and(|grants| {
        grants.iter().any(|g| {
            let action = g["actions"].as_array().is_some_and(|a| a.iter().any(|x| x == "ocr"));
            let started = match (at(&g["valid_from"]), now) {
                (None, _) => true,
                (Some(Ok(from)), Some(now)) => from <= now,
                _ => false,
            };
            let current = match (at(&g["valid_until"]), now) {
                (None, _) => true,
                (Some(Ok(until)), Some(now)) => now <= until,
                _ => false,
            };
            action && started && current
        })
    })
}

pub fn prepare(args: &OcrPrepareArgs, out: &Out) -> Result<u8> {
    let OcrPrepareArgs { dir, output, languages, tesseract, tesseract_args, hocr } = args;
    let manifest_path = dir.join(MANIFEST);
    let bytes = std::fs::read(&manifest_path).map_err(|_| Error::new(Code::ImportInvalid, format!("{} has no {MANIFEST}", dir.display())))?;
    let mut manifest: Value = strict_json::parse(&bytes, &Limits::DOCUMENT)?;
    if output.exists() && std::fs::read_dir(output).map(|mut d| d.next().is_some()).unwrap_or(true) {
        return Err(Error::new(Code::DestinationExists, format!("{} is not empty; choose a new directory", output.display())));
    }
    let provider = Tesseract {
        binary: tesseract.clone(),
        extra: tesseract_args.as_deref().map(|a| a.split_whitespace().map(str::to_owned).collect()).unwrap_or_default(),
    };
    if hocr.is_none() {
        // Fail before copying anything when the engine is missing.
        provider.version()?;
    }
    copy_tree(dir, output)?;
    let now = clock_from_env()?.now();
    let performed = now.map(Timestamp::format);
    let mut done = Vec::new();
    let editions =
        manifest.get_mut("editions").and_then(Value::as_array_mut).ok_or_else(|| Error::new(Code::ImportInvalid, "the manifest lists no editions"))?;
    for edition in editions.iter_mut() {
        let edition_key = edition["key"].as_str().unwrap_or_default().to_owned();
        let edition_language = edition["language"].as_str().unwrap_or("en").to_owned();
        let permitted = grants_ocr(&edition["rights"], now);
        let Some(files) = edition.get_mut("files").and_then(Value::as_array_mut) else { continue };
        let scans: Vec<usize> = (0..files.len())
            .filter(|i| base_type(files[*i]["media_type"].as_str().unwrap_or_default()).starts_with("image/") && files[*i]["role"] == "original")
            .collect();
        for index in scans {
            let path = RelPath::parse(files[index]["path"].as_str().unwrap_or_default())?;
            let mut keys: BTreeSet<String> = files.iter().filter_map(|f| f["key"].as_str().map(str::to_owned)).collect();
            let stem = sanitize_component(Path::new(path.as_str()).file_stem().and_then(|s| s.to_str()).unwrap_or("scan"), "scan");
            let scan_key = match files[index]["key"].as_str() {
                Some(k) => k.to_owned(),
                None => {
                    let mut k = format!("{stem}-scan");
                    while keys.contains(&k) {
                        k.push('_');
                    }
                    files[index]["key"] = json!(k);
                    keys.insert(k.clone());
                    k
                }
            };
            if files.iter().any(|f| f["derived_from"] == scan_key.as_str() && f["role"] == "ocr") {
                done.push(json!({"edition": edition_key, "scan": path.as_str(), "skipped": "already has OCR text"}));
                continue;
            }
            if !permitted {
                done.push(json!({"edition": edition_key, "scan": path.as_str(), "skipped": "the declared rights do not grant ocr"}));
                continue;
            }
            let langs = if languages.is_empty() { vec![edition_language.clone()] } else { languages.clone() };
            let image = output.join(path.as_str());
            out.progress(&format!("Recognizing {} ({})...", path.as_str(), langs.join(", ")));
            let mut layer: OcrLayer = match hocr {
                Some(hocr_dir) => {
                    let file_name = Path::new(path.as_str()).file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    let source = hocr_dir.join(format!("{file_name}.hocr"));
                    let text = std::fs::read_to_string(&source).map_err(|e| io(&source, &e))?;
                    let mut layer = parse_hocr(&text, &langs)?;
                    layer.engine.configuration = Some(format!("hOCR supplied for languages {}", langs.join("+")));
                    layer
                }
                None => provider.recognize(&image, &langs)?,
            };
            layer.languages = langs.clone();
            layer.validate()?;
            let rel_dir = Path::new("ocr");
            std::fs::create_dir_all(output.join(rel_dir)).map_err(|e| io(output, &e))?;
            let (text_rel, layer_rel) = (format!("ocr/{stem}.txt"), format!("ocr/{stem}.ocr.json"));
            for rel in [&text_rel, &layer_rel] {
                if output.join(rel).exists() {
                    return Err(Error::new(Code::DestinationExists, format!("{rel} already exists in the import directory")));
                }
            }
            std::fs::write(output.join(&text_rel), layer.text()).map_err(|e| io(output, &e))?;
            std::fs::write(output.join(&layer_rel), strict_json::to_document_bytes(&layer)?).map_err(|e| io(output, &e))?;
            let mut transformation = json!({"tool": layer.engine.name, "tool_version": layer.engine.version});
            if let Some(c) = &layer.engine.configuration {
                transformation["configuration"] = json!(c);
            }
            if let Some(p) = &performed {
                transformation["performed"] = json!(p);
            }
            let mut quality =
                json!({"kind": "ocr-confidence", "note": "Mean word confidence reported by the engine, not a measured accuracy; check it against the scan."});
            if let Some(score) = layer.mean_confidence_permille() {
                quality["score_permille"] = json!(score);
            }
            let unique = |base: String, keys: &mut BTreeSet<String>| {
                let mut k = base;
                while keys.contains(&k) {
                    k.push('_');
                }
                keys.insert(k.clone());
                k
            };
            let text_key = unique(format!("{stem}-ocr"), &mut keys);
            let layer_key = unique(format!("{stem}-ocr-layer"), &mut keys);
            files.push(json!({
                "path": text_rel, "key": text_key, "media_type": "text/plain; charset=utf-8", "role": "ocr",
                "label": format!("Machine OCR ({} {}, uncertain)", layer.engine.name, layer.engine.version),
                "derived_from": scan_key, "text_access": "ocr-uncertain", "transformation": transformation, "quality": quality,
            }));
            files.push(json!({
                "path": layer_rel, "key": layer_key, "media_type": OCR_LAYER_MEDIA_TYPE, "role": "ocr-layer",
                "label": "OCR word positions and confidence", "derived_from": scan_key, "transformation": transformation, "quality": quality,
            }));
            done.push(json!({
                "edition": edition_key, "scan": path.as_str(), "languages": langs, "engine": layer.engine,
                "pages": layer.pages.len(), "words": layer.word_count(), "mean_confidence_permille": layer.mean_confidence_permille(),
                "files": [text_rel, layer_rel],
            }));
        }
    }
    std::fs::write(output.join(MANIFEST), strict_json::to_document_bytes(&manifest)?).map_err(|e| io(output, &e))?;
    let result = json!({"output": output.display().to_string(), "scans": done, "next": format!("4eve import {} --collection <slug> --stage --as <curator>", output.display())});
    out.emit(&result, || {
        let mut s = String::new();
        for d in &done {
            match d.get("skipped") {
                Some(why) => s.push_str(&format!(
                    "{} [{}]: skipped, {}\n",
                    d["scan"].as_str().unwrap_or(""),
                    d["edition"].as_str().unwrap_or(""),
                    why.as_str().unwrap_or("")
                )),
                None => s.push_str(&format!(
                    "{} [{}]: {} words on {} page(s), mean confidence {}\n",
                    d["scan"].as_str().unwrap_or(""),
                    d["edition"].as_str().unwrap_or(""),
                    d["words"],
                    d["pages"],
                    d["mean_confidence_permille"].as_u64().map(|p| format!("{:.1}%", p as f64 / 10.0)).unwrap_or_else(|| "not reported".into())
                )),
            }
        }
        s.push_str(&format!(
            "\nWritten to {}. OCR is uncertain: stage and review it like any import:\n  {}",
            output.display(),
            result["next"].as_str().unwrap_or("")
        ));
        s
    });
    Ok(exit::OK)
}
