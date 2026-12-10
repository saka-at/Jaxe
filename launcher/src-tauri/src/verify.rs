//! The game-file check: the files of the game folder against the known-good SHA-256 values of the game build this
//! engine supports (`known\<title id>-<version>.txt`, built into the launcher; another build is a new file there).
//!
//! The quick check (on its own, at the start and before Play) looks at every listed file's presence and size and
//! hashes the executable, `MicrosoftGame.Config` and the small files; a large file whose size is right counts as
//! "not checked yet" until the full check (a button) has hashed it. What was hashed is kept per file, keyed by its
//! path, size and times, in `<install>\data\vicity-game-check.json`, so an unchanged file is not hashed again, and
//! so is the player's acknowledgement of a set of differing files. Nothing is uploaded, and nothing in the game
//! folder is written, renamed or deleted: its files are only read.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fetch::R;
use crate::{game, update};

/// The known builds: `<title id>-<version>` and the list.
const LISTS: &[(&str, &str)] = &[(
    "7952987A-1.0.2.1",
    include_str!("../known/7952987A-1.0.2.1.txt"),
)];

/// Files up to this size are hashed by the quick check (the executable and `MicrosoftGame.Config` always are).
pub const QUICK_MAX: u64 = 64 << 20;

/// Where the results and the acknowledgement are kept (in the install, not in the game folder).
pub const STORE: &str = "vicity-game-check.json";

#[derive(Debug, Clone, PartialEq)]
pub struct KnownFile {
    /// Relative to the game folder, `/` between folders.
    pub path: String,
    pub size: u64,
    /// Lower-case hex.
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub struct Known {
    pub title_id: String,
    pub version: String,
    pub files: Vec<KnownFile>,
}

/// Reads one list: `#` comments, blank lines, and `sha256 size path` lines.
pub fn parse(name: &str, text: &str) -> R<Known> {
    let (title_id, version) = name
        .split_once('-')
        .ok_or_else(|| format!("{name}: not <title id>-<version>"))?;
    let mut files = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || format!("{name} line {}: {line:?}", i + 1);
        let mut it = line.splitn(3, ' ');
        let (Some(h), Some(s), Some(p)) = (it.next(), it.next(), it.next()) else {
            return Err(bad());
        };
        if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let size = s.parse::<u64>().map_err(|_| bad())?;
        update::entry_path(p).map_err(|_| bad())?;
        files.push(KnownFile {
            path: p.to_owned(),
            size,
            sha256: h.to_ascii_lowercase(),
        });
    }
    if files.is_empty() {
        return Err(format!("{name}: no files"));
    }
    Ok(Known {
        title_id: title_id.to_ascii_uppercase(),
        version: version.to_owned(),
        files,
    })
}

fn builds() -> &'static [Known] {
    static B: OnceLock<Vec<Known>> = OnceLock::new();
    B.get_or_init(|| LISTS.iter().filter_map(|(n, t)| parse(n, t).ok()).collect())
}

/// The list for a title: the one of its version, else (another version of a title with a list) the first one, so
/// the files that differ show.
pub fn known_for(title_id: &str, version: &str) -> Option<&'static Known> {
    let of_title = || {
        builds()
            .iter()
            .filter(|k| k.title_id.eq_ignore_ascii_case(title_id))
    };
    of_title()
        .find(|k| k.version == version)
        .or_else(|| of_title().next())
}

/// The game's version from its `MicrosoftGame.Config` (`<Identity ... Version="...">`).
pub fn read_version(game_dir: &Path) -> String {
    let Ok(text) = fs::read_to_string(game_dir.join("MicrosoftGame.Config")) else {
        return String::new();
    };
    let Some(at) = text.find("<Identity") else {
        return String::new();
    };
    let tag = &text[at..text[at..].find('>').map_or(text.len(), |e| at + e)];
    tag.find("Version=\"")
        .map(|i| &tag[i + 9..])
        .and_then(|v| v.split('"').next())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

// ---------- files the engine or the launchers put into the game folder ----------

// Neither launcher nor the engine writes into the game folder: the launchers write into the install, the shader
// cache and %LOCALAPPDATA% (start.rs, addons.rs, jaxe.ps1 read GameDir only), and the engine keeps what the game
// stores, its saves, caches, patched images, logs and bindings.ini in the install's data\, bin\ and logs\ or under
// %LOCALAPPDATA%\jaxe. The one exception is an install inside the game folder (or the game folder itself, which
// `game::guess_game_dir` allows): its files are the launcher's and not counted (`ours`).

/// Whether the file `rel_lower` (relative to the game folder, lower case, `/`) belongs to an install that sits in the
/// game folder: under `inside` (the install's path in the game folder), or, when the install is the game folder
/// itself, a top-level entry the list does not have, the title's data folder or this check's own file.
fn ours(rel_lower: &str, inside: Option<&str>, tops: &HashSet<String>, title_id: &str) -> bool {
    match inside {
        Some("") => {
            let top = rel_lower.split('/').next().unwrap_or_default();
            !tops.contains(top)
                || rel_lower.starts_with(&format!("data/{}/", title_id.to_ascii_lowercase()))
                || rel_lower.starts_with(&format!("data/{STORE}").to_ascii_lowercase())
        }
        Some(dir) => rel_lower.starts_with(&format!("{dir}/")),
        None => false,
    }
}

/// Where the install is inside the game folder ("" for the game folder itself), relative, lower case, `/`.
fn install_inside(root: &Path, game_dir: &Path) -> Option<String> {
    let canon = |p: &Path| fs::canonicalize(p).ok();
    let (r, g) = (canon(root)?, canon(game_dir)?);
    let rel = r.strip_prefix(&g).ok()?;
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

// ---------- what is remembered ----------

/// A file as it was when it was hashed: a change of its size or of either time hashes it again.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Seen {
    pub size: u64,
    /// Last written, in 100 ns steps.
    pub written: u64,
    /// Created, in 100 ns steps (a file replaced by a copy with the old date is new).
    pub created: u64,
    /// The NTFS change time, in 100 ns steps: any write, rename or attribute change moves it, and a copy that keeps
    /// the old dates (or a file put back under a deleted one's name) does not keep it. 0 where it cannot be read.
    #[serde(default)]
    pub changed: u64,
    pub sha256: String,
}

impl Seen {
    fn stamp(&self) -> Stamp {
        (self.size, self.written, self.created, self.changed)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct GameStore {
    /// Relative path (lower case, `/`) -> what was seen.
    #[serde(default)]
    pub files: BTreeMap<String, Seen>,
    /// The set of differing files the player acknowledged (see `Report::signature`).
    #[serde(default)]
    pub ack: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Store {
    /// Game folder (lower case) -> its results.
    #[serde(default)]
    pub games: BTreeMap<String, GameStore>,
}

fn store_path(root: &Path) -> PathBuf {
    root.join("data").join(STORE)
}

fn game_key(game_dir: &Path) -> String {
    let s = std::path::absolute(game_dir).unwrap_or_else(|_| game_dir.to_path_buf());
    s.display()
        .to_string()
        .trim_end_matches(['\\', '/'])
        .to_lowercase()
}

pub fn load(root: &Path) -> Store {
    fs::read_to_string(store_path(root))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Writes the store whole or not at all.
fn save(root: &Path, s: &Store) -> io::Result<()> {
    let p = store_path(root);
    if let Some(d) = p.parent() {
        fs::create_dir_all(d)?;
    }
    // One temporary file per process: the window and a `--play` may write at once.
    let tmp = p.with_extension(format!("json.{}.part", std::process::id()));
    fs::write(
        &tmp,
        serde_json::to_vec_pretty(s).map_err(io::Error::other)?,
    )?;
    fs::rename(&tmp, &p)
}

/// Changes the store under `lock` (the quick check, the full check and an acknowledgement may run at once).
fn update_store(root: &Path, lock: &Mutex<()>, f: impl FnOnce(&mut Store)) -> io::Result<()> {
    let _g = lock.lock();
    let mut s = load(root);
    f(&mut s);
    save(root, &s)
}

/// A file's size, last write, creation and change time.
type Stamp = (u64, u64, u64, u64);

/// The stamp of the file `p` (None: no such file).
fn stamp(p: &Path) -> Option<Stamp> {
    let m = fs::metadata(p).ok().filter(|m| m.is_file())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Some((
            m.len(),
            m.last_write_time(),
            m.creation_time(),
            change_time(p).unwrap_or(0),
        ))
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::MetadataExt;
        let ns = |t: io::Result<std::time::SystemTime>| {
            t.ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos() as u64 / 100)
        };
        Some((
            m.len(),
            ns(m.modified()),
            ns(m.created()),
            (m.ctime() as u64) * 10_000_000 + m.ctime_nsec() as u64 / 100,
        ))
    }
}

/// The NTFS change time of `p` (opened for its attributes only, every kind of sharing allowed).
#[cfg(windows)]
fn change_time(p: &Path) -> Option<u64> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FILE_BASIC_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FileBasicInfo, GetFileInformationByHandleEx,
    };
    let f = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .open(p)
        .ok()?;
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: the handle is open for the call; the buffer is a FILE_BASIC_INFO of the size passed.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(f.as_raw_handle()),
            FileBasicInfo,
            (&raw mut info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .ok()?;
    Some(info.ChangeTime as u64)
}

/// What a differing file that was not hashed is known by in an acknowledgement: its stamp, which any change moves.
fn stamp_id(st: Stamp) -> String {
    format!("t{}.{}.{}", st.1, st.2, st.3)
}

// ---------- the check ----------

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Its SHA-256 is the known one.
    Verified,
    Missing,
    /// Its size or SHA-256 is not the known one.
    Different,
    /// Its size is right; its content has not been hashed yet (a large file before a full check).
    Unchecked,
    /// In the game folder but not in the list.
    Unlisted,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileResult {
    pub path: String,
    pub state: State,
    /// Its size now (0 when missing).
    pub size: u64,
    /// The known size (0 when not in the list).
    pub expected: u64,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// The build the files were compared with ("7952987A 1.0.2.1"), "" when there is no list for this game.
    pub build: String,
    /// The version the game folder's `MicrosoftGame.Config` names.
    pub version: String,
    /// Every listed file, then the ones not in the list.
    pub files: Vec<FileResult>,
    pub verified: usize,
    pub missing: usize,
    pub different: usize,
    pub unchecked: usize,
    pub unlisted: usize,
    /// The missing and differing files, with their sizes and SHA-256: what an acknowledgement is for. "" when
    /// nothing is missing or different.
    pub signature: String,
    /// The player has acknowledged exactly this set.
    pub acknowledged: bool,
    /// The check was stopped before every file was hashed.
    pub cancelled: bool,
}

impl Report {
    /// Play must ask first.
    pub fn needs_ack(&self) -> bool {
        !self.signature.is_empty() && !self.acknowledged
    }

    /// The missing and differing files, for a message.
    pub fn problems(&self) -> Vec<&FileResult> {
        self.files
            .iter()
            .filter(|f| matches!(f.state, State::Missing | State::Different))
            .collect()
    }
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub files_done: usize,
    pub files: usize,
    /// The file hashed now.
    pub current: String,
}

/// What a check needs.
pub struct Ctx<'a> {
    /// The install (where the results are kept).
    pub root: &'a Path,
    pub game_dir: &'a Path,
    /// Guards the results file.
    pub lock: &'a Mutex<()>,
}

/// Hashes `p`, reading it in 1 MB pieces; `None` when `cancel` was set meanwhile.
fn hash_file(p: &Path, cancel: &AtomicBool, read: &dyn Fn(u64)) -> io::Result<Option<String>> {
    let mut f = fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        read(n as u64);
    }
    Ok(Some(
        h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

fn rel_path(dir: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(dir.to_path_buf(), |p, part| p.join(part))
}

/// Every file under `dir` (links not followed), relative with `/`.
fn walk(dir: &Path, rel: &str, out: &mut Vec<(String, u64)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(t) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        let r = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if t.is_dir() {
            walk(&e.path(), &r, out);
        } else if t.is_file() {
            out.push((r, e.metadata().map_or(0, |m| m.len())));
        }
    }
}

/// Checks the game folder: `full` hashes every listed file whose result is not remembered (else only the small ones,
/// the executable and `MicrosoftGame.Config`). `cancel` stops it (what was hashed is kept); `progress` hears how far
/// it is (about five times a second while it hashes).
pub fn check(
    cx: &Ctx,
    full: bool,
    cancel: &AtomicBool,
    progress: &(dyn Fn(Progress) + Sync),
) -> Report {
    let version = read_version(cx.game_dir);
    let title = game::read_title(cx.game_dir);
    // A list by the title id, else by the executable's name: a changed `<TitleId>` must not turn the check off.
    let known = title.as_ref().and_then(|t| {
        known_for(&t.title_id, &version).or_else(|| {
            let exe = t.exe.replace('\\', "/");
            builds()
                .iter()
                .find(|k| k.files.iter().any(|f| f.path.eq_ignore_ascii_case(&exe)))
        })
    });
    match (title, known) {
        (Some(t), Some(k)) => check_with(cx, &t.exe, k, version, full, cancel, progress),
        _ => Report {
            version,
            ..Default::default()
        },
    }
}

/// [`check`] against the list `known`, `exe` being the title's executable.
fn check_with(
    cx: &Ctx,
    exe: &str,
    known: &Known,
    version: String,
    full: bool,
    cancel: &AtomicBool,
    progress: &(dyn Fn(Progress) + Sync),
) -> Report {
    let key = game_key(cx.game_dir);
    let remembered = load(cx.root).games.get(&key).cloned().unwrap_or_default();
    let exe = exe.to_ascii_lowercase();

    // What each listed file is now (its state, size and, when it differs, what identifies the difference in an
    // acknowledgement: its SHA-256 or its stamp), and which ones must be hashed.
    let mut states: Vec<(State, u64, String)> = Vec::with_capacity(known.files.len());
    let mut jobs: Vec<(usize, Stamp)> = Vec::new();
    for (i, k) in known.files.iter().enumerate() {
        let lower = k.path.to_ascii_lowercase();
        let Some(st) = stamp(&rel_path(cx.game_dir, &k.path)) else {
            states.push((State::Missing, 0, String::new()));
            continue;
        };
        if st.0 != k.size {
            states.push((State::Different, st.0, stamp_id(st)));
            continue;
        }
        let before = remembered.files.get(&lower);
        match before.filter(|s| s.stamp() == st) {
            Some(s) if s.sha256 == k.sha256 => states.push((State::Verified, st.0, String::new())),
            Some(s) => states.push((State::Different, st.0, s.sha256.clone())),
            None => {
                let small = k.size <= QUICK_MAX || lower == exe || lower == "microsoftgame.config";
                // Found different before and changed since: still different until it is hashed again (a large
                // file by the full check), so a touched file does not turn into "not checked yet".
                if before.is_some_and(|s| s.sha256 != k.sha256) {
                    states.push((State::Different, st.0, stamp_id(st)));
                } else {
                    states.push((State::Unchecked, st.0, String::new()));
                }
                if full || small {
                    jobs.push((i, st));
                }
            }
        }
    }

    // Hashing: the largest first, on a few threads (one large file bounds the time), each result kept at once.
    jobs.sort_by_key(|(i, _)| std::cmp::Reverse(known.files[*i].size));
    let total: u64 = jobs.iter().map(|(i, _)| known.files[*i].size).sum();
    let done = AtomicU64::new(0);
    let files_done = AtomicUsize::new(0);
    let next = AtomicUsize::new(0);
    // Only a definite answer replaces the state above (a stopped hash leaves it).
    let results: Mutex<HashMap<usize, (State, String)>> = Mutex::new(HashMap::new());
    let last = Mutex::new(Instant::now() - Duration::from_secs(1));
    let current = Mutex::new(String::new());
    let tell = |force: bool| {
        if let Ok(mut l) = last.try_lock()
            && (force || l.elapsed() >= Duration::from_millis(200))
        {
            *l = Instant::now();
            progress(Progress {
                done: done.load(Ordering::Relaxed),
                total,
                files_done: files_done.load(Ordering::Relaxed),
                files: jobs.len(),
                current: current.lock().map(|c| c.clone()).unwrap_or_default(),
            });
        }
    };
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(1, 4)
        .min(jobs.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let j = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&(i, st)) = jobs.get(j) else { break };
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let k = &known.files[i];
                    if let Ok(mut c) = current.lock() {
                        c.clone_from(&k.path);
                    }
                    let p = rel_path(cx.game_dir, &k.path);
                    let read = |n: u64| {
                        done.fetch_add(n, Ordering::Relaxed);
                        tell(false);
                    };
                    let lower = k.path.to_ascii_lowercase();
                    let answer = match hash_file(&p, cancel, &read) {
                        // Counted (and kept) only when the file did not change while it was read.
                        Ok(Some(sha)) if stamp(&p) == Some(st) => {
                            let seen = Seen {
                                size: st.0,
                                written: st.1,
                                created: st.2,
                                changed: st.3,
                                sha256: sha.clone(),
                            };
                            // Not kept (a read-only data folder): hashed again next time, the answer stands.
                            let _ = update_store(cx.root, cx.lock, |s| {
                                s.games
                                    .entry(key.clone())
                                    .or_default()
                                    .files
                                    .insert(lower, seen);
                            });
                            Some(if sha == k.sha256 {
                                (State::Verified, String::new())
                            } else {
                                (State::Different, sha)
                            })
                        }
                        // Changed while it was read: a file the quick check must hash counts as different.
                        Ok(Some(_)) => {
                            (k.size <= QUICK_MAX || lower == exe || lower == "microsoftgame.config")
                                .then(|| (State::Different, "changing".to_owned()))
                        }
                        // Stopped.
                        Ok(None) => None,
                        // There but not readable (locked, no access): it cannot be the known file.
                        Err(_) => Some((State::Different, format!("unreadable {}", stamp_id(st)))),
                    };
                    if let (Some(a), Ok(mut r)) = (answer, results.lock()) {
                        r.insert(i, a);
                    }
                    files_done.fetch_add(1, Ordering::Relaxed);
                    tell(false);
                }
            });
        }
    });
    tell(true);
    for (i, (st, id)) in results.into_inner().unwrap_or_default() {
        states[i].0 = st;
        states[i].2 = id;
    }

    // The report.
    let mut r = Report {
        build: format!("{} {}", known.title_id, known.version),
        version,
        cancelled: cancel.load(Ordering::Relaxed),
        ..Default::default()
    };
    let mut sig = Sha256::new();
    let mut any = false;
    for (k, (state, size, id)) in known.files.iter().zip(&states) {
        match state {
            State::Verified => r.verified += 1,
            State::Missing => r.missing += 1,
            State::Different => r.different += 1,
            State::Unchecked => r.unchecked += 1,
            State::Unlisted => r.unlisted += 1,
        }
        if matches!(state, State::Missing | State::Different) {
            any = true;
            sig.update(format!(
                "{}|{state:?}|{size}|{id}\n",
                k.path.to_ascii_lowercase()
            ));
        }
        r.files.push(FileResult {
            path: k.path.clone(),
            state: *state,
            size: *size,
            expected: k.size,
        });
    }
    let listed: HashSet<String> = known
        .files
        .iter()
        .map(|k| k.path.to_ascii_lowercase())
        .collect();
    let tops: HashSet<String> = listed
        .iter()
        .map(|p| p.split('/').next().unwrap_or_default().to_owned())
        .collect();
    let inside = install_inside(cx.root, cx.game_dir);
    let mut all = Vec::new();
    walk(cx.game_dir, "", &mut all);
    all.sort();
    for (p, size) in all {
        let lower = p.to_ascii_lowercase();
        if listed.contains(&lower) || ours(&lower, inside.as_deref(), &tops, &known.title_id) {
            continue;
        }
        r.unlisted += 1;
        r.files.push(FileResult {
            path: p,
            state: State::Unlisted,
            size,
            expected: 0,
        });
    }
    if any {
        r.signature = format!(
            "{} {}",
            r.build,
            sig.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        r.acknowledged = load(cx.root)
            .games
            .get(&key)
            .is_some_and(|g| g.ack == r.signature);
    }
    r
}

/// Remembers that the player understood the risk of exactly this set of differing files (`signature` from the
/// report they were shown). A later check with another set asks again.
pub fn acknowledge(cx: &Ctx, signature: &str) -> R<()> {
    let key = game_key(cx.game_dir);
    update_store(cx.root, cx.lock, |s| {
        s.games.entry(key).or_default().ack = signature.to_owned();
    })
    .map_err(|e| {
        format!(
            "The answer could not be kept in {}: {e}",
            store_path(cx.root).display()
        )
    })
}

/// The warning Play shows (and `--play` prints): the files, and what it means.
pub fn warning(r: &Report) -> String {
    let p = r.problems();
    let mut names: Vec<String> = p
        .iter()
        .take(8)
        .map(|f| {
            format!(
                "{} ({})",
                f.path,
                if f.state == State::Missing {
                    "missing"
                } else {
                    "different"
                }
            )
        })
        .collect();
    if p.len() > 8 {
        names.push(format!("and {} more", p.len() - 8));
    }
    format!(
        "{} game file{} do{} not match the known files of the game build this engine supports ({}): {}. They may \
         have been changed or damaged, be of another game version, or not be the real files: the launcher cannot \
         tell which. The engine's own patches only fit the known build, so the game may crash or misbehave.",
        p.len(),
        if p.len() == 1 { "" } else { "s" },
        if p.len() == 1 { "es" } else { "" },
        r.build,
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::TempDir;

    fn sha(b: &[u8]) -> String {
        Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    }

    #[test]
    fn the_built_in_lists_read() {
        assert_eq!(builds().len(), LISTS.len());
        let k = known_for("7952987a", "1.0.2.1").unwrap();
        assert_eq!(k.files.len(), 109);
        assert!(k.files.iter().any(|f| f.path == "game_scarlett_master.exe"));
        assert!(k.files.iter().all(|f| f.sha256.len() == 64 && f.size > 0));
        // Another version of the title is compared with the list it has.
        assert_eq!(known_for("7952987A", "1.0.3.0").unwrap().version, "1.0.2.1");
        assert!(known_for("00000000", "1.0.2.1").is_none());
        assert!(parse("X-1", "abc 1 a.txt").is_err());
        assert!(parse("X-1", &format!("{} 1 ../a.txt", "0".repeat(64))).is_err());
        assert!(parse("X-1", "# nothing").is_err());
    }

    /// A made-up game folder and a list of its own (the built-in one belongs to real files).
    struct Fake {
        t: TempDir,
        known: Vec<KnownFile>,
        lock: Mutex<()>,
    }

    impl Fake {
        fn new(files: &[(&str, &[u8])]) -> Fake {
            let t = TempDir::new("verifytest").unwrap();
            let g = t.join("game");
            fs::create_dir_all(&g).unwrap();
            fs::create_dir_all(t.join("install")).unwrap();
            let mut known = Vec::new();
            for (p, b) in files {
                let f = rel_path(&g, p);
                fs::create_dir_all(f.parent().unwrap()).unwrap();
                fs::write(&f, b).unwrap();
                known.push(KnownFile {
                    path: (*p).to_owned(),
                    size: b.len() as u64,
                    sha256: sha(b),
                });
            }
            Fake {
                t,
                known,
                lock: Mutex::new(()),
            }
        }
        fn cx(&self) -> (PathBuf, PathBuf) {
            (self.t.join("install"), self.t.join("game"))
        }
    }

    /// `check` with the fake's own list in place of the built-in one.
    fn run(f: &Fake, full: bool) -> Report {
        let (root, g) = f.cx();
        let text: String = f
            .known
            .iter()
            .map(|k| format!("{} {} {}\n", k.sha256, k.size, k.path))
            .collect();
        fs::write(
            g.join("MicrosoftGame.Config"),
            "<Game><Identity Name=\"x\" Version=\"9.9\" /><ExecutableList><Executable Name=\"game.exe\"/></ExecutableList><TitleId>TEST0001</TitleId></Game>",
        )
        .unwrap();
        // The config is part of the fake game: listed with what it holds now.
        let cfg = fs::read(g.join("MicrosoftGame.Config")).unwrap();
        let text = format!("{text}{} {} MicrosoftGame.Config\n", sha(&cfg), cfg.len());
        let known = parse("TEST0001-9.9", &text).unwrap();
        let cx = Ctx {
            root: &root,
            game_dir: &g,
            lock: &f.lock,
        };
        check_with(
            &cx,
            "game.exe",
            &known,
            "9.9".into(),
            full,
            &AtomicBool::new(false),
            &|_| {},
        )
    }

    #[test]
    fn quick_and_full() {
        let big = vec![7u8; (QUICK_MAX + 1) as usize];
        let f = Fake::new(&[
            ("game.exe", b"exe"),
            ("small.dll", b"dll"),
            ("data/big.rpf", &big),
        ]);
        let (_, g) = f.cx();
        fs::write(g.join("notes.txt"), "mine").unwrap();

        let r = run(&f, false);
        assert_eq!(r.build, "TEST0001 9.9");
        let state = |r: &Report, p: &str| r.files.iter().find(|x| x.path == p).unwrap().state;
        assert_eq!(state(&r, "game.exe"), State::Verified);
        assert_eq!(state(&r, "small.dll"), State::Verified);
        assert_eq!(state(&r, "data/big.rpf"), State::Unchecked);
        assert_eq!(state(&r, "notes.txt"), State::Unlisted);
        assert!(r.signature.is_empty() && !r.needs_ack());

        let r = run(&f, true);
        assert_eq!(state(&r, "data/big.rpf"), State::Verified);
        assert_eq!((r.verified, r.unchecked, r.unlisted), (4, 0, 1));
        // Remembered: the quick check knows it now without hashing it.
        let r = run(&f, false);
        assert_eq!(state(&r, "data/big.rpf"), State::Verified);

        // Changed in place with the same size: its times changed, so the remembered result no longer counts.
        std::thread::sleep(Duration::from_millis(20));
        let mut changed = big.clone();
        changed[5] = 8;
        fs::write(rel_path(&g, "data/big.rpf"), &changed).unwrap();
        let r = run(&f, false);
        assert_eq!(state(&r, "data/big.rpf"), State::Unchecked);
        let r = run(&f, true);
        assert_eq!(state(&r, "data/big.rpf"), State::Different);
        assert!(r.needs_ack());
        // Still different at the next quick check, from what was remembered.
        assert_eq!(state(&run(&f, false), "data/big.rpf"), State::Different);
    }

    #[test]
    fn acknowledged_for_exactly_that_set() {
        let f = Fake::new(&[("game.exe", b"exe"), ("a.dll", b"aaa"), ("b.dll", b"bbb")]);
        let (root, g) = f.cx();
        fs::write(g.join("a.dll"), b"AAA").unwrap();
        let r = run(&f, false);
        assert_eq!(r.different, 1);
        assert!(r.needs_ack());
        assert!(warning(&r).contains("a.dll (different)"));
        let cx = Ctx {
            root: &root,
            game_dir: &g,
            lock: &f.lock,
        };
        acknowledge(&cx, &r.signature).unwrap();
        let again = run(&f, false);
        assert_eq!(again.signature, r.signature);
        assert!(again.acknowledged && !again.needs_ack());

        // The same file changed again: asked again.
        fs::write(g.join("a.dll"), b"ABA").unwrap();
        let r2 = run(&f, false);
        assert!(r2.needs_ack());
        acknowledge(&cx, &r2.signature).unwrap();
        // Another file goes missing: asked again.
        fs::remove_file(g.join("b.dll")).unwrap();
        let r3 = run(&f, false);
        assert_eq!((r3.different, r3.missing), (1, 1));
        assert!(r3.needs_ack());
        assert!(warning(&r3).contains("b.dll (missing)"));
        // Put right: nothing to ask, and the game folder was never written by the check.
        fs::write(g.join("a.dll"), b"aaa").unwrap();
        fs::write(g.join("b.dll"), b"bbb").unwrap();
        let r4 = run(&f, false);
        assert!(r4.signature.is_empty() && !r4.needs_ack());
        let mut names = Vec::new();
        walk(&g, "", &mut names);
        let mut names: Vec<String> = names.into_iter().map(|(p, _)| p).collect();
        names.sort();
        assert_eq!(
            names,
            ["MicrosoftGame.Config", "a.dll", "b.dll", "game.exe"]
        );
        assert!(root.join("data").join(STORE).is_file());
    }

    #[test]
    fn a_differing_file_is_not_forgotten() {
        let big = vec![3u8; (QUICK_MAX + 1) as usize];
        let f = Fake::new(&[("game.exe", b"exe"), ("big.rpf", &big), ("a.dll", b"aaa")]);
        let (root, g) = f.cx();
        let cx = Ctx {
            root: &root,
            game_dir: &g,
            lock: &f.lock,
        };
        #[cfg(windows)]
        assert!(change_time(&g.join("a.dll")).is_some_and(|t| t > 0));
        let state = |r: &Report, p: &str| r.files.iter().find(|x| x.path == p).unwrap().state;
        // A large file found different by the full check, then touched (same content, new times): the quick check
        // does not hash it, and it stays different rather than "not checked yet".
        let mut other = big.clone();
        other[9] = 4;
        fs::write(g.join("big.rpf"), &other).unwrap();
        assert_eq!(state(&run(&f, true), "big.rpf"), State::Different);
        std::thread::sleep(Duration::from_millis(20));
        fs::write(g.join("big.rpf"), &other).unwrap();
        let r = run(&f, false);
        assert_eq!(state(&r, "big.rpf"), State::Different);
        assert!(r.needs_ack());
        // Put right and checked in full: verified again.
        fs::write(g.join("big.rpf"), &big).unwrap();
        let r = run(&f, true);
        assert_eq!(state(&r, "big.rpf"), State::Verified);
        assert!(!r.needs_ack());

        // A file of the wrong size (not hashed) acknowledged, then replaced by other content of that same size:
        // asked again.
        fs::write(g.join("a.dll"), b"AAAA").unwrap();
        let r = run(&f, false);
        assert!(r.needs_ack());
        acknowledge(&cx, &r.signature).unwrap();
        assert!(!run(&f, false).needs_ack());
        std::thread::sleep(Duration::from_millis(20));
        fs::write(g.join("a.dll"), b"BBBB").unwrap();
        assert!(run(&f, false).needs_ack());

        // An acknowledgement that cannot be kept says so (and Play keeps asking).
        let r = run(&f, false);
        fs::remove_dir_all(root.join("data")).unwrap();
        fs::write(root.join("data"), "a file where the folder goes").unwrap();
        assert!(acknowledge(&cx, &r.signature).is_err());
        assert!(run(&f, false).needs_ack());
    }

    #[test]
    fn a_changed_title_id_does_not_turn_the_check_off() {
        let t = TempDir::new("verifytitle").unwrap();
        let g = t.join("game");
        fs::create_dir_all(&g).unwrap();
        fs::write(
            g.join("MicrosoftGame.Config"),
            "<Game><Identity Name=\"x\" Version=\"1.0.2.1\" /><ExecutableList><Executable Name=\"game_scarlett_master.exe\"/></ExecutableList><TitleId>00000000</TitleId></Game>",
        )
        .unwrap();
        fs::write(g.join("game_scarlett_master.exe"), "not the game").unwrap();
        let lock = Mutex::new(());
        let root = t.join("install");
        let cx = Ctx {
            root: &root,
            game_dir: &g,
            lock: &lock,
        };
        let r = check(&cx, false, &AtomicBool::new(false), &|_| {});
        assert_eq!(r.build, "7952987A 1.0.2.1");
        assert!(
            r.needs_ack() && r.missing > 100 && r.different == 2,
            "{} {}",
            r.missing,
            r.different
        );
    }

    #[test]
    fn a_cancelled_check_keeps_what_it_hashed() {
        let big = vec![1u8; (QUICK_MAX + 1) as usize];
        let f = Fake::new(&[("game.exe", b"exe"), ("big.rpf", &big)]);
        let (root, g) = f.cx();
        let _ = run(&f, false);
        let cx = Ctx {
            root: &root,
            game_dir: &g,
            lock: &f.lock,
        };
        let known = parse(
            "TEST0001-9.9",
            &f.known
                .iter()
                .map(|k| format!("{} {} {}\n", k.sha256, k.size, k.path))
                .collect::<String>(),
        )
        .unwrap();
        let r = check_with(
            &cx,
            "game.exe",
            &known,
            "9.9".into(),
            true,
            &AtomicBool::new(true),
            &|_| {},
        );
        assert!(r.cancelled);
        assert_eq!(
            r.files.iter().find(|x| x.path == "big.rpf").unwrap().state,
            State::Unchecked
        );
        assert!(!r.needs_ack());
    }

    #[test]
    fn an_install_in_the_game_folder_is_not_counted() {
        let f = Fake::new(&[("game.exe", b"exe"), ("data/levels.rpf", b"lv")]);
        let (_, g) = f.cx();
        let lock = Mutex::new(());
        let known = parse(
            "TEST0001-9.9",
            &f.known
                .iter()
                .map(|k| format!("{} {} {}\n", k.sha256, k.size, k.path))
                .collect::<String>(),
        )
        .unwrap();
        let unlisted = |root: &Path| {
            let cx = Ctx {
                root,
                game_dir: &g,
                lock: &lock,
            };
            let r = check_with(
                &cx,
                "game.exe",
                &known,
                "9.9".into(),
                false,
                &AtomicBool::new(false),
                &|_| {},
            );
            assert_eq!(r.verified, 2);
            r.files
                .iter()
                .filter(|x| x.state == State::Unlisted)
                .map(|x| x.path.clone())
                .collect::<Vec<_>>()
        };
        fs::write(g.join("extra.dll"), "x").unwrap();
        // An install in a folder of the game folder: its files are not the game's.
        let inner = g.join("ViCity");
        fs::create_dir_all(inner.join("bin")).unwrap();
        fs::write(inner.join("bin").join("jaxe.exe"), "j").unwrap();
        assert_eq!(unlisted(&inner), ["extra.dll"]);
        // The install is the game folder: its own entries, the title's data folder and this check's file.
        fs::create_dir_all(g.join("data").join("test0001").join("saves")).unwrap();
        fs::write(g.join("data").join("test0001").join("saves").join("s"), "s").unwrap();
        fs::write(g.join("jaxe.ps1"), "p").unwrap();
        let v = unlisted(&g);
        assert!(
            !v.iter().any(|p| p == "data/vicity-game-check.json"),
            "{v:?}"
        );
        assert!(
            !v.iter().any(|p| p.starts_with("ViCity")
                || p == "jaxe.ps1"
                || p.starts_with("data/test0001")),
            "{v:?}"
        );
        // From outside, all of them count.
        let other = f.t.join("install");
        let v = unlisted(&other);
        assert!(
            v.iter().any(|p| p == "jaxe.ps1") && v.iter().any(|p| p == "ViCity/bin/jaxe.exe"),
            "{v:?}"
        );
    }

    #[test]
    fn versions() {
        let t = TempDir::new("verifyver").unwrap();
        fs::write(
            t.join("MicrosoftGame.Config"),
            "<Game>\n  <Identity Name=\"A.B\" Publisher=\"CN=x\" Version=\"1.0.2.1\" />\n</Game>",
        )
        .unwrap();
        assert_eq!(read_version(&t.0), "1.0.2.1");
        assert_eq!(read_version(&t.join("none")), "");
    }

    /// The real game folder of this PC, read only (the one jaxe.ini names): a full check, timed. Its results go to
    /// a temporary install.
    #[test]
    #[ignore]
    fn game_folder() {
        let Some(root) = game::find_root() else {
            return;
        };
        let s = crate::launch::Settings::from_entries(
            &crate::settings::load(&root.join("jaxe.ini")).unwrap_or_default(),
        );
        let g = PathBuf::from(s.get("GameDir"));
        println!("install {}, game folder {}", root.display(), g.display());
        let t = TempDir::new("verify-thispc").unwrap();
        let lock = Mutex::new(());
        let cx = Ctx {
            root: &t.0,
            game_dir: &g,
            lock: &lock,
        };
        let t0 = Instant::now();
        let q = check(&cx, false, &AtomicBool::new(false), &|_| {});
        let quick = t0.elapsed();
        let t1 = Instant::now();
        let r = check(&cx, true, &AtomicBool::new(false), &|_| {});
        let fullt = t1.elapsed();
        let t2 = Instant::now();
        let again = check(&cx, false, &AtomicBool::new(false), &|_| {});
        println!(
            "quick {:?} (verified {}, unchecked {}); full {:?}: verified {}, missing {}, different {}, unchecked {}, not listed {}; quick after {:?} (verified {})",
            quick,
            q.verified,
            q.unchecked,
            fullt,
            r.verified,
            r.missing,
            r.different,
            r.unchecked,
            r.unlisted,
            t2.elapsed(),
            again.verified
        );
        for f in r.files.iter().filter(|f| f.state != State::Verified) {
            println!("  {:?} {} ({} bytes)", f.state, f.path, f.size);
        }
    }
}
