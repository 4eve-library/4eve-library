//! Archival adapters: BagIt 1.0 bags (RFC 8493), OCFL 1.1 objects and PREMIS 3 records.
//!
//! The 4eve bundle stays the canonical, independently verifiable form. These adapters wrap a
//! verified bundle for repositories and tools that speak the standards, and read BagIt bags
//! so that their payload can be imported with its fixity checked first. Compliance is checked
//! with independent validators (`tools/interop/check.py`), not only by this code.

use crate::clock::Timestamp;
use crate::error::{Code, Error, Result};
use crate::fsutil::{is_occupied, rename_retrying, write_atomic, write_new};
use sha2::{Digest, Sha256, Sha512};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// SHA-256 and SHA-512 (lowercase hex) and the length of a file, in one pass.
pub fn hash_both(path: &Path) -> std::io::Result<(String, String, u64)> {
    let mut file = fs::File::open(path)?;
    let (mut a, mut b) = (Sha256::new(), Sha512::new());
    let mut buf = vec![0u8; 1 << 20];
    let mut len = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        a.update(&buf[..n]);
        b.update(&buf[..n]);
        len += n as u64;
    }
    Ok((hex::encode(a.finalize()), hex::encode(b.finalize()), len))
}

fn sha512_hex(bytes: &[u8]) -> String {
    hex::encode(Sha512::digest(bytes))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Regular files under `root` as sorted `/`-separated relative paths, leaving out the top-level
/// entries named in `exclude`. Symbolic links are refused.
pub fn walk(root: &Path, exclude: &[&str]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| Error::io(dir.display(), &e))? {
            let entry = entry.map_err(|e| Error::io(dir.display(), &e))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if prefix.is_empty() && exclude.contains(&name.as_str()) {
                continue;
            }
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let kind = entry.file_type().map_err(|e| Error::io(entry.path().display(), &e))?;
            if kind.is_symlink() {
                return Err(Error::new(Code::PathInvalid, format!("{rel} is a symbolic link; links are refused")));
            } else if kind.is_dir() {
                stack.push((entry.path(), rel));
            } else {
                out.push(rel);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn under(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
}

/// Copy a file, then read the copy back: it must have the source's SHA-512.
fn copy_checked(src: &Path, dest: &Path, sha512: &str) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
    }
    {
        let mut from = fs::File::open(src).map_err(|e| Error::io(src.display(), &e))?;
        let mut to = fs::OpenOptions::new().write(true).create_new(true).open(dest).map_err(|e| Error::io(dest.display(), &e))?;
        std::io::copy(&mut from, &mut to).map_err(|e| Error::io(dest.display(), &e))?;
        to.flush().and_then(|()| to.sync_all()).map_err(|e| Error::io(dest.display(), &e))?;
    }
    let (_, check, _) = hash_both(dest).map_err(|e| Error::io(dest.display(), &e))?;
    if check != sha512 {
        return Err(Error::new(Code::ObjectDigestMismatch, format!("{} changed while it was copied", src.display())));
    }
    Ok(())
}

fn staging_for(output: &Path, purpose: &str) -> PathBuf {
    let name = output.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| purpose.to_owned());
    output.with_file_name(format!(".{name}.4eve-{purpose}-staging"))
}

pub mod bagit {
    //! BagIt 1.0 (RFC 8493): creation from a directory and validation before import.

    use super::*;

    pub const VERSION: &str = "1.0";

    /// RFC 8493 §2.1.3: only CR, LF and `%` are percent-encoded in manifest file paths.
    pub fn encode_path(path: &str) -> String {
        path.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A")
    }

    pub fn decode_path(path: &str) -> String {
        path.replace("%0D", "\r").replace("%0d", "\r").replace("%0A", "\n").replace("%0a", "\n").replace("%25", "%")
    }

    pub struct BagRequest<'a> {
        /// The directory whose files become the payload (`data/`).
        pub payload: &'a Path,
        /// Top-level entries of the payload directory to leave out.
        pub exclude: &'a [&'a str],
        /// A new directory for the bag.
        pub output: &'a Path,
        /// `bag-info.txt` fields; Payload-Oxum, Bagging-Date and Bag-Software-Agent are added.
        pub info: Vec<(String, String)>,
        /// Extra tag files (path relative to the bag, bytes), for example `metadata/premis.xml`.
        pub tag_files: Vec<(String, Vec<u8>)>,
        pub date: Timestamp,
        pub software: String,
    }

    #[derive(Debug, Clone, serde::Serialize)]
    pub struct BagReport {
        pub output: String,
        pub payload_files: u64,
        pub payload_bytes: u64,
        pub payload_oxum: String,
        pub manifests: Vec<String>,
        pub tag_files: Vec<String>,
    }

    fn manifest_text(entries: &[(String, String)]) -> Vec<u8> {
        let mut text = String::new();
        for (digest, path) in entries {
            text.push_str(digest);
            text.push_str("  ");
            text.push_str(&encode_path(path));
            text.push('\n');
        }
        text.into_bytes()
    }

    fn info_line(label: &str, value: &str) -> String {
        let one_line: String = value.chars().map(|c| if c == '\r' || c == '\n' { ' ' } else { c }).collect();
        format!("{label}: {}\n", one_line.trim())
    }

    /// Write a complete bag: payload copied and re-read, SHA-256 and SHA-512 payload and tag
    /// manifests, `bagit.txt` and `bag-info.txt`. Built in a staging directory and renamed.
    pub fn create(req: &BagRequest<'_>) -> Result<BagReport> {
        if is_occupied(req.output) {
            return Err(Error::new(Code::DestinationExists, format!("{} already exists; choose a new directory", req.output.display())));
        }
        let staging = staging_for(req.output, "bag");
        if staging.exists() {
            fs::remove_dir_all(&staging).map_err(|e| Error::io(staging.display(), &e))?;
        }
        fs::create_dir_all(staging.join("data")).map_err(|e| Error::io(staging.display(), &e))?;
        let files = walk(req.payload, req.exclude)?;
        let (mut m256, mut m512) = (Vec::new(), Vec::new());
        let mut bytes = 0u64;
        for rel in &files {
            let src = under(req.payload, rel);
            let (s256, s512, len) = hash_both(&src).map_err(|e| Error::io(src.display(), &e))?;
            copy_checked(&src, &under(&staging.join("data"), rel), &s512)?;
            let path = format!("data/{rel}");
            m256.push((s256, path.clone()));
            m512.push((s512, path));
            bytes += len;
        }
        let oxum = format!("{bytes}.{}", files.len());
        let mut tags: Vec<(String, Vec<u8>)> = vec![
            ("bagit.txt".into(), format!("BagIt-Version: {VERSION}\nTag-File-Character-Encoding: UTF-8\n").into_bytes()),
            ("manifest-sha256.txt".into(), manifest_text(&m256)),
            ("manifest-sha512.txt".into(), manifest_text(&m512)),
        ];
        let mut info = String::new();
        for (label, value) in &req.info {
            info.push_str(&info_line(label, value));
        }
        info.push_str(&info_line("Bagging-Date", &req.date.format()[..10]));
        info.push_str(&info_line("Bag-Software-Agent", &req.software));
        info.push_str(&info_line("Payload-Oxum", &oxum));
        tags.push(("bag-info.txt".into(), info.into_bytes()));
        for (path, content) in &req.tag_files {
            let rel = crate::paths::RelPath::parse(path)?;
            if rel.as_str().starts_with("data/") || rel.as_str().starts_with("manifest-") || rel.as_str().starts_with("tagmanifest-") {
                return Err(Error::new(Code::Usage, format!("{path} cannot be a tag file")));
            }
            tags.push((rel.as_str().to_owned(), content.clone()));
        }
        for (path, content) in &tags {
            write_new(&under(&staging, path), content)?;
        }
        let tag256: Vec<(String, String)> = tags.iter().map(|(p, c)| (sha256_hex(c), p.clone())).collect();
        let tag512: Vec<(String, String)> = tags.iter().map(|(p, c)| (sha512_hex(c), p.clone())).collect();
        write_new(&staging.join("tagmanifest-sha256.txt"), &manifest_text(&tag256))?;
        write_new(&staging.join("tagmanifest-sha512.txt"), &manifest_text(&tag512))?;
        rename_retrying(&staging, req.output).map_err(|e| Error::io(req.output.display(), &e))?;
        Ok(BagReport {
            output: req.output.display().to_string(),
            payload_files: files.len() as u64,
            payload_bytes: bytes,
            payload_oxum: oxum,
            manifests: vec!["sha256".into(), "sha512".into()],
            tag_files: tags.iter().map(|(p, _)| p.clone()).collect(),
        })
    }

    /// What a valid bag holds: its fields and, per payload file (relative to `data/`), the
    /// SHA-256 and size that were checked.
    #[derive(Debug, Clone, serde::Serialize)]
    pub struct BagCheck {
        pub version: String,
        pub info: Vec<(String, String)>,
        pub algorithms: Vec<String>,
        pub payload: BTreeMap<String, (String, u64)>,
        pub notes: Vec<String>,
    }

    impl BagCheck {
        pub fn field(&self, label: &str) -> Option<&str> {
            self.info.iter().find(|(l, _)| l.eq_ignore_ascii_case(label)).map(|(_, v)| v.as_str())
        }
    }

    fn invalid(message: impl Into<String>) -> Error {
        Error::new(Code::BagInvalid, message)
    }

    fn read_text(path: &Path) -> Result<String> {
        let bytes = fs::read(path).map_err(|e| Error::io(path.display(), &e))?;
        let text = String::from_utf8(bytes).map_err(|_| invalid(format!("{} is not UTF-8", path.display())))?;
        Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
    }

    fn parse_fields(text: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            if line.starts_with([' ', '\t']) {
                if let Some(last) = out.last_mut() {
                    last.1.push(' ');
                    last.1.push_str(line.trim());
                }
            } else if let Some((label, value)) = line.split_once(':') {
                out.push((label.trim().to_owned(), value.trim().to_owned()));
            }
        }
        out
    }

    /// Entries of a manifest as (decoded relative path, lowercase digest).
    fn parse_manifest(bag: &Path, name: &str) -> Result<BTreeMap<String, String>> {
        let mut out = BTreeMap::new();
        for (n, line) in read_text(&bag.join(name))?.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let (digest, path) = line.split_once([' ', '\t']).ok_or_else(|| invalid(format!("{name} line {}: no file path", n + 1)))?;
            let path = decode_path(path.trim_start_matches([' ', '\t']));
            let path = path.strip_prefix("./").unwrap_or(&path).to_owned();
            if path.starts_with('/') || path.split('/').any(|c| c == ".." || c.is_empty()) {
                return Err(invalid(format!("{name} line {}: unsafe path {path:?}", n + 1)));
            }
            if out.insert(path.clone(), digest.trim().to_ascii_lowercase()).is_some() {
                return Err(invalid(format!("{name} lists {path} twice")));
            }
        }
        Ok(out)
    }

    /// Validate a complete bag (RFC 8493 §3): declaration, every payload file in every SHA-256 or
    /// SHA-512 manifest and no other, digests, Payload-Oxum and tag manifests. `fetch.txt` (remote
    /// payload) is refused: complete the bag first.
    pub fn validate(bag: &Path) -> Result<BagCheck> {
        let declaration = parse_fields(&read_text(&bag.join("bagit.txt")).map_err(|_| invalid(format!("{} has no readable bagit.txt", bag.display())))?);
        let field = |name: &str| declaration.iter().find(|(l, _)| l == name).map(|(_, v)| v.clone());
        let version = field("BagIt-Version").ok_or_else(|| invalid("bagit.txt declares no BagIt-Version"))?;
        if version != "1.0" && version != "0.97" {
            return Err(invalid(format!("BagIt-Version {version} is not supported (1.0 and 0.97 are)")));
        }
        if !field("Tag-File-Character-Encoding").is_some_and(|e| e.eq_ignore_ascii_case("UTF-8")) {
            return Err(invalid("only UTF-8 tag files are supported"));
        }
        if bag.join("fetch.txt").exists() {
            return Err(invalid("the bag lists remote payload in fetch.txt; fetch it and validate the complete bag first"));
        }
        let mut notes = Vec::new();
        let mut manifests: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        let mut tag_manifests: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for entry in fs::read_dir(bag).map_err(|e| Error::io(bag.display(), &e))? {
            let name = entry.map_err(|e| Error::io(bag.display(), &e))?.file_name().to_string_lossy().into_owned();
            let (target, alg) = if let Some(a) = name.strip_prefix("tagmanifest-").and_then(|r| r.strip_suffix(".txt")) {
                (&mut tag_manifests, a.to_owned())
            } else if let Some(a) = name.strip_prefix("manifest-").and_then(|r| r.strip_suffix(".txt")) {
                (&mut manifests, a.to_owned())
            } else {
                continue;
            };
            if alg == "sha256" || alg == "sha512" {
                target.insert(alg, parse_manifest(bag, &name)?);
            } else {
                notes.push(format!("{name}: algorithm {alg} not checked (SHA-256 and SHA-512 are)"));
            }
        }
        if manifests.is_empty() {
            return Err(invalid("the bag has no SHA-256 or SHA-512 payload manifest"));
        }
        let files: Vec<String> = walk(&bag.join("data"), &[])?.into_iter().map(|f| format!("data/{f}")).collect();
        for (alg, entries) in &manifests {
            for f in &files {
                if !entries.contains_key(f) {
                    return Err(invalid(format!("{f} is not listed in manifest-{alg}.txt")));
                }
            }
            if let Some(extra) = entries.keys().find(|p| !p.starts_with("data/") || files.binary_search(p).is_err()) {
                return Err(invalid(format!("manifest-{alg}.txt lists {extra}, which is not in the payload")));
            }
        }
        let mut payload = BTreeMap::new();
        let mut octets = 0u64;
        for f in &files {
            let path = under(bag, f);
            let (s256, s512, len) = hash_both(&path).map_err(|e| Error::io(path.display(), &e))?;
            for (alg, entries) in &manifests {
                let actual = if alg == "sha256" { &s256 } else { &s512 };
                if entries.get(f) != Some(actual) {
                    return Err(Error::new(Code::ObjectDigestMismatch, format!("{f} does not match manifest-{alg}.txt")));
                }
            }
            octets += len;
            payload.insert(f["data/".len()..].to_owned(), (s256, len));
        }
        let info = if bag.join("bag-info.txt").exists() { parse_fields(&read_text(&bag.join("bag-info.txt"))?) } else { Vec::new() };
        if let Some((_, oxum)) = info.iter().find(|(l, _)| l.eq_ignore_ascii_case("Payload-Oxum")) {
            if oxum != &format!("{octets}.{}", files.len()) {
                return Err(invalid(format!("Payload-Oxum {oxum} does not match the payload ({octets} octets, {} files)", files.len())));
            }
        }
        for (alg, entries) in &tag_manifests {
            for (path, digest) in entries {
                let full = under(bag, path);
                let bytes = fs::read(&full).map_err(|_| invalid(format!("tagmanifest-{alg}.txt lists {path}, which is missing")))?;
                let actual = if alg == "sha256" { sha256_hex(&bytes) } else { sha512_hex(&bytes) };
                if &actual != digest {
                    return Err(Error::new(Code::ObjectDigestMismatch, format!("tag file {path} does not match tagmanifest-{alg}.txt")));
                }
            }
        }
        Ok(BagCheck { version, info, algorithms: manifests.keys().cloned().collect(), payload, notes })
    }
}

pub mod ocfl {
    //! OCFL 1.1 storage roots with the hash-and-id n-tuple layout (community extension 0003):
    //! one object per collection, one version per deposited release.

    use super::*;
    use serde_json::{Value, json};

    pub const LAYOUT: &str = "0003-hash-and-id-n-tuple-storage-layout";
    const ROOT_DECLARATION: &str = "0=ocfl_1.1";
    const OBJECT_DECLARATION: &str = "0=ocfl_object_1.1";
    const INVENTORY_TYPE: &str = "https://ocfl.io/1.1/spec/#inventory";

    /// Where an object lives under the storage root (extension 0003, default configuration):
    /// SHA-256 of its id in three 3-character tuples, then the id itself with every character
    /// other than ASCII letters, digits, `-` and `_` percent-encoded as lowercase UTF-8 hex
    /// (longer than 100 characters: the first 100, a hyphen and the full hash).
    pub fn object_path(object_id: &str) -> String {
        let h = sha256_hex(object_id.as_bytes());
        let mut dir = String::new();
        for c in object_id.chars() {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                dir.push(c);
            } else {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).bytes() {
                    dir.push_str(&format!("%{b:02x}"));
                }
            }
        }
        if dir.len() > 100 {
            dir = format!("{}-{h}", &dir[..100]);
        }
        format!("{}/{}/{}/{dir}", &h[0..3], &h[3..6], &h[6..9])
    }

    pub struct DepositRequest<'a> {
        pub storage_root: &'a Path,
        /// The directory whose files become the version's logical state.
        pub source: &'a Path,
        pub exclude: &'a [&'a str],
        pub object_id: &'a str,
        pub message: String,
        pub user: String,
        pub created: Timestamp,
    }

    #[derive(Debug, Clone, serde::Serialize)]
    pub struct DepositReport {
        pub storage_root: String,
        pub object_id: String,
        pub object_path: String,
        pub outcome: String,
        pub head: String,
        pub files: u64,
        pub new_content_files: u64,
        pub new_content_bytes: u64,
    }

    fn invalid(message: impl Into<String>) -> Error {
        Error::new(Code::OcflInvalid, message)
    }

    fn json_bytes(value: &Value) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(value).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    fn ensure_root(root: &Path) -> Result<()> {
        if is_occupied(root) {
            let declared =
                fs::read_to_string(root.join(ROOT_DECLARATION)).map_err(|_| invalid(format!("{} is not an OCFL 1.1 storage root", root.display())))?;
            if declared != "ocfl_1.1\n" {
                return Err(invalid(format!("{} declares {declared:?}, not ocfl_1.1", root.display())));
            }
            let layout: Value =
                serde_json::from_slice(&fs::read(root.join("ocfl_layout.json")).map_err(|_| invalid("the storage root has no ocfl_layout.json"))?)
                    .map_err(|_| invalid("ocfl_layout.json is not JSON"))?;
            if layout["extension"] != LAYOUT {
                return Err(invalid(format!("the storage root uses layout {}; this tool writes {LAYOUT}", layout["extension"])));
            }
            return Ok(());
        }
        fs::create_dir_all(root).map_err(|e| Error::io(root.display(), &e))?;
        write_new(&root.join(ROOT_DECLARATION), b"ocfl_1.1\n")?;
        write_new(
            &root.join("ocfl_layout.json"),
            &json_bytes(
                &json!({"extension": LAYOUT, "description": "Hashed truncated n-tuple trees with object id encapsulating directory: SHA-256 of the object id in three 3-character tuples, then the encoded id"}),
            )?,
        )?;
        write_new(
            &root.join("extensions").join(LAYOUT).join("config.json"),
            &json_bytes(&json!({"extensionName": LAYOUT, "digestAlgorithm": "sha256", "tupleSize": 3, "numberOfTuples": 3}))?,
        )?;
        Ok(())
    }

    /// Read and check an object's root inventory against its SHA-512 sidecar.
    pub fn read_inventory(object_root: &Path) -> Result<Value> {
        let bytes = fs::read(object_root.join("inventory.json")).map_err(|e| Error::io(object_root.join("inventory.json").display(), &e))?;
        let sidecar = fs::read_to_string(object_root.join("inventory.json.sha512")).map_err(|_| invalid("inventory.json.sha512 is missing"))?;
        let recorded = sidecar.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
        if recorded != sha512_hex(&bytes) {
            return Err(Error::new(Code::ObjectDigestMismatch, "inventory.json does not match inventory.json.sha512"));
        }
        let inventory: Value = serde_json::from_slice(&bytes).map_err(|_| invalid("inventory.json is not JSON"))?;
        if inventory["type"] != INVENTORY_TYPE || inventory["digestAlgorithm"] != "sha512" {
            return Err(invalid("the object's inventory is not an OCFL 1.1 inventory with SHA-512 digests"));
        }
        Ok(inventory)
    }

    fn write_inventory(dir: &Path, inventory: &Value, atomic: bool) -> Result<()> {
        let bytes = json_bytes(inventory)?;
        let sidecar = format!("{} inventory.json\n", sha512_hex(&bytes));
        if atomic {
            write_atomic(&dir.join("inventory.json"), &bytes)?;
            write_atomic(&dir.join("inventory.json.sha512"), sidecar.as_bytes())
        } else {
            write_new(&dir.join("inventory.json"), &bytes)?;
            write_new(&dir.join("inventory.json.sha512"), sidecar.as_bytes())
        }
    }

    /// Add the source directory as a new version of the object (creating the storage root and
    /// the object when needed). Content already in the object is not stored again; a state equal
    /// to the head version adds nothing.
    pub fn deposit(req: &DepositRequest<'_>) -> Result<DepositReport> {
        ensure_root(req.storage_root)?;
        let rel = object_path(req.object_id);
        let object_root = under(req.storage_root, &rel);
        let files = walk(req.source, req.exclude)?;
        let mut state: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut hashes: BTreeMap<String, (String, String, u64)> = BTreeMap::new();
        for f in &files {
            let path = under(req.source, f);
            let (s256, s512, len) = hash_both(&path).map_err(|e| Error::io(path.display(), &e))?;
            state.entry(s512.clone()).or_default().push(f.clone());
            hashes.insert(f.clone(), (s256, s512, len));
        }
        let existing = object_root.exists();
        let mut inventory = if existing {
            let inv = read_inventory(&object_root)?;
            if inv["id"] != req.object_id {
                return Err(invalid(format!("{rel} holds object {}, not {}", inv["id"], req.object_id)));
            }
            inv
        } else {
            json!({"id": req.object_id, "type": INVENTORY_TYPE, "digestAlgorithm": "sha512", "head": "v0", "contentDirectory": "content", "manifest": {}, "versions": {}, "fixity": {"sha256": {}}})
        };
        let head_number: u64 =
            inventory["head"].as_str().and_then(|h| h.strip_prefix('v')).and_then(|n| n.parse().ok()).ok_or_else(|| invalid("unreadable head version"))?;
        let head = format!("v{head_number}");
        let state_value = json!(state);
        let report = |outcome: &str, head: String, new_files: u64, new_bytes: u64| DepositReport {
            storage_root: req.storage_root.display().to_string(),
            object_id: req.object_id.to_owned(),
            object_path: rel.clone(),
            outcome: outcome.to_owned(),
            head,
            files: files.len() as u64,
            new_content_files: new_files,
            new_content_bytes: new_bytes,
        };
        if existing && inventory["versions"][&head]["state"] == state_value {
            return Ok(report("unchanged", head, 0, 0));
        }
        let version = format!("v{}", head_number + 1);
        let staging = staging_for(req.storage_root, "ocfl");
        if staging.exists() {
            fs::remove_dir_all(&staging).map_err(|e| Error::io(staging.display(), &e))?;
        }
        let stage_object = staging.join("object");
        let stage_version = if existing { staging.join(&version) } else { stage_object.join(&version) };
        let (mut new_files, mut new_bytes) = (0u64, 0u64);
        for (digest, paths) in &state {
            if inventory["manifest"].get(digest).is_some() {
                continue;
            }
            let logical = &paths[0];
            let (s256, _, len) = &hashes[logical];
            copy_checked(&under(req.source, logical), &under(&stage_version.join("content"), logical), digest)?;
            let content_path = format!("{version}/content/{logical}");
            inventory["manifest"][digest] = json!([content_path]);
            let fixity = &mut inventory["fixity"]["sha256"][s256.as_str()];
            match fixity.as_array_mut() {
                Some(list) => list.push(json!(content_path)),
                None => *fixity = json!([content_path]),
            }
            new_files += 1;
            new_bytes += len;
        }
        inventory["versions"][&version] = json!({"created": req.created.format(), "message": req.message, "user": {"name": req.user}, "state": state_value});
        inventory["head"] = json!(version);
        fs::create_dir_all(&stage_version).map_err(|e| Error::io(stage_version.display(), &e))?;
        write_inventory(&stage_version, &inventory, false)?;
        if existing {
            rename_retrying(&stage_version, &object_root.join(&version)).map_err(|e| Error::io(object_root.display(), &e))?;
            write_inventory(&object_root, &inventory, true)?;
        } else {
            write_new(&stage_object.join(OBJECT_DECLARATION), b"ocfl_object_1.1\n")?;
            write_inventory(&stage_object, &inventory, false)?;
            if let Some(parent) = object_root.parent() {
                fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
            }
            rename_retrying(&stage_object, &object_root).map_err(|e| Error::io(object_root.display(), &e))?;
        }
        let _ = fs::remove_dir_all(&staging);
        Ok(report(if existing { "updated" } else { "created" }, version, new_files, new_bytes))
    }

    /// Materialize a version's logical state (the head when `version` is None) into a new
    /// directory, checking every file against the inventory's SHA-512.
    pub fn checkout(storage_root: &Path, object_id: &str, version: Option<&str>, output: &Path) -> Result<u64> {
        if is_occupied(output) {
            return Err(Error::new(Code::DestinationExists, format!("{} already exists; choose a new directory", output.display())));
        }
        let object_root = under(storage_root, &object_path(object_id));
        let inventory = read_inventory(&object_root)?;
        let head = inventory["head"].as_str().unwrap_or_default().to_owned();
        let version = version.unwrap_or(&head);
        let state = inventory["versions"][version]["state"].as_object().ok_or_else(|| invalid(format!("no version {version}")))?;
        let mut count = 0;
        for (digest, paths) in state {
            let content = inventory["manifest"][digest][0].as_str().ok_or_else(|| invalid(format!("{digest} has no content path")))?;
            for logical in paths.as_array().into_iter().flatten().filter_map(Value::as_str) {
                crate::paths::RelPath::parse(logical)?;
                copy_checked(&under(&object_root, content), &under(output, logical), digest)?;
                count += 1;
            }
        }
        Ok(count)
    }
}

pub mod premis {
    //! PREMIS 3.0 XML describing a verified release: the collection, the release manifest and
    //! every object with its fixity, and the events that can be established from the bundle.

    use crate::bundle::Catalog;
    use crate::clock::Timestamp;
    use crate::digest::Sha256Digest;
    use crate::model::ReleaseDoc;
    use std::fmt::Write as _;

    pub const NAMESPACE: &str = "http://www.loc.gov/premis/v3";
    const EVENT_TYPES: &str = "http://id.loc.gov/vocabulary/preservation/eventType";

    pub struct Event {
        pub id: String,
        pub kind: String,
        pub at: Timestamp,
        pub detail: String,
        pub outcome: String,
        pub agents: Vec<(String, String)>,
        pub objects: Vec<(String, String)>,
    }

    pub struct PremisInput<'a> {
        pub release: &'a ReleaseDoc,
        pub manifest_sha256: &'a Sha256Digest,
        pub manifest_bytes: u64,
        pub catalog: &'a Catalog,
        pub verified_at: Timestamp,
        pub software: String,
        /// Further events, for example the packing of a bag.
        pub events: Vec<Event>,
    }

    pub fn escape(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => out.push(' '),
                c => out.push(c),
            }
        }
        out
    }

    fn event_xml(out: &mut String, e: &Event) {
        let _ = writeln!(out, "  <premis:event>");
        let _ = writeln!(
            out,
            "    <premis:eventIdentifier><premis:eventIdentifierType>4eve</premis:eventIdentifierType><premis:eventIdentifierValue>{}</premis:eventIdentifierValue></premis:eventIdentifier>",
            escape(&e.id)
        );
        let _ = writeln!(out, "    <premis:eventType authority=\"eventType\" authorityURI=\"{EVENT_TYPES}\">{}</premis:eventType>", escape(&e.kind));
        let _ = writeln!(out, "    <premis:eventDateTime>{}</premis:eventDateTime>", e.at.format());
        let _ =
            writeln!(out, "    <premis:eventDetailInformation><premis:eventDetail>{}</premis:eventDetail></premis:eventDetailInformation>", escape(&e.detail));
        let _ = writeln!(
            out,
            "    <premis:eventOutcomeInformation><premis:eventOutcome>{}</premis:eventOutcome></premis:eventOutcomeInformation>",
            escape(&e.outcome)
        );
        for (agent, role) in &e.agents {
            let _ = writeln!(
                out,
                "    <premis:linkingAgentIdentifier><premis:linkingAgentIdentifierType>4eve</premis:linkingAgentIdentifierType><premis:linkingAgentIdentifierValue>{}</premis:linkingAgentIdentifierValue><premis:linkingAgentRole>{}</premis:linkingAgentRole></premis:linkingAgentIdentifier>",
                escape(agent),
                escape(role)
            );
        }
        for (kind, value) in &e.objects {
            let _ = writeln!(
                out,
                "    <premis:linkingObjectIdentifier><premis:linkingObjectIdentifierType>{}</premis:linkingObjectIdentifierType><premis:linkingObjectIdentifierValue>{}</premis:linkingObjectIdentifierValue></premis:linkingObjectIdentifier>",
                escape(kind),
                escape(value)
            );
        }
        let _ = writeln!(out, "  </premis:event>");
    }

    struct FileObject<'a> {
        id_type: &'a str,
        id: &'a str,
        sha256: &'a str,
        size: u64,
        format: &'a str,
        version: Option<&'a str>,
        name: Option<&'a str>,
    }

    fn file_xml(out: &mut String, f: &FileObject<'_>) {
        let FileObject { id_type, id, sha256, size, format, version, name } = *f;
        let _ = writeln!(out, "  <premis:object xsi:type=\"premis:file\">");
        let _ = writeln!(
            out,
            "    <premis:objectIdentifier><premis:objectIdentifierType>{}</premis:objectIdentifierType><premis:objectIdentifierValue>{}</premis:objectIdentifierValue></premis:objectIdentifier>",
            escape(id_type),
            escape(id)
        );
        let _ = writeln!(out, "    <premis:objectCharacteristics>");
        let _ = writeln!(out, "      <premis:compositionLevel>0</premis:compositionLevel>");
        let _ = writeln!(
            out,
            "      <premis:fixity><premis:messageDigestAlgorithm>SHA-256</premis:messageDigestAlgorithm><premis:messageDigest>{sha256}</premis:messageDigest></premis:fixity>"
        );
        let _ = writeln!(out, "      <premis:size>{size}</premis:size>");
        let _ = write!(out, "      <premis:format><premis:formatDesignation><premis:formatName>{}</premis:formatName>", escape(format));
        if let Some(v) = version {
            let _ = write!(out, "<premis:formatVersion>{}</premis:formatVersion>", escape(v));
        }
        let _ = writeln!(out, "</premis:formatDesignation></premis:format>");
        let _ = writeln!(out, "    </premis:objectCharacteristics>");
        if let Some(n) = name {
            let _ = writeln!(out, "    <premis:originalName>{}</premis:originalName>", escape(n));
        }
        let _ = writeln!(out, "  </premis:object>");
    }

    /// A PREMIS 3.0 document for a verified release.
    pub fn document(input: &PremisInput<'_>) -> String {
        let r = input.release;
        let release_id = format!("{}/releases/{}", r.collection.id, r.sequence);
        let mut out = String::new();
        let _ = writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
        let _ = writeln!(
            out,
            "<premis:premis xmlns:premis=\"{NAMESPACE}\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"{NAMESPACE} https://www.loc.gov/standards/premis/premis.xsd\" version=\"3.0\">"
        );
        let _ = writeln!(out, "  <premis:object xsi:type=\"premis:intellectualEntity\">");
        let _ = writeln!(
            out,
            "    <premis:objectIdentifier><premis:objectIdentifierType>4eve-collection</premis:objectIdentifierType><premis:objectIdentifierValue>{}</premis:objectIdentifierValue></premis:objectIdentifier>",
            escape(&r.collection.id)
        );
        let _ = writeln!(out, "    <premis:originalName>{}</premis:originalName>", escape(&r.collection.title));
        let _ = writeln!(out, "  </premis:object>");
        let manifest_name = format!("releases/{}/release.json", r.sequence);
        file_xml(
            &mut out,
            &FileObject {
                id_type: "4eve-release-manifest",
                id: &release_id,
                sha256: input.manifest_sha256.hex(),
                size: input.manifest_bytes,
                format: "application/json",
                version: Some("4eve.release/1"),
                name: Some(&manifest_name),
            },
        );
        let objects = input.catalog.required_objects().unwrap_or_default();
        for (digest, object) in &objects {
            let first = object.artifacts.first().and_then(|a| input.catalog.artifacts.get(a));
            file_xml(
                &mut out,
                &FileObject {
                    id_type: "sha256",
                    id: digest.hex(),
                    sha256: digest.hex(),
                    size: object.bytes,
                    format: first.map_or("application/octet-stream", |a| a.media_type.as_str()),
                    version: first.and_then(|a| a.format_version.as_deref()),
                    name: first.and_then(|a| a.label.as_deref()),
                },
            );
        }
        let software = format!("software:{}", input.software);
        let mut events = vec![Event {
            id: format!("{release_id}/publication"),
            kind: "information package creation".into(),
            at: r.created,
            detail: format!(
                "Release {} of \"{}\" ({} objects, {} bytes), signed by the collection's custodians; manifest sha256 {}",
                r.sequence,
                r.collection.title,
                r.objects.count,
                r.objects.bytes,
                input.manifest_sha256.hex()
            ),
            outcome: "success".into(),
            agents: r.collection.curators.iter().map(|c| (format!("key:{}", c.key_id), "authorizer".to_owned())).collect(),
            objects: vec![("4eve-release-manifest".into(), release_id.clone())],
        }];
        for w in &r.withdrawn {
            events.push(Event {
                id: format!("{release_id}/withdrawal/{}", w.target),
                kind: "deaccession".into(),
                at: r.created,
                detail: format!("{} withdrawn from public distribution since release {} ({})", w.target, w.since_sequence, w.reason_code),
                outcome: "success".into(),
                agents: Vec::new(),
                objects: vec![("4eve-record".into(), w.target.clone())],
            });
        }
        events.push(Event {
            id: format!("{release_id}/signature-validation/{}", input.verified_at.format()),
            kind: "digital signature validation".into(),
            at: input.verified_at,
            detail: "Release manifest authenticated against a separately supplied trust reference".into(),
            outcome: "success".into(),
            agents: vec![(software.clone(), "validator".into())],
            objects: vec![("4eve-release-manifest".into(), release_id.clone())],
        });
        events.push(Event {
            id: format!("{release_id}/fixity-check/{}", input.verified_at.format()),
            kind: "fixity check".into(),
            at: input.verified_at,
            detail: format!("SHA-256 of {} objects read in full and compared with the authenticated catalog", objects.len()),
            outcome: "success".into(),
            agents: vec![(software.clone(), "validator".into())],
            objects: objects.keys().map(|d| ("sha256".to_owned(), d.hex().to_owned())).collect(),
        });
        events.extend(input.events.iter().map(|e| Event {
            id: e.id.clone(),
            kind: e.kind.clone(),
            at: e.at,
            detail: e.detail.clone(),
            outcome: e.outcome.clone(),
            agents: e.agents.clone(),
            objects: e.objects.clone(),
        }));
        for e in &events {
            event_xml(&mut out, e);
        }
        let _ = writeln!(out, "  <premis:agent>");
        let _ = writeln!(
            out,
            "    <premis:agentIdentifier><premis:agentIdentifierType>4eve</premis:agentIdentifierType><premis:agentIdentifierValue>{}</premis:agentIdentifierValue></premis:agentIdentifier>",
            escape(&software)
        );
        let _ = writeln!(out, "    <premis:agentName>{}</premis:agentName>", escape(&input.software));
        let _ = writeln!(out, "    <premis:agentType>software</premis:agentType>");
        let _ = writeln!(out, "  </premis:agent>");
        for c in &r.collection.curators {
            let _ = writeln!(out, "  <premis:agent>");
            let _ = writeln!(
                out,
                "    <premis:agentIdentifier><premis:agentIdentifierType>4eve</premis:agentIdentifierType><premis:agentIdentifierValue>key:{}</premis:agentIdentifierValue></premis:agentIdentifier>",
                escape(&c.key_id)
            );
            let _ = writeln!(out, "    <premis:agentName>{}</premis:agentName>", escape(&c.name));
            let _ = writeln!(out, "    <premis:agentType>person</premis:agentType>");
            let _ = writeln!(out, "    <premis:agentNote>{} of the collection, identified by an Ed25519 key</premis:agentNote>", escape(&c.role));
            let _ = writeln!(out, "  </premis:agent>");
        }
        let _ = writeln!(out, "</premis:premis>");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_paths_encode_only_cr_lf_and_percent() {
        let odd = "data/a%b\nc\rd é.txt";
        let encoded = bagit::encode_path(odd);
        assert_eq!(encoded, "data/a%25b%0Ac%0Dd é.txt");
        assert_eq!(bagit::decode_path(&encoded), odd);
    }

    #[test]
    fn a_bag_round_trips_and_any_change_is_refused() {
        let tmp = tempfile::tempdir().expect("tmp");
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("sub")).expect("mkdir");
        fs::write(src.join("a.txt"), b"alpha").expect("w");
        fs::write(src.join("sub").join("b.txt"), b"beta").expect("w");
        fs::create_dir_all(src.join("local")).expect("mkdir");
        fs::write(src.join("local").join("index"), b"not payload").expect("w");
        let bag = tmp.path().join("bag");
        let report = bagit::create(&bagit::BagRequest {
            payload: &src,
            exclude: &["local"],
            output: &bag,
            info: vec![("External-Identifier".into(), "col_x".into())],
            tag_files: vec![("metadata/note.txt".into(), b"tag".to_vec())],
            date: Timestamp::parse("2026-12-24T10:00:00Z").expect("ts"),
            software: "4eve test".into(),
        })
        .expect("bag");
        assert_eq!(report.payload_oxum, "9.2");
        let check = bagit::validate(&bag).expect("valid");
        assert_eq!(check.payload.len(), 2);
        assert_eq!(check.field("External-Identifier"), Some("col_x"));
        assert_eq!(check.algorithms, vec!["sha256", "sha512"]);
        fs::write(bag.join("data").join("a.txt"), b"alphA").expect("w");
        assert_eq!(bagit::validate(&bag).expect_err("altered").code, Code::ObjectDigestMismatch);
        fs::write(bag.join("data").join("a.txt"), b"alpha").expect("w");
        fs::write(bag.join("data").join("extra.txt"), b"x").expect("w");
        assert_eq!(bagit::validate(&bag).expect_err("extra").code, Code::BagInvalid);
    }

    #[test]
    fn ocfl_object_paths_follow_extension_0003() {
        // The extension's own example: id "object-01", sha256 3c0ff4240c1e116dba14c7627f2319b58aa3d77606d0d90dfc6161608ac987d4.
        assert_eq!(ocfl::object_path("object-01"), "3c0/ff4/240/object-01");
        assert!(ocfl::object_path("urn:4eve:collection:col_x").ends_with("/urn%3a4eve%3acollection%3acol_x"));
        let long = "x".repeat(150);
        let path = ocfl::object_path(&long);
        assert!(path.ends_with(&format!("{}-{}", "x".repeat(100), sha256_hex(long.as_bytes()))));
    }

    #[test]
    fn ocfl_versions_store_new_content_once_and_check_out_exactly() {
        let tmp = tempfile::tempdir().expect("tmp");
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).expect("mkdir");
        fs::write(src.join("a.txt"), b"alpha").expect("w");
        fs::write(src.join("b.txt"), b"alpha").expect("w");
        let root = tmp.path().join("ocfl");
        let at = Timestamp::parse("2026-12-24T10:00:00Z").expect("ts");
        let req = |message: &str| ocfl::DepositRequest {
            storage_root: &root,
            source: &src,
            exclude: &[],
            object_id: "urn:4eve:test",
            message: message.into(),
            user: "4eve test".into(),
            created: at,
        };
        let first = ocfl::deposit(&req("one")).expect("v1");
        assert_eq!((first.outcome.as_str(), first.head.as_str(), first.new_content_files), ("created", "v1", 1), "identical bytes are stored once");
        assert_eq!(ocfl::deposit(&req("same")).expect("same").outcome, "unchanged");
        fs::write(src.join("c.txt"), b"gamma").expect("w");
        fs::remove_file(src.join("b.txt")).expect("rm");
        let second = ocfl::deposit(&req("two")).expect("v2");
        assert_eq!((second.outcome.as_str(), second.head.as_str(), second.new_content_files), ("updated", "v2", 1));
        let out = tmp.path().join("v1");
        assert_eq!(ocfl::checkout(&root, "urn:4eve:test", Some("v1"), &out).expect("checkout"), 2);
        assert_eq!(fs::read(out.join("b.txt")).expect("r"), b"alpha", "an earlier version stays complete");
        let object = root.join(ocfl::object_path("urn:4eve:test"));
        fs::write(object.join("inventory.json.sha512"), "0 inventory.json\n").expect("w");
        assert_eq!(ocfl::deposit(&req("three")).expect_err("sidecar").code, Code::ObjectDigestMismatch);
    }
}
