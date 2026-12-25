//! Filesystem helpers: atomic writes, verified copies and free-space probing.

use crate::digest::{FileCheck, Sha256Digest, check_file, hash_reader};
use crate::error::{Code, Error, Result};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

fn temp_sibling(path: &Path) -> PathBuf {
    let mut bytes = [0u8; 6];
    let _ = getrandom::fill(&mut bytes);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{name}.{}.part", hex::encode(bytes)))
}

fn sync_parent(path: &Path) {
    // Directory fsync is unsupported on Windows; on Unix it makes the rename durable.
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// `rename` that tolerates the transient `PermissionDenied` Windows reports while another
/// process (an antivirus or search indexer) briefly holds a handle inside a freshly written
/// file or directory. Other errors, and a denial that persists for about two seconds, fail.
pub fn rename_retrying(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 0u64;
    loop {
        match fs::rename(from, to) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 12 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(25 * attempt));
            }
            other => return other,
        }
    }
}

/// Write bytes to `path` atomically, replacing any existing file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
    }
    let temp = temp_sibling(path);
    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        rename_retrying(&temp, path)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&temp);
        return Err(Error::io(path.display(), &e));
    }
    sync_parent(path);
    Ok(())
}

/// Write bytes to a path that must not already exist.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.exists() {
        return Err(Error::new(Code::DestinationExists, format!("{} already exists", path.display())));
    }
    write_atomic(path, bytes)
}

/// Copy `src` to a new file `dst`, verifying the digest while copying and again after writing.
/// The destination must not exist. Damaged input never reaches the destination name.
pub fn copy_verified(src: &Path, dst: &Path, expected: &Sha256Digest, expected_len: u64) -> Result<()> {
    if dst.exists() {
        return Err(Error::new(Code::DestinationExists, format!("{} already exists", dst.display())));
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
    }
    let temp = temp_sibling(dst);
    let outcome = (|| -> Result<()> {
        let input = File::open(src).map_err(|e| Error::io(src.display(), &e))?;
        let mut output = OpenOptions::new().write(true).create_new(true).open(&temp).map_err(|e| Error::io(temp.display(), &e))?;
        let tee = TeeReader { inner: input.take(expected_len + 1), sink: &mut output };
        let (digest, len) = hash_reader(tee).map_err(|e| Error::io(src.display(), &e))?;
        if len != expected_len {
            return Err(Error::new(Code::ObjectSizeMismatch, format!("expected {expected_len} bytes, read {len}")).with_subject(src.display().to_string()));
        }
        if &digest != expected {
            return Err(Error::new(Code::ObjectDigestMismatch, format!("expected {expected}, found {digest}")).with_subject(src.display().to_string()));
        }
        output.sync_all().map_err(|e| Error::io(temp.display(), &e))?;
        drop(output);
        rename_retrying(&temp, dst).map_err(|e| Error::io(dst.display(), &e))?;
        sync_parent(dst);
        match check_file(dst, expected, expected_len) {
            FileCheck::Valid => Ok(()),
            other => {
                let _ = fs::remove_file(dst);
                Err(Error::new(Code::ObjectDigestMismatch, format!("re-read after write failed: {other:?}")).with_subject(dst.display().to_string()))
            }
        }
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(&temp);
    }
    outcome
}

struct TeeReader<'a, R: Read, W: Write> {
    inner: R,
    sink: &'a mut W,
}

impl<R: Read, W: Write> Read for TeeReader<'_, R, W> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.sink.write_all(&buf[..n])?;
        Ok(n)
    }
}

/// Reports usable free space; injectable so insufficient-space paths are testable.
pub trait SpaceProbe: Send + Sync {
    fn available(&self, path: &Path) -> std::io::Result<u64>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct FsSpaceProbe;

impl SpaceProbe for FsSpaceProbe {
    fn available(&self, path: &Path) -> std::io::Result<u64> {
        let mut probe = path.to_path_buf();
        while !probe.exists() {
            match probe.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => probe = parent.to_path_buf(),
                _ => {
                    probe = PathBuf::from(".");
                    break;
                }
            }
        }
        fs4::available_space(&probe)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FixedSpaceProbe(pub u64);

impl SpaceProbe for FixedSpaceProbe {
    fn available(&self, _path: &Path) -> std::io::Result<u64> {
        Ok(self.0)
    }
}

/// Required headroom beyond payload bytes: 1 MiB plus 1%.
pub fn required_with_headroom(payload: u64) -> u64 {
    payload + 1024 * 1024 + payload / 100
}

/// True if `path` is an existing non-empty directory or any existing non-directory.
pub fn is_occupied(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::read_dir(path).map(|mut d| d.next().is_some()).unwrap_or(true),
        Ok(_) => true,
        Err(_) => false,
    }
}

/// Recursively list regular files under `root` as `/`-separated relative strings.
/// Symbolic links are reported separately and never followed.
pub fn list_files(root: &Path) -> std::io::Result<(Vec<String>, Vec<String>)> {
    let mut files = Vec::new();
    let mut links = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                links.push(rel);
            } else if kind.is_dir() {
                stack.push((entry.path(), rel));
            } else {
                files.push(rel);
            }
        }
    }
    files.sort();
    links.sort();
    Ok((files, links))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_copy_rejects_damage_and_existing_destination() {
        let dir = tempfile::tempdir().expect("tempdir");
        let src = dir.path().join("src.txt");
        fs::write(&src, b"hello").expect("write");
        let good = Sha256Digest::of_bytes(b"hello");
        let dst = dir.path().join("out/dst.txt");
        copy_verified(&src, &dst, &good, 5).expect("copy");
        assert_eq!(fs::read(&dst).expect("read"), b"hello");
        assert_eq!(copy_verified(&src, &dst, &good, 5).expect_err("exists").code, Code::DestinationExists);
        let bad = Sha256Digest::of_bytes(b"jello");
        let dst2 = dir.path().join("out/dst2.txt");
        assert_eq!(copy_verified(&src, &dst2, &bad, 5).expect_err("bad").code, Code::ObjectDigestMismatch);
        assert!(!dst2.exists());
        let (files, _) = list_files(&dir.path().join("out")).expect("list");
        assert_eq!(files, vec!["dst.txt".to_owned()], "no temporary files remain");
    }

    #[test]
    fn atomic_write_replaces() {
        let dir = tempfile::tempdir().expect("tempdir");
        let p = dir.path().join("a/b.json");
        write_atomic(&p, b"1").expect("w1");
        write_atomic(&p, b"2").expect("w2");
        assert_eq!(fs::read(&p).expect("read"), b"2");
        assert_eq!(write_new(&p, b"3").expect_err("exists").code, Code::DestinationExists);
    }
}
