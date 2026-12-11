//! Crash reports, feedback and log zips: `vicity.ps1`'s reports, sent to the
//! same relay (`tools\report-relay`) in the same form, so the relay and its
//! channel see no difference between the two launchers.
//!
//! What leaves the PC: this PC's parts, ViCity's version, the crash's headline,
//! the user's words and (when asked for) the newest logs and settings, with the
//! Windows user name, the PC's name and IPv4 addresses taken out.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::fetch::R;
use crate::hardware::Hardware;
use crate::i18n::tr;

/// The relay; `VICITY_REPORT_URL` points the launcher at another (a test relay). (Its address is the Cloudflare
/// account's, named before the rename to ViCity; it stays.)
const REPORT_URL: &str = "https://vicity-report-relay.jaxe-reports.workers.dev/v1/report";

/// The name the launcher gives the relay (its User-Agent, `<name>/<version>`), and the tester key's header; the
/// same as `vicity.ps1` `$RelayClient` / `$RelayTesterHeader`. The relay (`tools/report-relay`) also takes the names
/// from before the rename to ViCity (`jaxe-launcher`, `X-Jaxe-Tester`), which older launchers send.
const RELAY_CLIENT: &str = "vicity-launcher";
const RELAY_TESTER_HEADER: &str = "X-ViCity-Tester";

fn report_url() -> String {
    std::env::var("VICITY_REPORT_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| REPORT_URL.to_owned())
}

/// The lines that name a crash in the logs (matched without regard to case).
const CRASH_WORDS: [&str; 3] = ["device removed", "unhandled exception", "panicked"];

/// The relay's limit on the zip is 2 MB; a little under it, as the classic launcher.
const MAX_ZIP: usize = 1900 * 1024;

fn has_crash(text: &str) -> bool {
    let t = text.to_lowercase();
    CRASH_WORDS.iter().any(|w| t.contains(w))
}

// ---------- scrubbing ----------

/// The names taken out of what leaves the PC.
pub struct Scrub {
    user: String,
    pc: String,
}

impl Scrub {
    pub fn from_env() -> Self {
        Scrub {
            user: std::env::var("USERNAME").unwrap_or_default(),
            pc: std::env::var("COMPUTERNAME").unwrap_or_default(),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(user: &str, pc: &str) -> Self {
        Scrub {
            user: user.to_owned(),
            pc: pc.to_owned(),
        }
    }

    /// Only the user name (`Save Logs`: the zip stays on this PC until the
    /// user sends it somewhere).
    fn user_only(&self, text: &str) -> String {
        if self.user.is_empty() {
            return text.to_owned();
        }
        replace_ci(text, &self.user, "user")
    }

    /// `Protect-ReportText`: the user name (2+ letters), the PC's name (3+) and
    /// IPv4 addresses (multiplayer peers).
    fn all(&self, text: &str) -> String {
        let mut t = text.to_owned();
        if self.user.chars().count() >= 2 {
            t = replace_ci(&t, &self.user, "user");
        }
        if self.pc.chars().count() >= 3 {
            t = replace_ci(&t, &self.pc, "pc");
        }
        mask_ips(&t)
    }

    /// As [`Scrub::all`], but outside places the names only where they stand as words of their own: a user called
    /// "Ben" leaves "benchmark" and hashes whole (the Benchmark's report, whose fixed words a reader and
    /// `vicity-gate` must find again). Inside a word that looks like a place ([`looks_like_a_place`]: a path, an
    /// address) the names go wherever they are, as in `C:\Users\robin1`.
    pub(crate) fn words(&self, text: &str) -> String {
        let names: Vec<(&str, &str)> = [(&self.user, 2, "user"), (&self.pc, 3, "pc")]
            .into_iter()
            .filter(|(n, min, _)| n.chars().count() >= *min)
            .map(|(n, _, w)| (n.as_str(), w))
            .collect();
        let stop = |c: char| c.is_whitespace() || "\"'`,;()[]<>|".contains(c);
        // A name with a space (or another of the stops) in it ("Robin Miller") is never one word below: it goes
        // first, wherever it stands as words of its own.
        let mut text = text.to_owned();
        for (n, with) in &names {
            if n.chars().any(stop) {
                text = replace_word_ci(&text, n, with);
            }
        }
        let flush = |word: &mut String, out: &mut String| {
            let mut w = std::mem::take(word);
            for (n, with) in &names {
                w = if looks_like_a_place(&w) {
                    replace_ci(&w, n, with)
                } else {
                    replace_word_ci(&w, n, with)
                };
            }
            out.push_str(&w);
        };
        let mut out = String::with_capacity(text.len());
        let mut word = String::new();
        for c in text.chars() {
            if stop(c) {
                flush(&mut word, &mut out);
                out.push(c);
            } else {
                word.push(c);
            }
        }
        flush(&mut word, &mut out);
        mask_ips(&out)
    }
}

/// Whether a word looks like a place, where a name may be glued to other letters: a path (`\`, `X:/`), a link or
/// an address (`://`, `@`).
pub(crate) fn looks_like_a_place(word: &str) -> bool {
    word.contains('\\') || word.contains(":/") || word.contains('@')
}

/// As [`replace_ci`], but only where no letter or digit stands right before or after `needle`.
fn replace_word_ci(text: &str, needle: &str, with: &str) -> String {
    let want: Vec<char> = needle.chars().collect();
    if want.is_empty() {
        return text.to_owned();
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let have: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < have.len() {
        let end = i + want.len();
        if end <= have.len()
            && (i == 0 || !have[i - 1].is_alphanumeric())
            && (end == have.len() || !have[end].is_alphanumeric())
            && have[i..end].iter().zip(&want).all(|(a, b)| same(*a, *b))
        {
            out.push_str(with);
            i = end;
        } else {
            out.push(have[i]);
            i += 1;
        }
    }
    out
}

/// Every `needle` in `text`, in any letter case, replaced (as PowerShell's
/// `-replace` of an escaped name).
pub(crate) fn replace_ci(text: &str, needle: &str, with: &str) -> String {
    let want: Vec<char> = needle.chars().collect();
    if want.is_empty() {
        return text.to_owned();
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let have: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < have.len() {
        if have.len() - i >= want.len()
            && have[i..i + want.len()]
                .iter()
                .zip(&want)
                .all(|(a, b)| same(*a, *b))
        {
            out.push_str(with);
            i += want.len();
        } else {
            out.push(have[i]);
            i += 1;
        }
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `\b(?:\d{1,3}\.){3}\d{1,3}\b` replaced by `<ip>`.
pub(crate) fn mask_ips(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit() && (i == 0 || !is_word(chars[i - 1]));
        if starts && let Some(end) = ip_at(&chars, i) {
            out.push_str("<ip>");
            i = end;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// The end of an address beginning at `i`: four runs of 1 to 3 digits joined
/// by dots, with no word character after it.
fn ip_at(c: &[char], mut i: usize) -> Option<usize> {
    for part in 0..4 {
        let from = i;
        while i < c.len() && c[i].is_ascii_digit() {
            i += 1;
        }
        if !(1..=3).contains(&(i - from)) {
            return None;
        }
        if part < 3 {
            if c.get(i) != Some(&'.') {
                return None;
            }
            i += 1;
        }
    }
    if c.get(i).is_some_and(|&ch| is_word(ch)) {
        return None;
    }
    Some(i)
}

// ---------- files ----------

fn modified(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// The files in `dir` whose names pass `keep`, newest first.
fn newest(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<(PathBuf, SystemTime)> {
    let mut v: Vec<(PathBuf, SystemTime)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| keep(&e.file_name().to_string_lossy()))
        .filter_map(|e| Some((e.path(), modified(&e.path())?)))
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.1));
    v
}

fn is_run_err(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("run-") && n.ends_with(".log.err")
}

fn read_text(p: &Path) -> String {
    fs::read(p)
        .map(|b| {
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
            String::from_utf8_lossy(b).into_owned()
        })
        .unwrap_or_default()
}

/// A name the relay takes for a zip entry: `^[\w .()+-]{1,120}\.(log|err|txt|ini)$`.
fn relay_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(dot) = lower.rfind('.') else {
        return false;
    };
    let (stem, ext) = (&name[..dot], &lower[dot + 1..]);
    matches!(ext, "log" | "err" | "txt" | "ini")
        && (1..=120).contains(&stem.len())
        && stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " _.()+-".contains(c))
}

/// `New-LogBundle`: the newest logs (6), the game's newest crash logs (3), its
/// crash list and settings, as a flat zip in memory. `tail` > 0 (a report):
/// each file scrubbed whole and cut to its last `tail` characters. None when
/// there is nothing to put in.
pub fn bundle(
    root: &Path,
    title_id: Option<&str>,
    tail: usize,
    scrub: &Scrub,
) -> R<Option<Vec<u8>>> {
    let mut files: Vec<PathBuf> = newest(&root.join("logs"), relay_name)
        .into_iter()
        .take(6)
        .map(|(p, _)| p)
        .collect();
    if let Some(tid) = title_id {
        let data = root.join("data").join(tid);
        files.extend(
            newest(&data.join("temp"), |n| {
                n.to_ascii_lowercase().ends_with(".crash.log") && relay_name(n)
            })
            .into_iter()
            .take(3)
            .map(|(p, _)| p),
        );
        for f in ["crashes.log", "settings.ini"] {
            if data.join(f).is_file() {
                files.push(data.join(f));
            }
        }
    }
    if files.is_empty() {
        return Ok(None);
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut names: Vec<String> = Vec::new();
    for f in files {
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.is_empty() || names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let mut text = scrub.user_only(&read_text(&f));
        if tail > 0 {
            text = scrub.all(&text);
            let n = text.chars().count();
            if n > tail {
                let cut: String = text.chars().skip(n - tail).collect();
                text = format!(
                    "[... the first {} characters are left out ...]\r\n{cut}",
                    n - tail
                );
            }
        }
        zip.start_file(name.as_str(), opts)
            .map_err(|e| e.to_string())?;
        zip.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        names.push(name);
    }
    let bytes = zip.finish().map_err(|e| e.to_string())?.into_inner();
    Ok(Some(bytes))
}

// ---------- crash headline ----------

#[derive(Default)]
struct Headline {
    summary: String,
    signature: String,
}

/// `Get-CrashHeadline`: the line naming the last crash (the newest run's error
/// log, else the game's crash list) and its signature, the same for every
/// player who hits that crash (the relay counts repeats by it).
fn headline(root: &Path, title_id: Option<&str>, scrub: &Scrub) -> Headline {
    let mut line = String::new();
    if let Some((err, _)) = newest(&root.join("logs"), is_run_err).into_iter().next() {
        line = read_text(&err)
            .lines()
            .find(|l| has_crash(l))
            .unwrap_or_default()
            .to_owned();
    }
    if line.is_empty()
        && let Some(tid) = title_id
    {
        line = read_text(&root.join("data").join(tid).join("crashes.log"))
            .lines()
            .rfind(|l| has_crash(l))
            .unwrap_or_default()
            .to_owned();
    }
    let mut line = scrub.all(&line).trim().to_owned();
    if line.chars().count() > 300 {
        line = line.chars().take(300).collect();
    }
    if line.is_empty() {
        return Headline::default();
    }
    let signature = signature_of(&line);
    Headline {
        summary: line,
        signature,
    }
}

/// The line without what differs from one PC or run to the next (the detail in
/// brackets, long hex pointers), lowered, hashed: 16 hex digits.
fn signature_of(line: &str) -> String {
    let key = match line.find('(') {
        Some(i) => line[..i].trim_end(),
        None => line,
    };
    let mut k = String::new();
    let c: Vec<char> = key.chars().collect();
    let mut i = 0;
    while i < c.len() {
        if c[i] == '0' && c.get(i + 1).is_some_and(|x| *x == 'x' || *x == 'X') {
            let mut j = i + 2;
            while j < c.len() && c[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j - (i + 2) >= 9 {
                k.push_str("0x#");
                i = j;
                continue;
            }
        }
        k.push(c[i]);
        i += 1;
    }
    let hash = Sha256::digest(k.to_lowercase().as_bytes());
    hash[..8].iter().map(|b| format!("{b:02x}")).collect()
}

// ---------- sending ----------

/// What a report goes with.
pub struct Ctx<'a> {
    pub root: &'a Path,
    pub title_id: Option<String>,
    pub version: String,
    pub hw: &'a Hardware,
    pub profile: String,
    pub lang: String,
    pub tester_key: String,
}

/// Windows' version as .NET's `Environment.OSVersion` writes it (`10.0.26100.0`).
#[cfg(windows)]
pub(crate) fn os_version() -> String {
    use windows::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows::core::{PCWSTR, w};
    let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let dword = |name: PCWSTR| -> Option<u32> {
        let mut v = 0u32;
        let mut size = 4u32;
        // SAFETY: a 4-byte value into a 4-byte buffer.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut v).cast()),
                Some(&mut size),
            )
        }
        .is_ok()
        .then_some(v)
    };
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its size in bytes are passed together.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let build = if read.is_ok() {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    } else {
        String::new()
    };
    match (
        dword(w!("CurrentMajorVersionNumber")),
        dword(w!("CurrentMinorVersionNumber")),
    ) {
        (Some(a), Some(b)) if !build.is_empty() => format!("{a}.{b}.{build}.0"),
        _ => String::new(),
    }
}

#[cfg(not(windows))]
pub(crate) fn os_version() -> String {
    String::new()
}

fn agent(version: &str) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        // As the classic launcher: given up after 25 seconds.
        .timeout_global(Some(Duration::from_secs(25)))
        .http_status_as_error(false)
        // The relay only takes the launcher's own name with a version.
        .user_agent(format!("{RELAY_CLIENT}/{version}"))
        .build()
        .new_agent()
}

/// The relay's answer.
#[derive(Serialize, Clone, Debug)]
pub struct Sent {
    pub ok: bool,
    /// The relay's error word (`rate_limited`, `bad_tester_key`, ...), or
    /// `offline` when it could not be reached.
    pub error: String,
}

/// `Send-Report`: a crash report or feedback to the relay; never fails, gives
/// up after 25 seconds.
pub fn send(ctx: &Ctx, kind: &str, message: &str, with_logs: bool) -> Sent {
    let mut out = Sent {
        ok: false,
        error: "offline".into(),
    };
    let scrub = Scrub::from_env();
    let tid = ctx.title_id.as_deref();
    let head = if kind == "crash" {
        headline(ctx.root, tid, &scrub)
    } else {
        Headline::default()
    };
    // The relay takes a version of letters, digits and . _ + - only.
    let version = if !ctx.version.is_empty()
        && ctx.version.len() <= 32
        && ctx
            .version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
    {
        ctx.version.clone()
    } else {
        "unknown".to_owned()
    };
    let meta = serde_json::json!({
        "kind": kind,
        "version": version,
        "gpu": ctx.hw.gpu,
        "cpu": ctx.hw.cpu,
        "vram_gb": ctx.hw.vram_gb,
        "ram_gb": ctx.hw.ram_gb,
        "os": os_version(),
        "profile": ctx.profile,
        "lang": ctx.lang,
        "signature": head.signature,
        "summary": head.summary,
        "message": scrub.all(message),
    });
    let mut zip = None;
    if with_logs {
        for cap in [400_000, 120_000, 30_000] {
            match bundle(ctx.root, tid, cap, &scrub) {
                Ok(Some(z)) if z.len() <= MAX_ZIP => {
                    zip = Some(z);
                    break;
                }
                Ok(Some(_)) => {}
                _ => break,
            }
        }
    }
    let boundary = format!(
        "vicity{:032x}",
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    );
    let mut body: Vec<u8> = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"meta\"\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{meta}\r\n"
        )
        .as_bytes(),
    );
    if let Some(z) = &zip {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"logs\"; filename=\"logs.zip\"\r\nContent-Type: application/zip\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(z);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    let mut req = agent(&version).post(&report_url()).header(
        "Content-Type",
        format!("multipart/form-data; boundary={boundary}"),
    );
    let key = ctx.tester_key.trim();
    if !key.is_empty() {
        req = req.header(RELAY_TESTER_HEADER, key);
    }
    let Ok(mut resp) = req.send(&body[..]) else {
        return out;
    };
    let status = resp.status().as_u16();
    let answer: Option<serde_json::Value> = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_string()
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let ok = answer
        .as_ref()
        .and_then(|a| a.get("ok"))
        .and_then(|v| v.as_bool());
    let error = answer
        .as_ref()
        .and_then(|a| a.get("error"))
        .and_then(|v| v.as_str());
    if (200..300).contains(&status) && ok == Some(true) {
        out.ok = true;
        out.error.clear();
    } else if let Some(e) = error {
        out.error = e.to_owned();
    } else {
        out.error = format!("http {status}");
    }
    out
}

/// `Get-ReportResultText`: what to tell the user after sending.
pub fn result_text(r: &Sent) -> String {
    if r.ok {
        return tr!("reports.sent");
    }
    match r.error.as_str() {
        "rate_limited" => tr!("reports.rate_limited"),
        "bad_tester_key" => tr!("reports.bad_tester_key"),
        "daily_limit" => tr!("reports.daily_limit"),
        e => tr!("reports.unreachable", error = e),
    }
}

// ---------- save logs ----------

/// The user's desktop folder (where Windows has it, also when moved to OneDrive).
#[cfg(windows)]
pub fn desktop() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the returned string is read, then freed with CoTaskMemFree as the API asks.
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            if !s.is_empty() {
                return PathBuf::from(s);
            }
        }
    }
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default()).join("Desktop")
}

#[cfg(not(windows))]
pub fn desktop() -> PathBuf {
    std::env::temp_dir()
}

/// `Save-Logs`: the logs zip (user name taken out) on the desktop. Its path.
pub fn save_logs(root: &Path, title_id: Option<&str>) -> R<PathBuf> {
    let zip =
        bundle(root, title_id, 0, &Scrub::from_env())?.ok_or_else(|| tr!("reports.no_logs"))?;
    let dir = desktop();
    let dest = dir.join(format!("vicity-logs-{}.zip", crate::start::stamp()));
    fs::write(&dest, zip).map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(dest)
}

// ---------- after a crash ----------

/// A crash the launcher has not asked about yet.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Crash {
    /// The newest run's error log says the driver stopped the game (the AMD
    /// crash fix may help).
    pub device_removed: bool,
}

/// .NET's `DateTime.Ticks` of a UTC time (100 ns since 0001-01-01): the
/// classic launcher keeps `CrashSeen` in that form, and both read it.
fn ticks(t: SystemTime) -> String {
    const UNIX_AT: u128 = 621_355_968_000_000_000;
    let d = t.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    (UNIX_AT + d.as_nanos() / 100).to_string()
}

/// `Ask-CrashUpload`'s check: the game's newest crash record (its crash list or
/// a crash log of its own) when it is newer than the one last asked about
/// (`seen`, kept by `remember`) and was a crash, not a normal close.
pub fn check(root: &Path, title_id: &str, seen: &str, remember: &dyn Fn(&str)) -> Option<Crash> {
    let data = root.join("data").join(title_id);
    let mut found: Vec<(PathBuf, SystemTime)> = newest(&data.join("temp"), |n| {
        n.to_ascii_lowercase().ends_with(".crash.log")
    });
    if let Some(t) = modified(&data.join("crashes.log")) {
        found.push((data.join("crashes.log"), t));
    }
    let (_, last) = found.into_iter().max_by_key(|(_, t)| *t)?;
    let stamp = ticks(last);
    if seen == stamp {
        return None;
    }
    let first = seen.is_empty();
    remember(&stamp);
    // An install new to this asks nothing about crashes from before it.
    if first
        && SystemTime::now()
            .duration_since(last)
            .is_ok_and(|d| d > Duration::from_secs(86_400))
    {
        return None;
    }
    let err = newest(&root.join("logs"), is_run_err).into_iter().next();
    let text = err.as_ref().map(|(p, _)| read_text(p)).unwrap_or_default();
    // A normal close or quit is no crash: the newest run log says how it ended.
    if let Some((_, t)) = &err {
        let lower = text.to_lowercase();
        let near = last
            .checked_sub(Duration::from_secs(120))
            .is_none_or(|from| *t >= from);
        let closed = lower.contains("title: suspending (window closed") // i18n-ignore: the engine's log, read
            || lower.contains("title: suspending (quit");
        if near && closed && !has_crash(&text) {
            return None;
        }
    }
    Some(Crash {
        device_removed: text.to_lowercase().contains("device removed"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scrub() -> Scrub {
        Scrub {
            user: "Saka".into(),
            pc: "GAMER-PC".into(),
        }
    }

    #[test]
    fn takes_names_and_addresses_out() {
        let s = scrub();
        assert_eq!(
            s.all(r"C:\Users\saka\x on gamer-pc from 192.168.1.20:7777"),
            r"C:\Users\user\x on pc from <ip>:7777"
        );
        // Not addresses: version numbers with 4 digits, or ones inside words.
        assert_eq!(
            s.all("v2026.12.09.3 a1.2.3.4 1.2.3.4.5"),
            "v2026.12.09.3 a1.2.3.4 <ip>.5"
        );
        assert_eq!(s.user_only("SAKA at 10.0.0.1"), "user at 10.0.0.1");
    }

    #[test]
    fn signature_ignores_the_detail() {
        let a = signature_of("device removed (reason 0x887A0006) at 0x00007ff6a1b2c3d4");
        let b = signature_of("Device Removed (reason 0x887A0005)");
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
        assert_eq!(
            signature_of("panicked at 0x00007ff6a1b2c3d4 in x"),
            signature_of("panicked at 0x00007ff600000000 in x")
        );
        assert_ne!(
            signature_of("panicked at 0x1234 in x"),
            signature_of("panicked at 0x5678 in x")
        );
    }

    /// The same signatures `vicity.ps1` makes (worked out with its own PowerShell), so the relay counts one crash
    /// from both launchers together.
    #[test]
    fn signature_as_the_classic_launcher() {
        assert_eq!(
            signature_of("Device removed (0x887A0006) at <ip>"),
            "3323e60c2ea444de"
        );
        assert_eq!(
            // (A crate's name from before the rename to ViCity: the value was worked out for this text.)
            signature_of("panicked at 0x00007FF6A1B2C3D4 in jaxe_gpu"),
            "b24f25038e61fe88"
        );
    }

    #[test]
    fn ticks_as_dotnet() {
        assert_eq!(ticks(SystemTime::UNIX_EPOCH), "621355968000000000");
        assert_eq!(
            ticks(SystemTime::UNIX_EPOCH + Duration::from_secs(1)),
            "621355968010000000"
        );
    }

    #[test]
    fn relay_names() {
        assert!(relay_name("run-20261210-101010.log.err"));
        assert!(relay_name("settings-20261210-101010.txt"));
        assert!(relay_name("crashes.log"));
        assert!(!relay_name("vicity-logs.zip"));
        assert!(!relay_name("résumé.log"));
    }

    #[test]
    fn crash_check_and_bundle() {
        let root = std::env::temp_dir().join(format!("vicity-reports-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let data = root.join("data").join("1A2B3C4D");
        fs::create_dir_all(data.join("temp")).unwrap();
        fs::create_dir_all(root.join("logs")).unwrap();
        fs::write(
            root.join("logs").join("run-1.log.err"),
            "start\nDXGI device removed (0x887A0006)\n",
        )
        .unwrap();
        fs::write(root.join("logs").join("other.zip"), "x").unwrap();
        fs::write(data.join("crashes.log"), "panicked at x\n").unwrap();
        let seen = std::cell::RefCell::new(String::new());
        let c = check(&root, "1A2B3C4D", "", &|s| {
            *seen.borrow_mut() = s.to_owned()
        })
        .unwrap();
        assert!(c.device_removed);
        let stamp = seen.borrow().clone();
        assert!(!stamp.is_empty());
        // Asked about once.
        assert!(check(&root, "1A2B3C4D", &stamp, &|_| {}).is_none());
        // A normal close after it is no crash.
        fs::write(
            root.join("logs").join("run-1.log.err"),
            "title: suspending (window closed)\n",
        )
        .unwrap();
        assert!(check(&root, "1A2B3C4D", "1", &|_| {}).is_none());

        let z = bundle(&root, Some("1A2B3C4D"), 5, &scrub())
            .unwrap()
            .unwrap();
        let mut a = zip::ZipArchive::new(std::io::Cursor::new(z)).unwrap();
        let names: Vec<String> = (0..a.len())
            .map(|i| a.by_index(i).unwrap().name().to_owned())
            .collect();
        assert!(names.contains(&"run-1.log.err".to_owned()));
        assert!(names.contains(&"crashes.log".to_owned()));
        assert!(!names.iter().any(|n| n.ends_with(".zip")));
        let h = headline(&root, Some("1A2B3C4D"), &scrub());
        assert_eq!(h.summary, "panicked at x");
        fs::remove_dir_all(&root).unwrap();
    }

    /// The layer's once-a-minute lines (the session watch's line and warning, the memory line with its
    /// commit fields) are no crash, are left whole by the scrub (no name or address in them, no number
    /// taken for one), and do not hide the crash line after them.
    #[test]
    fn session_watch_and_memory_lines_are_no_crash() {
        let lines = [
            "2026-12-10T10:01:00.0Z  INFO vicity_gpu::sessionwatch: session watch: minute 12: in the world 58.2 fps, \
             9.4 ms a frame waiting for the GPU (best minute so far 61.0 fps, 8.8 ms); MB, with the change since the \
             last line: card in use 7310 (+212), card budget 7650, on the card in no pool of the layer's 905 (+4), \
             streamed textures 2950 (+180), alias pool, shared 1210, process commit 14820 (+260), system commit 21950 (+300)",
            "2026-12-10T10:02:00.0Z  WARN vicity_gpu::sessionwatch: session watch: frames wait for the GPU 48.0 ms in \
             the world this minute, 5 times the best minute's (8.8 ms): 14.1 fps against 61.0. If it stays, also in a \
             menu, the system has likely moved memory of the layer's off the card (the card's memory in use at its \
             budget); starting the game again undoes it. changed since minute 12, the last near the best, MB: \
             streamed textures +310 (now 3260)",
            "2026-12-10T10:02:00.1Z  INFO vicity_gpu::shadow: memory: process 9105 MB private and resident; host \
             copies of title memory 6340 alive 1144 MB; objects waiting for one to finish 3; process commit 14820 MB; \
             system commit 21950 of 32511 MB",
        ];
        let s = scrub();
        for l in lines {
            assert!(!has_crash(l), "{l}");
            assert_eq!(s.all(l), l);
        }
        let root = std::env::temp_dir().join(format!("vicity-watch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("logs")).unwrap();
        let err = root.join("logs").join("run-1.log.err");
        fs::write(&err, lines.join("\n")).unwrap();
        assert!(headline(&root, None, &s).summary.is_empty());
        fs::write(
            &err,
            format!("{}\nDXGI device removed (0x887A0006)\n", lines.join("\n")),
        )
        .unwrap();
        assert_eq!(
            headline(&root, None, &s).summary,
            "DXGI device removed (0x887A0006)"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    /// Against a relay at `VICITY_REPORT_URL` (a local stand-in): `cargo test sends -- --ignored`.
    #[test]
    #[ignore]
    fn sends_to_the_relay_in_its_form() {
        let root = std::env::temp_dir().join(format!("vicity-send-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("logs")).unwrap();
        fs::write(
            root.join("logs").join("run-1.log.err"),
            "Device removed (0x887A0006) at 192.168.0.5
",
        )
        .unwrap();
        fs::write(
            root.join("logs").join("settings-1.txt"),
            "x".repeat(900_000),
        )
        .unwrap();
        let hw = Hardware {
            gpu: "AMD Radeon RX 9070 XT".into(),
            cpu: "AMD Ryzen 7 9800X3D".into(),
            vram_gb: 16,
            ram_gb: 32,
            ..Hardware::default()
        };
        let ctx = Ctx {
            root: &root,
            title_id: None,
            version: "2026.12.09.3".into(),
            hw: &hw,
            profile: "Auto".into(),
            lang: "English".into(),
            tester_key: String::new(),
        };
        let r = send(&ctx, "crash", "", true);
        assert!(r.ok, "{}", r.error);
        let r = send(
            &ctx,
            "feedback",
            "The new launcher looks great, thanks!",
            false,
        );
        assert!(r.ok, "{}", r.error);
        let r = send(&ctx, "feedback", "short", false);
        assert_eq!(r.error, "bad_meta");
        fs::remove_dir_all(&root).unwrap();
    }
}
