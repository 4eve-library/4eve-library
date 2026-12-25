//! The read-only bundle view other nodes sync from (`4eve serve --share`, spec/v1/SYNC.md §4).
//! It serves what an export of the release in use contains: the format and pointer files,
//! release manifests with their authentication files, the active release's segments and
//! support files, and the objects it includes. It never serves custody-only bytes, bytes that
//! fail their checksum, or bytes of items withdrawn or disputed since that release.

use crate::common::Target;
use crate::server::{AppState, Shared, from_error, json_ok, parse_range, problem};
use axum::body::Body;
use axum::extract::{Path as AxPath, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use four_eve_core::bundle::{self, read_limited};
use four_eve_core::digest::{FileCheck, Sha256Digest, check_file};
use four_eve_core::model::{ReleaseDoc, ReleaseRef};
use four_eve_core::paths::RelPath;
use four_eve_core::strict_json::Limits;
use four_eve_core::sync::{self, FEED_HEAD_SCHEMA, Head, HeadRelease};
use serde_json::{Value, json};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

fn disabled(state: &AppState) -> Option<Response> {
    (!state.share)
        .then(|| problem(StatusCode::NOT_FOUND, "SHARING_DISABLED", "this node does not share bundles with other nodes; start it with `4eve serve --share`"))
}

fn library(state: &AppState, slug: &str) -> Result<std::sync::Arc<crate::server::Library>, Response> {
    state
        .libraries
        .read()
        .expect("lock")
        .get(slug)
        .cloned()
        .ok_or_else(|| problem(StatusCode::NOT_FOUND, "COLLECTION_NOT_FOUND", "no such collection on this node"))
}

/// `GET /bundle/v1`: protocol versions and the collections this node shares.
pub async fn capabilities(State(state): State<Shared>) -> Response {
    if let Some(r) = disabled(&state) {
        return r;
    }
    let libraries = state.libraries.read().expect("lock");
    let collections: Vec<Value> = libraries
        .iter()
        .map(|(slug, l)| {
            let t = l.current();
            json!({"name": slug, "collection_id": t.release.collection.id, "title": t.release.collection.title,
                "active_release": {"sequence": t.release.sequence, "sha256": t.digest}, "head": format!("/bundle/v1/{slug}/head")})
        })
        .collect();
    json_ok(json!({"schema": "4eve.sync-capabilities/1", "protocol": "4eve-bundle-view", "versions": [1], "collections": collections}), "no-cache")
}

/// `GET /bundle/v1/inventory`: this node's inventory of every copy it holds, signed by its node
/// key so that peers can attribute it to the key they pinned.
pub async fn inventory(State(state): State<Shared>) -> Response {
    if let Some(r) = disabled(&state) {
        return r;
    }
    let root = state.root.clone();
    let result = tokio::task::spawn_blocking(move || {
        let ws = crate::common::open_workspace(Some(&root))?;
        four_eve_storage::placement::inventory(&ws)
    })
    .await;
    match result {
        Ok(Ok(signed)) => json_ok(serde_json::to_value(&signed).unwrap_or_default(), "no-store"),
        Ok(Err(e)) => from_error(&e),
        Err(_) => problem(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", "the inventory could not be computed"),
    }
}

/// `GET /bundle/v1/{c}/head`: the releases held, up to the one in use, with their digests.
pub async fn head(State(state): State<Shared>, AxPath(slug): AxPath<String>) -> Response {
    if let Some(r) = disabled(&state) {
        return r;
    }
    let l = match library(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let t = l.current();
    let (sequences, _) = bundle::list_releases(&l.bundle);
    let releases = sequences
        .into_iter()
        .filter(|s| *s <= t.release.sequence)
        .map(|sequence| HeadRelease {
            sequence,
            sha256: read_limited(&l.bundle.join(ReleaseDoc::manifest_path(sequence)), Limits::DOCUMENT.max_bytes as u64)
                .ok()
                .map(|b| Sha256Digest::of_bytes(&b)),
            authentication: sync::authentication_paths(&l.bundle, sequence),
        })
        .collect();
    let head = Head {
        schema: FEED_HEAD_SCHEMA.to_owned(),
        collection_id: Some(t.release.collection.id.clone()),
        title: Some(t.release.collection.title.clone()),
        active_release: Some(ReleaseRef { sequence: t.release.sequence, sha256: t.digest.clone() }),
        releases,
    };
    json_ok(serde_json::to_value(&head).unwrap_or_default(), "no-cache")
}

enum Allowed {
    /// Authenticated by signatures or a manifest, not by a digest known here.
    Plain,
    Digest(Sha256Digest, u64),
}

fn classify(t: &Target, path: &str) -> Option<Allowed> {
    if path == "format.json" || path == "collection.json" {
        return Some(Allowed::Plain);
    }
    let active = t.release.sequence;
    if let Some(rest) = path.strip_prefix("releases/") {
        let (n, tail) = rest.split_once('/')?;
        let seq: u64 = n.parse().ok()?;
        if n != seq.to_string() || seq == 0 || seq > active {
            return None;
        }
        if tail == "release.json" || sync::is_authentication_path(seq, path) {
            return Some(Allowed::Plain);
        }
        if seq == active {
            if let Some(s) = t.release.segments.iter().find(|s| s.path == path) {
                return Some(Allowed::Digest(s.sha256.clone(), s.bytes));
            }
            if let Some(f) = t.release.files.iter().find(|f| ReleaseDoc::file_copy_path(active, &f.path) == path) {
                return Some(Allowed::Digest(f.sha256.clone(), f.bytes));
            }
        }
        return None;
    }
    let rest = path.strip_prefix("objects/sha256/")?;
    let (prefix, hex) = rest.split_once('/')?;
    if hex.len() < 2 || &hex[..2] != prefix {
        return None;
    }
    let digest = Sha256Digest::parse(hex).ok()?;
    let restrictions = t.restrictions().ok()?;
    let mut bytes = None;
    let open = t.catalog.artifacts.values().filter(|a| a.included && a.sha256 == digest).any(|a| {
        bytes = Some(a.bytes);
        let work = t.catalog.editions.get(&a.edition_id).map_or("", |e| e.work_id.as_str());
        restrictions.of(&[a.id.as_str(), a.edition_id.as_str(), work]).is_none()
    });
    open.then(|| Allowed::Digest(digest, bytes.unwrap_or(0)))
}

fn content_type(path: &str) -> &'static str {
    if path.ends_with(".json") {
        "application/json"
    } else if path.ends_with(".ndjson") {
        "application/x-ndjson"
    } else {
        "application/octet-stream"
    }
}

/// `GET /bundle/v1/{c}/files/{path}`: one shared file, with single-range support.
pub async fn file(State(state): State<Shared>, AxPath((slug, path)): AxPath<(String, String)>, headers: HeaderMap) -> Response {
    if let Some(r) = disabled(&state) {
        return r;
    }
    let l = match library(&state, &slug) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let not_shared = || problem(StatusCode::NOT_FOUND, "SOURCE_WITHHELD", "this file is not part of what this node shares for the collection");
    let Ok(rel) = RelPath::parse(&path) else { return not_shared() };
    let allowed = {
        let t = l.current();
        classify(&t, rel.as_str())
    };
    let Some(allowed) = allowed else { return not_shared() };
    let file = rel.under(&l.bundle);
    serve(&state, &file, rel.as_str(), &allowed, &headers).unwrap_or_else(not_shared)
}

fn serve(state: &AppState, file: &Path, path: &str, allowed: &Allowed, headers: &HeaderMap) -> Option<Response> {
    let size = match allowed {
        Allowed::Digest(digest, size) => {
            let key = (file.to_path_buf(), *size);
            if state.verified.lock().expect("lock").get(&key) != Some(digest) {
                match check_file(file, digest, *size) {
                    FileCheck::Valid => {
                        state.verified.lock().expect("lock").insert(key, digest.clone());
                    }
                    FileCheck::Missing => return None,
                    _ => {
                        return Some(problem(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "OBJECT_DIGEST_MISMATCH",
                            "the bytes on this node failed fixity and will not be shared",
                        ));
                    }
                }
            }
            *size
        }
        Allowed::Plain => std::fs::metadata(file).ok().filter(std::fs::Metadata::is_file)?.len(),
    };
    let mut handle = std::fs::File::open(file).ok()?;
    let mut builder = axum::http::Response::builder()
        .header(header::CONTENT_TYPE, content_type(path))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-cache");
    if let Allowed::Digest(digest, _) = allowed {
        builder = builder.header(header::ETAG, format!("\"{}\"", digest.hex())).header("x-4eve-sha256", digest.hex());
    }
    let response = match headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        Some(r) => match parse_range(r, size) {
            Some((start, end)) => {
                let mut buf = vec![0u8; (end - start + 1) as usize];
                handle.seek(SeekFrom::Start(start)).and_then(|_| handle.read_exact(&mut buf)).ok()?;
                builder.status(StatusCode::PARTIAL_CONTENT).header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}")).body(Body::from(buf)).ok()?
            }
            None => (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))], "").into_response(),
        },
        None => {
            let mut buf = Vec::with_capacity(size as usize);
            handle.read_to_end(&mut buf).ok()?;
            builder.status(StatusCode::OK).body(Body::from(buf)).ok()?
        }
    };
    Some(response)
}
