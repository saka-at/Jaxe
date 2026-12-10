//! Pipelines the host driver's compiler faulted or hung on, kept between
//! runs: each is skipped by the runs that follow (said in the log, as the
//! other pipelines left out are) until the translator or the driver
//! changes, and then tried again.
//!
//! - The list is `compile-quarantine.txt` beside the pipeline blobs, one
//!   line a pipeline: `<key> fp=<fingerprint> <why>`, the key first
//!   (`super::make::key_of`, 32 hex digits). The fingerprint
//!   ([`fingerprint_of`], 16 hex digits) is of what our translator is
//!   (`crate::shader_cache::build`: its sources, its settings and the
//!   switches a translation reads), the driver's version and the card's PCI
//!   ids: a line of another fingerprint counts for nothing.
//! - What records a pipeline: a fault of the driver's compiler caught by the
//!   compiler guard (`super::blobs`, `VICITY_COMPILER_GUARD`), and a compile
//!   given up on for its time (`super::hang`).
//! - Each line is appended whole in one write, with a line break before and
//!   after it: writers in several processes (a run and the launcher's
//!   precompile) only add lines, and a line cut short by a crash stands on
//!   a line of its own. A line that is not whole (a short key or
//!   fingerprint) or not ours is passed over; so is a file that is not
//!   text.
//! - `VICITY_COMPILE_QUARANTINE`: `on` (the default) skips a pipeline after
//!   one fault or hang; a number `n` (2 to 9), after `n` runs that each
//!   recorded one (the faults seen depend on load; a run records a
//!   pipeline once); `off` (or `0`) neither reads nor writes the list.
//!
//! Ported from two forks of this layer (GPL-3.0-or-later): the list of
//! pipelines the compiler crashed or hung on, by translator and driver, and
//! its line format.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The list's file, in the pipelines folder (`super::blobs::dir`).
pub(crate) const FILE: &str = "compile-quarantine.txt";

/// The most a reason on a line holds.
const WHY_MAX: usize = 400;

/// After how many runs that recorded a pipeline it is skipped
/// (`VICITY_COMPILE_QUARANTINE`), or `None`: the list is off.
fn parse_after(value: Option<&str>) -> Option<u32> {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("" | "on" | "1" | "true") => Some(1),
        Some("off" | "0" | "false") => None,
        Some(n) => match n.parse::<u32>() {
            Ok(n) => Some(n.clamp(1, 9)),
            Err(_) => Some(1),
        },
    }
}

fn after() -> Option<u32> {
    static AFTER: OnceLock<Option<u32>> = OnceLock::new();
    *AFTER.get_or_init(|| parse_after(std::env::var("VICITY_COMPILE_QUARANTINE").ok().as_deref()))
}

/// What a line holds against: our translator (`translator`, its build's
/// hash), the driver's version (0: not told) and the card's PCI vendor and
/// device ids, as 16 hex digits.
pub(crate) fn fingerprint_of(translator: &[u8], driver: i64, ids: (u32, u32)) -> String {
    let mut h = blake3::Hasher::new();
    // The text from before the rename to ViCity, kept: the quarantine lines an earlier build wrote stay valid.
    h.update(b"jaxe compile quarantine 1");
    h.update(&(translator.len() as u64).to_le_bytes());
    h.update(translator);
    h.update(&driver.to_le_bytes());
    h.update(&ids.0.to_le_bytes());
    h.update(&ids.1.to_le_bytes());
    h.finalize().to_hex()[..16].to_owned()
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A line for `key` under `fingerprint`, as it is written: a line break
/// before and after it (a line cut short before it stays on its own), the
/// reason on one line and at most [`WHY_MAX`] long.
fn line(key: &str, fingerprint: &str, why: &str) -> String {
    let why: String = why
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(WHY_MAX)
        .collect();
    format!("\n{key} fp={fingerprint} {}\n", why.trim())
}

/// The runs that recorded each pipeline under `fingerprint` in `text` (the
/// list's file): lines of a whole 32-digit key and a whole `fp=` of 16
/// digits; any other line is passed over.
fn parse(text: &str, fingerprint: &str) -> HashMap<String, u32> {
    let mut runs = HashMap::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let (Some(key), Some(fp)) = (words.next(), words.next()) else {
            continue;
        };
        let Some(fp) = fp.strip_prefix("fp=") else {
            continue;
        };
        if is_hex(key, 32) && is_hex(fp, 16) && fp.eq_ignore_ascii_case(fingerprint) {
            *runs.entry(key.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }
    runs
}

/// Appends `line` (one [`line`]) to the list at `path`, in one write.
fn append(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())
}

/// The list as this run knows it.
struct List {
    path: Option<PathBuf>,
    fingerprint: String,
    after: u32,
    /// Runs that recorded each pipeline, from the file.
    runs: HashMap<String, u32>,
    /// Pipelines this run recorded.
    recorded: HashSet<String>,
}

impl List {
    fn load(path: Option<PathBuf>, fingerprint: String, after: u32) -> List {
        // As bytes: a file damaged into what is not UTF-8 keeps its whole lines.
        let text = path
            .as_deref()
            .and_then(|p| std::fs::read(p).ok())
            .unwrap_or_default();
        let runs = parse(&String::from_utf8_lossy(&text), &fingerprint);
        List {
            path,
            fingerprint,
            after,
            runs,
            recorded: HashSet::new(),
        }
    }

    fn skipped(&self, key: &str) -> bool {
        self.runs.get(key).is_some_and(|&n| n >= self.after)
    }

    /// Records `key` once a run; whether it was new to this run, and what
    /// writing it said.
    fn record(&mut self, key: &str, why: &str) -> (bool, std::io::Result<()>) {
        if !self.recorded.insert(key.to_owned()) {
            return (false, Ok(()));
        }
        let written = match &self.path {
            Some(path) => append(path, &line(key, &self.fingerprint, why)),
            None => Ok(()),
        };
        (true, written)
    }
}

static LIST: Mutex<Option<Option<List>>> = Mutex::new(None);

/// `f` with the list, read on first use (`None`: off).
fn with<R>(f: impl FnOnce(Option<&mut List>) -> R) -> R {
    let mut list = LIST.lock().unwrap_or_else(|e| e.into_inner());
    let list = list.get_or_insert_with(|| {
        let after = after()?;
        let host = crate::host::host();
        let fingerprint = fingerprint_of(
            crate::shader_cache::build(),
            host.and_then(|h| h.driver_version()).unwrap_or(0),
            host.and_then(|h| h.adapter_ids()).unwrap_or((0, 0)),
        );
        let path = super::blobs::dir().map(|d| d.join(FILE));
        let list = List::load(path, fingerprint, after);
        let skipped = list.runs.values().filter(|&&n| n >= after).count();
        tracing::info!(
            skipped,
            recorded_once = list.runs.len() - skipped,
            runs_to_skip = after,
            fingerprint = %list.fingerprint,
            "pipelines: the driver's compiler faulted or hung on these in earlier runs with this translator and \
             driver, they are skipped ({FILE}; VICITY_COMPILE_QUARANTINE=off tries them)"
        );
        Some(list)
    });
    f(list.as_mut())
}

/// Whether the pipeline with `key` is skipped for being on the list.
pub(crate) fn skipped(key: &str) -> bool {
    with(|list| list.is_some_and(|l| l.skipped(key)))
}

/// Puts the pipeline with `key` on the list: the driver's compiler faulted
/// or hung on it (`why`, with its shaders).
pub(crate) fn record(key: &str, why: &str) {
    with(|list| {
        let Some(list) = list else { return };
        let (new, written) = list.record(key, why);
        if !new {
            return;
        }
        match written {
            Ok(()) => tracing::warn!(
                pipeline = key,
                why,
                "pipelines: put in quarantine, skipped by later runs until the translator or the driver changes \
                 ({FILE}; VICITY_COMPILE_QUARANTINE=off tries it)"
            ),
            Err(e) => {
                tracing::warn!(pipeline = key, error = %e, "pipelines: the quarantine list is not written")
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0123456789abcdef0123456789abcdef";
    const B: &str = "fedcba9876543210fedcba9876543210";

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vicity-quarantine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("pipelines").join(FILE)
    }

    #[test]
    fn the_switch_reads_on_off_and_a_count() {
        assert_eq!(parse_after(None), Some(1));
        assert_eq!(parse_after(Some(" on ")), Some(1));
        assert_eq!(parse_after(Some("1")), Some(1));
        assert_eq!(parse_after(Some("off")), None);
        assert_eq!(parse_after(Some("0 ")), None);
        assert_eq!(parse_after(Some("2")), Some(2));
        assert_eq!(parse_after(Some("50")), Some(9));
        assert_eq!(parse_after(Some("junk")), Some(1));
    }

    #[test]
    fn a_line_holds_against_its_translator_driver_and_card() {
        let fp = fingerprint_of(b"translator", 0x1f_0000_0001, (0x1002, 0x7550));
        assert!(is_hex(&fp, 16));
        assert_eq!(
            fp,
            fingerprint_of(b"translator", 0x1f_0000_0001, (0x1002, 0x7550))
        );
        for other in [
            fingerprint_of(b"translator 2", 0x1f_0000_0001, (0x1002, 0x7550)),
            fingerprint_of(b"translator", 0x1f_0000_0002, (0x1002, 0x7550)),
            fingerprint_of(b"translator", 0x1f_0000_0001, (0x1002, 0x7590)),
        ] {
            assert_ne!(fp, other);
            let text = line(A, &fp, "faulted");
            assert_eq!(parse(&text, &fp).get(A), Some(&1));
            assert!(parse(&text, &other).is_empty());
        }
    }

    #[test]
    fn each_run_counts_and_skips_at_its_count() {
        let fp = "00112233aabbccdd";
        let text = [
            line(A, fp, "hung"),
            line(A, fp, "faulted"),
            line(B, fp, "hung"),
        ]
        .concat();
        let runs = parse(&text, fp);
        assert_eq!(runs.get(A), Some(&2));
        assert_eq!(runs.get(B), Some(&1));
        let once = List {
            path: None,
            fingerprint: fp.into(),
            after: 1,
            runs: runs.clone(),
            recorded: HashSet::new(),
        };
        assert!(once.skipped(A) && once.skipped(B));
        let twice = List {
            path: None,
            fingerprint: fp.into(),
            after: 2,
            runs,
            recorded: HashSet::new(),
        };
        assert!(twice.skipped(A) && !twice.skipped(B));
        assert!(!twice.skipped("ffffffffffffffffffffffffffffffff"));
    }

    #[test]
    fn damaged_lines_are_passed_over() {
        let fp = "00112233aabbccdd";
        let whole = line(A, fp, "faulted at amdxc64.dll+0x861b9f");
        let text = format!(
            "garbage\n\n# a note\n{short_key} fp={fp} cut\n{A} fp={short_fp}\n{A} {fp}\n{A}\n{B} fp=00112233aabbccdg x\n{cut}{whole}",
            short_key = &A[..31],
            short_fp = &fp[..15],
            cut = &line(B, fp, "faulted")[..20],
        );
        let runs = parse(&text, fp);
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs.get(A), Some(&1));
        // Bytes that are not UTF-8 cost only their own line.
        let path = temp("damaged");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut bytes = vec![0xff, 0xfe, 0x00, b'\n'];
        bytes.extend_from_slice(whole.as_bytes());
        bytes.extend_from_slice(&[0xc3, 0x28]);
        std::fs::write(&path, bytes).unwrap();
        let list = List::load(Some(path.clone()), fp.into(), 1);
        assert!(list.skipped(A));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn a_reason_stays_on_its_line() {
        let fp = "00112233aabbccdd";
        let text = line(
            A,
            fp,
            &format!("two\nlines\r and a tab\t{}", "x".repeat(1000)),
        );
        assert_eq!(text.matches('\n').count(), 2);
        assert!(text.len() < WHY_MAX + 80);
        assert_eq!(parse(&text, fp).get(A), Some(&1));
    }

    #[test]
    fn a_run_records_a_pipeline_once_and_the_next_skips_it() {
        let path = temp("record");
        let fp = "00112233aabbccdd";
        let mut list = List::load(Some(path.clone()), fp.into(), 1);
        assert!(!list.skipped(A));
        assert!(list.record(A, "hung for 120 s").0);
        assert!(!list.record(A, "faulted").0);
        // Not skipped in the run that recorded it (it is given up on there),
        // skipped by the next.
        assert!(!list.skipped(A));
        assert!(List::load(Some(path.clone()), fp.into(), 1).skipped(A));
        assert!(!List::load(Some(path.clone()), "ffffffffffffffff".into(), 1).skipped(A));
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn writers_at_once_lose_and_mix_no_line() {
        let path = temp("writers");
        let fp = "00112233aabbccdd";
        const WRITERS: usize = 8;
        const EACH: usize = 200;
        let keys: Vec<Vec<String>> = (0..WRITERS)
            .map(|w| {
                (0..EACH)
                    .map(|i| format!("{:032x}", (w * EACH + i) as u128 * 0x9e37_79b9_7f4a_7c15))
                    .collect()
            })
            .collect();
        std::thread::scope(|s| {
            for keys in &keys {
                let path = &path;
                s.spawn(move || {
                    // A list of its own, as each process has.
                    let mut list = List::load(Some(path.clone()), fp.into(), 1);
                    for key in keys {
                        let (new, written) = list.record(
                            key,
                            "hung for 120 s, with a reason long enough to span writes",
                        );
                        assert!(new);
                        written.unwrap();
                    }
                });
            }
        });
        let text = std::fs::read_to_string(&path).unwrap();
        let runs = parse(&text, fp);
        assert_eq!(runs.len(), WRITERS * EACH);
        assert!(runs.values().all(|&n| n == 1));
        // Every line that is not empty is whole.
        assert_eq!(
            text.lines().filter(|l| !l.is_empty()).count(),
            WRITERS * EACH
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
