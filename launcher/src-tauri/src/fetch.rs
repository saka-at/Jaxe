//! Downloads and files: HTTPS through Windows' own TLS and certificate store,
//! SHA-256 checks, zips, folder copies, and temporary folders that clean up
//! after themselves.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::i18n::tr;

pub type R<T> = Result<T, String>;

fn agent(timeout_s: u64) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        // As PowerShell's Invoke-WebRequest -TimeoutSec: a limit on getting the answer, and on each read of
        // the body (a stalled download), not on the whole download: a 100 MB file on a slow line still arrives.
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(timeout_s)))
        .timeout_per_read(Some(Duration::from_secs(120)))
        .user_agent("vicity-launcher")
        .build()
        .new_agent()
}

/// Downloads `url` into `to` (written whole or not at all).
pub fn download(url: &str, to: &Path, timeout_s: u64) -> R<()> {
    let mut resp = agent(timeout_s)
        .get(url)
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let part = to.with_extension("part");
    let r = (|| -> io::Result<()> {
        let mut f = fs::File::create(&part)?;
        let mut body = resp.body_mut().with_config().limit(u64::MAX).reader();
        io::copy(&mut body, &mut f)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&part, to)
    })();
    if r.is_err() {
        let _ = fs::remove_file(&part);
    }
    r.map_err(|e| format!("{url}: {e}"))
}

/// A GitHub API answer as JSON.
pub fn json(url: &str, timeout_s: u64) -> R<serde_json::Value> {
    let mut resp = agent(timeout_s)
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    let text = resp
        .body_mut()
        .with_config()
        .limit(16 << 20)
        .read_to_string()
        .map_err(|e| format!("{url}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{url}: {e}"))
}

/// The file's SHA-256 in upper-case hex (as `Get-FileHash` writes it), or ""
/// where there is no such file.
pub fn sha256(path: &Path) -> String {
    let Ok(mut f) = fs::File::open(path) else {
        return String::new();
    };
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match io::Read::read(&mut f, &mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(_) => return String::new(),
        }
    }
    h.finalize().iter().map(|b| format!("{b:02X}")).collect()
}

/// Downloads and checks against a pinned SHA-256.
pub fn download_checked(url: &str, to: &Path, sha: &str, timeout_s: u64) -> R<()> {
    download(url, to, timeout_s)?;
    let have = sha256(to);
    if !have.eq_ignore_ascii_case(sha) {
        let _ = fs::remove_file(to);
        return Err(tr!("fetch.not_expected", url = url, sha = have));
    }
    Ok(())
}

/// Unpacks a zip into `to` (entries that would land outside it are refused).
pub fn unzip(zip: &Path, to: &Path) -> R<()> {
    let f = fs::File::open(zip).map_err(|e| e.to_string())?;
    let mut a = zip::ZipArchive::new(f).map_err(|e| format!("{}: {e}", zip.display()))?;
    a.extract(to).map_err(|e| format!("{}: {e}", zip.display()))
}

/// The most a save's zip may unpack to (saves are 0.5 to 2 MB), and the most entries it may have.
pub const SAVE_UNPACKED: u64 = 64 << 20;
pub const SAVE_ENTRIES: usize = 512;

/// Unpacks a save's zip into `to` as [`unzip`] does, refusing one that would unpack to more than `max_bytes` or has
/// more than `max_entries` entries: the sizes it declares are checked before anything is written, and what is
/// written is counted too (a zip may declare less than it holds).
pub fn unzip_capped(zip: &Path, to: &Path, max_bytes: u64, max_entries: usize) -> R<()> {
    let too_big = || {
        tr!(
            "fetch.zip_too_big",
            path = zip.display(),
            mb = max_bytes >> 20,
            entries = max_entries
        )
    };
    let bad = |e: &dyn std::fmt::Display| format!("{}: {e}", zip.display());
    let f = fs::File::open(zip).map_err(|e| e.to_string())?;
    let mut a = zip::ZipArchive::new(f).map_err(|e| bad(&e))?;
    if a.len() > max_entries {
        return Err(too_big());
    }
    let mut declared = 0u64;
    for i in 0..a.len() {
        declared = declared.saturating_add(a.by_index_raw(i).map_err(|e| bad(&e))?.size());
    }
    if declared > max_bytes {
        return Err(too_big());
    }
    let mut left = max_bytes;
    for i in 0..a.len() {
        let mut e = a.by_index(i).map_err(|e| bad(&e))?;
        let Some(rel) = e.enclosed_name() else {
            return Err(bad(&format!("{}: outside the folder", e.name())));
        };
        let out = to.join(rel);
        if e.is_dir() {
            fs::create_dir_all(&out).map_err(|e| bad(&e))?;
            continue;
        }
        if let Some(p) = out.parent() {
            fs::create_dir_all(p).map_err(|e| bad(&e))?;
        }
        let mut w = fs::File::create(&out).map_err(|e| bad(&e))?;
        let n = io::copy(&mut io::Read::take(&mut e, left + 1), &mut w).map_err(|e| bad(&e))?;
        if n > left {
            return Err(too_big());
        }
        left -= n;
    }
    Ok(())
}

/// A folder under %TEMP%, removed with everything in it when dropped.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> R<Self> {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let p = std::env::temp_dir().join(format!("vicity-{tag}-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).map_err(|e| e.to_string())?;
        Ok(TempDir(p))
    }
    pub fn join(&self, p: impl AsRef<Path>) -> PathBuf {
        self.0.join(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// How `copy_tree` treats a file the target already has.
#[derive(Clone, Copy, PartialEq)]
pub enum Existing {
    Replace,
    /// Kept (the player's own edits).
    Keep,
}

/// Copies the tree `from` into `to` (merged with what is there). Folders
/// named in `skip_dirs` are left out. A missing `from` copies nothing.
pub fn copy_tree(from: &Path, to: &Path, existing: Existing, skip_dirs: &[&str]) -> io::Result<()> {
    let rd = match fs::read_dir(from) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    fs::create_dir_all(to)?;
    for e in rd {
        let e = e?;
        let ft = e.file_type()?;
        let dest = to.join(e.file_name());
        if ft.is_dir() {
            let name = e.file_name();
            if skip_dirs.iter().any(|s| name.eq_ignore_ascii_case(s)) {
                continue;
            }
            copy_tree(&e.path(), &dest, existing, skip_dirs)?;
        } else if ft.is_file() {
            if existing == Existing::Keep && dest.exists() {
                continue;
            }
            fs::copy(e.path(), &dest)?;
        }
    }
    Ok(())
}

/// The first folder under `dir` (itself included) that has `file`.
pub fn find_dir_with(dir: &Path, file: &str) -> Option<PathBuf> {
    if dir.join(file).is_file() {
        return Some(dir.to_path_buf());
    }
    let mut subs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    subs.sort();
    subs.iter().find_map(|d| find_dir_with(d, file))
}

/// Takes Windows' "from the internet" mark off every file under `dir`
/// (`Unblock-File`): a marked vicity-engine.exe asks before it starts.
pub fn unblock(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            unblock(&e.path());
        } else if ft.is_file() {
            let mut ads = e.path().into_os_string();
            ads.push(":Zone.Identifier");
            let _ = fs::remove_file(PathBuf::from(ads));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_keeping_or_replacing() {
        let t = TempDir::new("copytest").unwrap();
        let (a, b) = (t.join("a"), t.join("b"));
        fs::create_dir_all(a.join("sub")).unwrap();
        fs::create_dir_all(a.join("examples")).unwrap();
        fs::write(a.join("x.txt"), "new").unwrap();
        fs::write(a.join("sub").join("y.txt"), "y").unwrap();
        fs::write(a.join("examples").join("z.txt"), "z").unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(b.join("x.txt"), "mine").unwrap();
        copy_tree(&a, &b, Existing::Keep, &["examples"]).unwrap();
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "mine");
        assert!(b.join("sub").join("y.txt").is_file());
        assert!(!b.join("examples").exists());
        copy_tree(&a, &b, Existing::Replace, &[]).unwrap();
        assert_eq!(fs::read_to_string(b.join("x.txt")).unwrap(), "new");
        assert!(b.join("examples").join("z.txt").is_file());
        assert_eq!(
            sha256(&b.join("sub").join("y.txt")),
            "A1FCE4363854FF888CFF4B8E7875D600C2682390412A8CF79B37D0B11148B0FA"
        );
        assert_eq!(find_dir_with(&b, "y.txt"), Some(b.join("sub")));
    }
}
