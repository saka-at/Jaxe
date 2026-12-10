//! PC setup: read-only checks of what the game needs from Windows and the
//! card, each with a plain result and what to do about it. A fix is offered
//! only where it is safe and can be undone; the one that needs administrator
//! rights (the pagefile) lists exactly what it changes, and the window asks
//! before Windows' administrator prompt comes. The rest is advice with a link
//! to the Windows setting (or Microsoft's page) that changes it.
//!
//! Ported from a GPL-3.0-or-later project (its launcher's PC Setup page) and
//! the pagefile helper of another GPL-3.0-or-later project, re-implemented.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::fetch::R;
use crate::hardware::Hardware;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ok,
    Warn,
    Bad,
    Info,
}

/// A link under a check: a Windows setting, Microsoft's page, a folder (`open:<folder>`, the window's own).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Link {
    pub id: &'static str,
    pub label: &'static str,
}

/// A fix the window can apply, with exactly what it changes.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fix {
    pub label: &'static str,
    pub changes: Vec<String>,
    /// Windows asks for administrator rights.
    pub admin: bool,
    /// Takes effect after Windows restarts.
    pub restart: bool,
    pub undo: String,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub status: Status,
    pub detail: String,
    pub advice: Option<String>,
    pub links: Vec<Link>,
    pub fix: Option<Fix>,
}

impl Check {
    fn new(
        id: &'static str,
        title: &'static str,
        status: Status,
        detail: impl Into<String>,
    ) -> Self {
        Check {
            id,
            title,
            status,
            detail: detail.into(),
            advice: None,
            links: Vec::new(),
            fix: None,
        }
    }
    fn advice(mut self, a: impl Into<String>) -> Self {
        self.advice = Some(a.into());
        self
    }
    fn link(mut self, id: &'static str, label: &'static str) -> Self {
        self.links.push(Link { id, label });
        self
    }
}

const GB: u64 = 1 << 30;

fn gb(bytes: u64) -> String {
    let g = bytes as f64 / GB as f64;
    if g >= 10.0 {
        format!("{g:.0} GB")
    } else {
        format!("{g:.1} GB")
    }
}

// ---------- graphics driver ----------

/// NVIDIA's version from the driver's file version `a.b.c.d`: the last digit of `c` and the four of `d`
/// (32.0.15.7216 is 572.16).
pub fn nvidia_version(driver: &str) -> Option<(u32, u32)> {
    let p: Vec<u32> = driver
        .trim()
        .split('.')
        .map(|x| x.parse().ok())
        .collect::<Option<_>>()?;
    let [_, _, c, d] = p[..] else { return None };
    if d > 9999 {
        return None;
    }
    let n = (c % 10) * 10000 + d;
    Some((n / 100, n % 100))
}

/// AMD Software's version (`RadeonSoftwareVersion`, e.g. 25.10.1) as three numbers.
pub fn amd_version(v: &str) -> Option<[u32; 3]> {
    let mut out = [0u32; 3];
    let mut n = 0;
    for part in v.trim().split('.') {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() || n == 3 {
            break;
        }
        out[n] = digits.parse().ok()?;
        n += 1;
    }
    (n >= 2).then_some(out)
}

/// The oldest NVIDIA driver the checks are happy with: the one DLSS 4 came with (the launcher fetches DLSS 310).
const MIN_NVIDIA: (u32, u32) = (572, 16);
/// The oldest AMD Software: the first of 2024 (Anti-Lag 2 needs a driver of 2024 or newer).
const MIN_AMD: [u32; 3] = [24, 1, 1];
/// RX 9000 (RDNA 4) cards: the first driver for them, with FSR 4.
const MIN_AMD_RDNA4: [u32; 3] = [25, 3, 1];

/// The card's driver as its registry key gives it.
#[derive(Default, Clone, Debug)]
pub struct Driver {
    pub version: String,
    pub date: String,
    /// AMD Software's own version (AMD only).
    pub radeon: String,
}

pub fn check_driver(hw: &Hardware, d: Option<&Driver>) -> Check {
    let title = "Graphics driver";
    let Some(d) = d.filter(|d| !d.version.is_empty()) else {
        return Check::new(
            "driver",
            title,
            Status::Info,
            format!("The driver of {} could not be read.", or_card(hw)),
        );
    };
    let date = if d.date.is_empty() {
        String::new()
    } else {
        format!(", dated {}", d.date)
    };
    match hw.vendor.as_str() {
        "NVIDIA" => {
            let Some((ma, mi)) = nvidia_version(&d.version) else {
                return Check::new(
                    "driver",
                    title,
                    Status::Info,
                    format!("{}: driver {}{date}.", hw.gpu, d.version),
                );
            };
            let detail = format!("{}: driver {ma}.{mi:02}{date}.", hw.gpu);
            if (ma, mi) >= MIN_NVIDIA {
                Check::new("driver", title, Status::Ok, detail)
            } else {
                Check::new("driver", title, Status::Warn, detail)
                    .advice(format!(
                        "Older than {}.{:02}, the driver DLSS 4 came with. Install the newest Game Ready driver.",
                        MIN_NVIDIA.0, MIN_NVIDIA.1
                    ))
                    .link("nvidia-driver", "NVIDIA drivers")
            }
        }
        "AMD" => {
            let min = if hw.family == "RDNA4" {
                MIN_AMD_RDNA4
            } else {
                MIN_AMD
            };
            let Some(v) = amd_version(&d.radeon) else {
                return Check::new(
                    "driver",
                    title,
                    Status::Info,
                    format!(
                        "{}: driver {}{date} (AMD Software's version could not be read).",
                        hw.gpu, d.version
                    ),
                )
                .link("amd-driver", "AMD drivers");
            };
            let detail = format!("{}: AMD Software {}{date}.", hw.gpu, d.radeon.trim());
            if v >= min {
                Check::new("driver", title, Status::Ok, detail)
            } else {
                let why = if hw.family == "RDNA4" {
                    "the first driver for RX 9000 cards (FSR 4)"
                } else {
                    "the first of 2024 (Anti-Lag 2 and the game's newer graphics paths need a 2024 driver or newer)"
                };
                Check::new("driver", title, Status::Warn, detail)
                    .advice(format!(
                        "Older than {}.{}.{}, {why}. Install the newest AMD Software: Adrenalin Edition.",
                        min[0], min[1], min[2]
                    ))
                    .link("amd-driver", "AMD drivers")
            }
        }
        _ => Check::new(
            "driver",
            title,
            Status::Info,
            format!("{}: driver {}{date}.", or_card(hw), d.version),
        ),
    }
}

fn or_card(hw: &Hardware) -> &str {
    if hw.gpu.is_empty() {
        "the graphics card"
    } else {
        &hw.gpu
    }
}

// ---------- Windows settings ----------

/// Hardware-accelerated GPU scheduling (`HwSchMode`: 2 on, 1 off, none: Windows' default for the card).
pub fn check_hags(mode: Option<u32>, hw: &Hardware) -> Check {
    let title = "Hardware-accelerated GPU scheduling";
    let c = match mode {
        Some(2) => return Check::new("hags", title, Status::Ok, "On."),
        Some(1) if hw.rtx => Check::new(
            "hags",
            title,
            Status::Warn,
            "Off. DLSS frame generation needs it.",
        ),
        Some(1) => Check::new(
            "hags",
            title,
            Status::Info,
            "Off. The game runs without it; DLSS frame generation (GeForce RTX) needs it.",
        ),
        _ => Check::new(
            "hags",
            title,
            Status::Info,
            "Not set: Windows' default for this card. Settings shows whether it is on.",
        ),
    };
    c.advice("Turn it on under Settings › System › Display › Graphics › Advanced graphics settings, then restart Windows.")
        .link("graphics", "Open graphics settings")
}

/// Windows Game Mode (`AutoGameModeEnabled` under the user's GameBar key; none means on, Windows' default).
pub fn check_game_mode(auto: Option<u32>) -> Check {
    let title = "Windows Game Mode";
    match auto {
        Some(0) => Check::new(
            "gamemode",
            title,
            Status::Warn,
            "Off: while you play, Windows gives updates and background apps the same room as the game.",
        )
        .advice("Turn Game Mode on under Settings › Gaming › Game Mode.")
        .link("gamemode", "Open Game Mode settings"),
        _ => Check::new("gamemode", title, Status::Ok, "On.").link("gamemode", "Open Game Mode settings"),
    }
}

/// How the pagefile is set (`PagingFiles` under Memory Management).
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Paging {
    /// No pagefile.
    Off,
    /// Windows sizes it (on every drive, or on one: `?:\pagefile.sys`, `C:\pagefile.sys 0 0`, a name alone).
    Managed,
    /// Fixed sizes: the sum of their maxima in MB.
    Custom(u64),
}

pub fn parse_paging(entries: &[String]) -> Paging {
    let mut max_total = 0u64;
    let mut any = false;
    for e in entries {
        let e = e.trim();
        if e.is_empty() {
            continue;
        }
        any = true;
        if e.starts_with("?:") {
            return Paging::Managed;
        }
        let nums: Vec<u64> = e
            .split_whitespace()
            .skip(1)
            .filter_map(|p| p.parse().ok())
            .collect();
        match nums[..] {
            [init, max] if init == 0 && max == 0 => return Paging::Managed,
            [init, max] => max_total += max.max(init),
            _ => return Paging::Managed,
        }
    }
    if any {
        Paging::Custom(max_total)
    } else {
        Paging::Off
    }
}

/// A pagefile whose maximum is below this many MB is small for the game (32,000 typed by hand passes).
const MIN_PAGEFILE_MB: u64 = 32_000;

/// The pagefile against the PC's memory. `ram` and `limit` (the commit limit: memory plus pagefile now) in bytes.
pub fn check_pagefile(p: Option<&Paging>, entries: &[String], ram: u64, limit: u64) -> Check {
    let title = "Pagefile (virtual memory)";
    let now = if limit > ram {
        format!(
            " Now {} of pagefile with {} of RAM: {} in all.",
            gb(limit - ram),
            gb(ram),
            gb(limit)
        )
    } else {
        String::new()
    };
    let why = "The game reserves (commits) far more memory than it uses. When RAM and pagefile together run out, \
               it ends with an out-of-memory crash even with RAM free.";
    let c = match p {
        None => {
            return Check::new(
                "pagefile",
                title,
                Status::Info,
                "The pagefile's setting could not be read.",
            );
        }
        Some(Paging::Managed) => {
            return Check::new(
                "pagefile",
                title,
                Status::Ok,
                format!("System managed: Windows grows it as the game needs.{now}"),
            )
            .link("virtualmemory", "Open virtual memory settings");
        }
        Some(Paging::Custom(mb)) if *mb >= MIN_PAGEFILE_MB => {
            return Check::new(
                "pagefile",
                title,
                Status::Ok,
                format!("Fixed, up to {} GB.{now}", mb / 1024),
            )
            .link("virtualmemory", "Open virtual memory settings");
        }
        Some(Paging::Custom(mb)) => Check::new(
            "pagefile",
            title,
            Status::Warn,
            format!("Fixed, up to {:.1} GB.{now} {why}", *mb as f64 / 1024.0),
        ),
        Some(Paging::Off) => Check::new("pagefile", title, Status::Bad, format!("Off.{now} {why}")),
    };
    let set_now = if entries.is_empty() {
        "no pagefile".to_owned()
    } else {
        entries
            .iter()
            .map(|e| e.trim())
            .collect::<Vec<_>>()
            .join("; ")
    };
    Check {
        fix: Some(Fix {
            label: "Let Windows manage it",
            changes: vec![
                "Turns on \"Automatically manage paging file size for all drives\" (System Properties › Advanced › \
                 Performance › Virtual memory)."
                    .to_owned(),
                format!(
                    "Replaces the setting now ({set_now}). It is written to logs\\pagefile-before-<time>.txt in the \
                     install first."
                ),
            ],
            admin: true,
            restart: true,
            undo: "In the same Virtual memory window: turn the automatic option off and enter the sizes again."
                .to_owned(),
        }),
        ..c
    }
    .advice("Let Windows manage the pagefile, or give it at least 32 GB (Initial and Maximum size), then restart Windows.")
    .link("virtualmemory", "Open virtual memory settings")
}

/// Free space on the shader cache's drive.
pub fn check_disk(free: Option<u64>, cache: &Path) -> Check {
    let title = "Free space for the shader cache";
    let Some(free) = free else {
        return Check::new(
            "disk",
            title,
            Status::Info,
            format!("The free space at {} could not be read.", cache.display()),
        );
    };
    let detail = format!("{} free on the drive of {}.", gb(free), cache.display());
    let c = if free < 5 * GB {
        Check::new("disk", title, Status::Bad, detail)
    } else if free < 20 * GB {
        Check::new("disk", title, Status::Warn, detail)
    } else {
        return Check::new("disk", title, Status::Ok, detail).link("open:cache", "Open the cache");
    };
    c.advice(
        "Keep 20 GB or more free there: the compiled shaders grow with each driver and game update, and a \
         system-managed pagefile needs room to grow. Tools › Shader cache folder can move the cache to another drive.",
    )
    .link("storage", "Open storage settings")
    .link("open:cache", "Open the cache")
}

/// Windows' timeout for a card that stops answering (TDR): `TdrLevel` (0 off, default 3), `TdrDelay` (seconds,
/// default 2), `TdrDdiDelay` (default 5).
pub fn check_tdr(level: Option<u32>, delay: Option<u32>, ddi: Option<u32>) -> Check {
    let title = "GPU timeout (TDR)";
    let shown = |v: Option<u32>, d: u32| v.map_or(format!("{d} s (default)"), |v| format!("{v} s"));
    let values = format!(
        "TdrDelay {}, TdrDdiDelay {}.",
        shown(delay, 2),
        shown(ddi, 5)
    );
    let docs = "These are registry values that need administrator rights and a restart; the launcher only reads them. \
                Microsoft's page explains each.";
    if level == Some(0) {
        return Check::new(
            "tdr",
            title,
            Status::Warn,
            format!("Detection is off (TdrLevel 0): a card that hangs freezes the PC instead of being reset. {values}"),
        )
        .advice(format!("Remove TdrLevel to go back to Windows' default. {docs}"))
        .link("tdr", "Microsoft: TDR registry keys");
    }
    if delay.is_some_and(|d| d < 2) {
        return Check::new(
            "tdr",
            title,
            Status::Warn,
            format!("{values} A delay below Windows' 2 seconds can end long GPU work as a hang (\"device removed\")."),
        )
        .advice(format!("Remove TdrDelay (or set it to 2 or more). {docs}"))
        .link("tdr", "Microsoft: TDR registry keys");
    }
    let detail = if level.is_none() && delay.is_none() && ddi.is_none() {
        "Windows' defaults (a card that does not answer for 2 seconds is reset).".to_owned()
    } else {
        values
    };
    Check::new("tdr", title, Status::Ok, detail).link("tdr", "Microsoft: TDR registry keys")
}

/// Paths over 260 characters, for programs that do not opt in, need `LongPathsEnabled`. `longest` is the longest
/// path found in the game and install folders.
pub fn check_long_paths(enabled: Option<u32>, longest: Option<(usize, String)>) -> Check {
    let title = "Long paths";
    if enabled == Some(1) {
        return Check::new(
            "longpaths",
            title,
            Status::Ok,
            "Long paths are on (LongPathsEnabled).",
        );
    }
    match longest {
        Some((n, p)) if n >= 240 => Check::new(
            "longpaths",
            title,
            Status::Warn,
            format!("A path in the game or install folders is {n} characters long ({p}); Windows' limit is 260 unless long paths are on."),
        )
        .advice("Move the game or the install to a shorter folder (for example D:\\Games), or turn long paths on (administrator, see Microsoft's page).")
        .link("longpaths", "Microsoft: long paths"),
        Some((n, _)) => Check::new(
            "longpaths",
            title,
            Status::Ok,
            format!("The longest path in the game and install folders is {n} characters (Windows' limit: 260)."),
        ),
        None => Check::new("longpaths", title, Status::Info, "The game folder is not picked yet."),
    }
}

/// Microsoft Defender's Controlled folder access (1 on, 2 audit only) and the game's folders inside the folders it
/// protects.
pub fn check_cfa(state: Option<u32>, inside: &[(String, String)]) -> Check {
    let title = "Controlled folder access";
    match state {
        Some(1) if !inside.is_empty() => {
            let list = inside
                .iter()
                .map(|(what, f)| format!("{what} is in {f}"))
                .collect::<Vec<_>>()
                .join("; ");
            Check::new(
                "cfa",
                title,
                Status::Warn,
                format!("On, and {list}: Windows can stop jaxe.exe from writing saves, settings and logs there."),
            )
            .advice("Allow bin\\jaxe.exe through Controlled folder access (Ransomware protection › Allow an app), or move the install out of that folder.")
            .link("defender", "Open ransomware protection")
        }
        Some(1) => Check::new(
            "cfa",
            title,
            Status::Ok,
            "On; the game and install folders are outside the folders it protects.",
        ),
        Some(2) => Check::new(
            "cfa",
            title,
            Status::Info,
            "Audit only: it logs writes, it blocks none.",
        ),
        Some(_) | None => Check::new("cfa", title, Status::Ok, "Off."),
    }
}

/// Whether `path` is `dir` or inside it (Windows' paths: case ignored).
pub fn inside(path: &Path, dir: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let (p, d) = (norm(path), norm(dir));
    !d.is_empty() && (p == d || p.starts_with(&format!("{d}\\")))
}

/// The longest path under `dirs` (at most `budget` entries looked at in all).
pub fn longest_path(dirs: &[&Path], budget: usize) -> Option<(usize, String)> {
    let mut best: Option<(usize, String)> = None;
    let mut left = budget;
    let mut stack: Vec<PathBuf> = dirs
        .iter()
        .filter(|d| d.is_dir())
        .map(|d| d.to_path_buf())
        .collect();
    if stack.is_empty() {
        return None;
    }
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if left == 0 {
                return best;
            }
            left -= 1;
            let p = e.path();
            let s = p.to_string_lossy().into_owned();
            let n = s.encode_utf16().count();
            if best.as_ref().is_none_or(|b| n > b.0) {
                best = Some((n, s));
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(p);
            }
        }
    }
    best
}

// ---------- reading Windows ----------

#[cfg(windows)]
mod win {
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_MULTI_SZ,
        RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows::core::HSTRING;

    pub const HKLM: HKEY = HKEY_LOCAL_MACHINE;
    pub const HKCU: HKEY = HKEY_CURRENT_USER;

    pub fn dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
        let mut v = 0u32;
        let mut size = 4u32;
        // SAFETY: a DWORD out value and its size.
        let r = unsafe {
            RegGetValueW(
                root,
                &HSTRING::from(key),
                &HSTRING::from(name),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut v).cast()),
                Some(&mut size),
            )
        };
        r.is_ok().then_some(v)
    }

    fn raw(
        root: HKEY,
        key: &str,
        name: &str,
        flags: windows::Win32::System::Registry::REG_ROUTINE_FLAGS,
    ) -> Option<Vec<u16>> {
        let (k, n) = (HSTRING::from(key), HSTRING::from(name));
        let mut size = 0u32;
        // SAFETY: the size asked first, then a buffer of that size.
        unsafe {
            if RegGetValueW(root, &k, &n, flags, None, None, Some(&mut size)).is_err() || size < 2 {
                return None;
            }
            let mut buf = vec![0u16; size as usize / 2 + 1];
            let mut got = (buf.len() * 2) as u32;
            if RegGetValueW(
                root,
                &k,
                &n,
                flags,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut got),
            )
            .is_err()
            {
                return None;
            }
            buf.truncate(got as usize / 2);
            Some(buf)
        }
    }

    pub fn string(root: HKEY, key: &str, name: &str) -> Option<String> {
        let b = raw(root, key, name, RRF_RT_REG_SZ)?;
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        Some(String::from_utf16_lossy(&b[..end]).trim().to_owned())
    }

    pub fn multi(root: HKEY, key: &str, name: &str) -> Option<Vec<String>> {
        let b = raw(root, key, name, RRF_RT_REG_MULTI_SZ)?;
        Some(
            b.split(|&c| c == 0)
                .filter(|s| !s.is_empty())
                .map(String::from_utf16_lossy)
                .collect(),
        )
    }

    /// A known folder's path (Documents, Desktop, ...).
    pub fn known(id: &windows::core::GUID) -> Option<std::path::PathBuf> {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
        // SAFETY: the returned string is copied, then freed as the call requires.
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s.map(Into::into)
        }
    }
}

const MEMORY_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
const GRAPHICS_KEY: &str = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
const DISPLAY_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
const CFA_KEY: &str =
    r"SOFTWARE\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access";
const CFA_POLICY: &str = r"SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access";

/// The pagefile's entries as Windows keeps them.
#[cfg(windows)]
pub fn paging_entries() -> Option<Vec<String>> {
    win::multi(win::HKLM, MEMORY_KEY, "PagingFiles")
}

#[cfg(not(windows))]
pub fn paging_entries() -> Option<Vec<String>> {
    None
}

/// The driver key of the card named `gpu` (the display class's subkey whose DriverDesc is its name, as `jaxe.ps1`
/// finds the card's memory).
#[cfg(windows)]
fn driver(gpu: &str) -> Option<Driver> {
    (0..64).find_map(|i| {
        let key = format!("{DISPLAY_CLASS}\\{i:04}");
        let desc = win::string(win::HKLM, &key, "DriverDesc")?;
        if !desc.eq_ignore_ascii_case(gpu.trim()) {
            return None;
        }
        Some(Driver {
            version: win::string(win::HKLM, &key, "DriverVersion").unwrap_or_default(),
            date: win::string(win::HKLM, &key, "DriverDate").unwrap_or_default(),
            radeon: win::string(win::HKLM, &key, "RadeonSoftwareVersion").unwrap_or_default(),
        })
    })
}

/// RAM and the commit limit (RAM plus pagefile now), in bytes.
#[cfg(windows)]
fn memory() -> (u64, u64) {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct with its size set.
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
        (m.ullTotalPhys, m.ullTotalPageFile)
    } else {
        (0, 0)
    }
}

/// What the checks look at besides the PC: the folders.
pub struct Input<'a> {
    pub hw: &'a Hardware,
    pub root: &'a Path,
    pub game_dir: Option<PathBuf>,
    pub cache_dir: PathBuf,
}

/// Every check, in the page's order.
#[cfg(windows)]
pub fn run(inp: &Input) -> Vec<Check> {
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Favorites, FOLDERID_Music,
        FOLDERID_Pictures, FOLDERID_Videos,
    };
    let hw = inp.hw;
    let mut out = vec![check_driver(hw, driver(&hw.gpu).as_ref())];
    out.push(check_hags(
        win::dword(win::HKLM, GRAPHICS_KEY, "HwSchMode"),
        hw,
    ));
    out.push(check_game_mode(win::dword(
        win::HKCU,
        r"Software\Microsoft\GameBar",
        "AutoGameModeEnabled",
    )));
    let entries = paging_entries();
    let (ram, limit) = memory();
    out.push(check_pagefile(
        entries.as_ref().map(|e| parse_paging(e)).as_ref(),
        entries.as_deref().unwrap_or_default(),
        ram,
        limit,
    ));
    out.push(check_disk(
        crate::update::free_bytes(&inp.cache_dir),
        &inp.cache_dir,
    ));
    out.push(check_tdr(
        win::dword(win::HKLM, GRAPHICS_KEY, "TdrLevel"),
        win::dword(win::HKLM, GRAPHICS_KEY, "TdrDelay"),
        win::dword(win::HKLM, GRAPHICS_KEY, "TdrDdiDelay"),
    ));
    let longest = inp
        .game_dir
        .as_ref()
        .and_then(|g| longest_path(&[g.as_path(), inp.root], 200_000));
    out.push(check_long_paths(
        win::dword(
            win::HKLM,
            r"SYSTEM\CurrentControlSet\Control\FileSystem",
            "LongPathsEnabled",
        ),
        longest,
    ));
    let cfa = win::dword(win::HKLM, CFA_POLICY, "EnableControlledFolderAccess")
        .or_else(|| win::dword(win::HKLM, CFA_KEY, "EnableControlledFolderAccess"));
    let protected: Vec<(PathBuf, &str)> = [
        (&FOLDERID_Documents, "Documents"),
        (&FOLDERID_Desktop, "Desktop"),
        (&FOLDERID_Pictures, "Pictures"),
        (&FOLDERID_Videos, "Videos"),
        (&FOLDERID_Music, "Music"),
        (&FOLDERID_Favorites, "Favorites"),
    ]
    .into_iter()
    .filter_map(|(id, name)| win::known(id).map(|p| (p, name)))
    .collect();
    let mut hits = Vec::new();
    for (what, p) in [
        ("The install", Some(inp.root)),
        ("the game folder", inp.game_dir.as_deref()),
    ] {
        let Some(p) = p else { continue };
        if let Some((_, name)) = protected.iter().find(|(d, _)| inside(p, d)) {
            hits.push((what.to_owned(), (*name).to_owned()));
        }
    }
    out.push(check_cfa(cfa, &hits));
    out
}

#[cfg(not(windows))]
pub fn run(_inp: &Input) -> Vec<Check> {
    Vec::new()
}

/// The ViCity community on Fluxer (the rail's Join Fluxer button, link `fluxer`).
pub const FLUXER_INVITE: &str = "https://fluxer.gg/C2pOGQfG";
/// The PayPal page that supports ViCity (the rail's Support button, link `support`). Empty: no Support button.
pub const SUPPORT_PAYPAL: &str = "https://paypal.me/sakacom";

/// A community address that may be opened: https, with nothing that a command line (explorer.exe's) could split,
/// quote or expand (`%` only as an escape such as `%40`). Anything else opens nothing.
fn community(url: &'static str) -> Option<&'static str> {
    let rest = url.strip_prefix("https://")?;
    let b = url.as_bytes();
    let escape = |i: usize| {
        b.get(i + 1..i + 3)
            .is_some_and(|h| h.iter().all(u8::is_ascii_hexdigit))
    };
    let plain = b.iter().enumerate().all(|(i, &c)| {
        c.is_ascii_graphic()
            && !matches!(c, b'"' | b'\\' | b'^' | b'`' | b',' | b'<' | b'>' | b'|')
            && (c != b'%' || escape(i))
    });
    (!rest.is_empty() && plain).then_some(url)
}

/// Whether the Support button has somewhere to go (the window shows it only then).
pub fn has_support() -> bool {
    link_target("support").is_some()
}

/// What a link of a check or a community button opens: a Windows setting, Microsoft's (or the card maker's) page,
/// or the community's. Fixed here, so the window cannot have anything else opened.
pub fn link_target(id: &str) -> Option<&'static str> {
    Some(match id {
        "fluxer" => return community(FLUXER_INVITE),
        "support" => return community(SUPPORT_PAYPAL),
        "graphics" => "ms-settings:display-advancedgraphics",
        "gamemode" => "ms-settings:gaming-gamemode",
        "storage" => "ms-settings:storagesense",
        "defender" => "windowsdefender://ransomwareprotection",
        "tdr" => "https://learn.microsoft.com/windows-hardware/drivers/display/tdr-registry-keys",
        "longpaths" => {
            "https://learn.microsoft.com/windows/win32/fileio/maximum-file-path-limitation"
        }
        "amd-driver" => "https://www.amd.com/en/support/download/drivers.html",
        "nvidia-driver" => "https://www.nvidia.com/en-us/drivers/",
        // Windows' own dialog with the Virtual memory button (System Properties › Advanced › Performance).
        "virtualmemory" => "SystemPropertiesPerformance.exe",
        _ => return None,
    })
}

/// Opens link `id` (see [`link_target`]).
pub fn open_link(id: &str) -> R<()> {
    let t = link_target(id).ok_or_else(|| format!("unknown link {id}"))?;
    // A program of Windows' own is a bare file name; an address (`https:`, `ms-settings:`) never runs as one.
    let r = if !t.contains(':') && t.ends_with(".exe") {
        std::process::Command::new(system_dir().join(t)).spawn()
    } else {
        std::process::Command::new("explorer.exe").arg(t).spawn()
    };
    r.map(drop).map_err(|e| e.to_string())
}

fn system_dir() -> PathBuf {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buf = [0u16; 260];
        // SAFETY: a buffer and its length.
        let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
        if n > 0 && n < buf.len() {
            return PathBuf::from(String::from_utf16_lossy(&buf[..n]));
        }
    }
    PathBuf::from(r"C:\Windows\System32")
}

// ---------- the fix ----------

/// The pagefile fix's script, run elevated: Windows manages the pagefile (Win32_ComputerSystem's own switch). No
/// value from outside goes in. Its modules come from Windows' own PowerShell folder only (not from the user's
/// Documents, which PowerShell would search first).
const PAGEFILE_SCRIPT: &str = r"$ErrorActionPreference = 'Stop'
$env:PSModulePath = $PSHOME + '\Modules'
Import-Module ($PSHOME + '\Modules\CimCmdlets')
$cs = Get-CimInstance -ClassName Win32_ComputerSystem
Set-CimInstance -InputObject $cs -Property @{ AutomaticManagedPagefile = $true }
exit 0
";

/// Base64 of `text` in UTF-16LE, as PowerShell's `-EncodedCommand` takes it.
pub fn encoded_command(text: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Runs PowerShell with `script` as administrator: Windows' prompt comes, and the answer is waited for.
#[cfg(windows)]
fn run_elevated(script: &str) -> R<()> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    use windows::core::{HSTRING, w};
    let file = HSTRING::from(
        system_dir()
            .join(r"WindowsPowerShell\v1.0\powershell.exe")
            .as_os_str(),
    );
    let params = HSTRING::from(format!(
        "-NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand {}",
        encoded_command(script)
    ));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: windows::core::PCWSTR(file.as_ptr()),
        lpParameters: windows::core::PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call; the process handle it returns is waited on and closed.
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return Err(if e.code() == ERROR_CANCELLED.to_hresult() {
                "Nothing was changed: the administrator prompt was declined.".into()
            } else {
                format!("Nothing was changed: {e}")
            });
        }
        if info.hProcess.is_invalid() {
            return Err("Nothing was changed: PowerShell did not start.".into());
        }
        let waited = WaitForSingleObject(info.hProcess, 120_000);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if waited != WAIT_OBJECT_0 {
            return Err(
                "Windows took too long to answer; the change may still be made. Check again in a minute.".into(),
            );
        }
        if code != 0 {
            return Err(format!(
                "Windows did not make the change (PowerShell ended with {code})."
            ));
        }
    }
    Ok(())
}

/// Applies the fix of check `id` (asked for in the window first); the text to show.
#[cfg(windows)]
pub fn fix(id: &str, root: &Path) -> R<String> {
    if id != "pagefile" {
        return Err(format!("There is no fix for {id}."));
    }
    let before =
        paging_entries().ok_or("Nothing was changed: the pagefile's setting could not be read.")?;
    // Only where the page offers it: a pagefile that is off or smaller than the game needs.
    match parse_paging(&before) {
        Paging::Managed => return Ok("Windows already manages the pagefile.".into()),
        Paging::Custom(mb) if mb >= MIN_PAGEFILE_MB => {
            return Err("The pagefile is large enough; nothing was changed.".into());
        }
        _ => {}
    }
    let logs = root.join("logs");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let saved = logs.join(format!("pagefile-before-{stamp}.txt"));
    fs::create_dir_all(&logs)
        .and_then(|()| {
            fs::write(
                &saved,
                format!(
                    "The pagefile before ViCity's PC setup let Windows manage it.\r\nPagingFiles:\r\n{}\r\n",
                    if before.is_empty() { "(none)".to_owned() } else { before.join("\r\n") }
                ),
            )
        })
        .map_err(|e| format!("Nothing was changed: the setting now could not be saved first ({e})."))?;
    run_elevated(PAGEFILE_SCRIPT)?;
    match paging_entries().map(|e| parse_paging(&e)) {
        Some(Paging::Managed) => Ok(format!(
            "Windows manages the pagefile now. Restart Windows to apply it. The setting before is in logs\\{}.",
            saved.file_name().unwrap_or_default().to_string_lossy()
        )),
        _ => {
            Err("Windows did not take the change. Use the virtual memory settings instead.".into())
        }
    }
}

#[cfg(not(windows))]
pub fn fix(id: &str, _root: &Path) -> R<String> {
    Err(format!("There is no fix for {id}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hw(vendor: &str, gpu: &str, family: &str, rtx: bool) -> Hardware {
        Hardware {
            gpu: gpu.into(),
            vendor: vendor.into(),
            family: family.into(),
            rtx,
            ..Default::default()
        }
    }

    #[test]
    fn driver_versions() {
        assert_eq!(nvidia_version("32.0.15.7216"), Some((572, 16)));
        assert_eq!(nvidia_version("32.0.16.2147"), Some((621, 47)));
        assert_eq!(nvidia_version("31.0.15.5222"), Some((552, 22)));
        assert_eq!(nvidia_version("32.0.15"), None);
        assert_eq!(nvidia_version("x.0.15.7216"), None);
        assert_eq!(amd_version("25.10.1"), Some([25, 10, 1]));
        assert_eq!(amd_version("24.12.1 (WHQL)"), Some([24, 12, 1]));
        assert_eq!(amd_version("25.3"), Some([25, 3, 0]));
        assert_eq!(amd_version(""), None);
        let nv = hw("NVIDIA", "NVIDIA GeForce RTX 5050", "Other", true);
        let d = |v: &str, r: &str| Driver {
            version: v.into(),
            date: "1-30-2025".into(),
            radeon: r.into(),
        };
        assert_eq!(
            check_driver(&nv, Some(&d("32.0.15.7216", ""))).status,
            Status::Ok
        );
        let old = check_driver(&nv, Some(&d("31.0.15.5222", "")));
        assert_eq!(old.status, Status::Warn);
        assert!(old.detail.contains("552.22"), "{}", old.detail);
        assert_eq!(check_driver(&nv, None).status, Status::Info);
        let rx = hw("AMD", "AMD Radeon RX 9070 XT", "RDNA4", false);
        assert_eq!(
            check_driver(&rx, Some(&d("32.0.21025.1024", "25.10.1"))).status,
            Status::Ok
        );
        assert_eq!(
            check_driver(&rx, Some(&d("32.0.12011.1036", "24.12.1"))).status,
            Status::Warn
        );
        let rx7 = hw("AMD", "AMD Radeon RX 7800 XT", "RDNA3", false);
        assert_eq!(
            check_driver(&rx7, Some(&d("32.0.12011.1036", "24.12.1"))).status,
            Status::Ok
        );
        assert_eq!(
            check_driver(&rx7, Some(&d("31.0.22023.1014", "23.12.1"))).status,
            Status::Warn
        );
        assert_eq!(
            check_driver(&rx7, Some(&d("31.0.22023.1014", ""))).status,
            Status::Info
        );
    }

    #[test]
    fn windows_switches() {
        let nv = hw("NVIDIA", "NVIDIA GeForce RTX 5050", "Other", true);
        let rx = hw("AMD", "AMD Radeon RX 9070 XT", "RDNA4", false);
        assert_eq!(check_hags(Some(2), &nv).status, Status::Ok);
        assert_eq!(check_hags(Some(1), &nv).status, Status::Warn);
        assert_eq!(check_hags(Some(1), &rx).status, Status::Info);
        assert_eq!(check_hags(None, &rx).status, Status::Info);
        assert!(check_hags(Some(1), &nv).fix.is_none());
        assert_eq!(check_game_mode(Some(0)).status, Status::Warn);
        assert_eq!(check_game_mode(Some(1)).status, Status::Ok);
        assert_eq!(check_game_mode(None).status, Status::Ok);
    }

    #[test]
    fn pagefiles() {
        let v = |s: &[&str]| s.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(parse_paging(&v(&[r"?:\pagefile.sys"])), Paging::Managed);
        assert_eq!(parse_paging(&v(&[r"C:\pagefile.sys 0 0"])), Paging::Managed);
        assert_eq!(parse_paging(&v(&[r"C:\pagefile.sys"])), Paging::Managed);
        assert_eq!(
            parse_paging(&v(&[r"C:\pagefile.sys 16 4096"])),
            Paging::Custom(4096)
        );
        assert_eq!(
            parse_paging(&v(&[
                r"C:\pagefile.sys 1024 2048",
                r"D:\pagefile.sys 8192 32768"
            ])),
            Paging::Custom(34816)
        );
        assert_eq!(
            parse_paging(&v(&[r"C:\pagefile.sys 4096 2048"])),
            Paging::Custom(4096)
        );
        assert_eq!(
            parse_paging(&v(&[r"D:\pagefile.sys 1024 2048", r"C:\pagefile.sys 0 0"])),
            Paging::Managed
        );
        assert_eq!(parse_paging(&v(&[])), Paging::Off);
        assert_eq!(parse_paging(&v(&["", " "])), Paging::Off);
        let ram = 16 * GB;
        let small = v(&[r"C:\pagefile.sys 1024 4096"]);
        let c = check_pagefile(Some(&parse_paging(&small)), &small, ram, ram + 4 * GB);
        assert_eq!(c.status, Status::Warn);
        let fix = c.fix.unwrap();
        assert!(fix.admin && fix.restart);
        assert!(
            fix.changes
                .iter()
                .any(|l| l.contains(r"C:\pagefile.sys 1024 4096")),
            "{:?}",
            fix.changes
        );
        assert_eq!(
            check_pagefile(Some(&Paging::Off), &[], ram, ram).status,
            Status::Bad
        );
        assert!(
            check_pagefile(Some(&Paging::Off), &[], ram, ram)
                .fix
                .is_some()
        );
        let managed = check_pagefile(Some(&Paging::Managed), &[], ram, ram + 8 * GB);
        assert_eq!(managed.status, Status::Ok);
        assert!(managed.fix.is_none());
        assert_eq!(
            check_pagefile(Some(&Paging::Custom(32_000)), &[], ram, ram).status,
            Status::Ok
        );
        assert_eq!(check_pagefile(None, &[], ram, ram).status, Status::Info);
    }

    #[test]
    fn disk_and_tdr() {
        let p = Path::new(r"C:\cache");
        assert_eq!(check_disk(Some(2 * GB), p).status, Status::Bad);
        assert_eq!(check_disk(Some(12 * GB), p).status, Status::Warn);
        assert_eq!(check_disk(Some(200 * GB), p).status, Status::Ok);
        assert_eq!(check_disk(None, p).status, Status::Info);
        assert_eq!(check_tdr(None, None, None).status, Status::Ok);
        assert_eq!(check_tdr(Some(3), Some(10), Some(10)).status, Status::Ok);
        assert_eq!(check_tdr(Some(0), None, None).status, Status::Warn);
        assert_eq!(check_tdr(None, Some(1), None).status, Status::Warn);
        assert!(check_tdr(None, Some(1), None).fix.is_none());
    }

    #[test]
    fn folders() {
        assert!(inside(
            Path::new(r"C:\Users\x\Documents\ViCity"),
            Path::new(r"C:\Users\X\documents")
        ));
        assert!(inside(
            Path::new(r"C:\Users\x\Documents"),
            Path::new(r"C:\Users\x\Documents\")
        ));
        assert!(!inside(
            Path::new(r"C:\Users\x\Documents2\ViCity"),
            Path::new(r"C:\Users\x\Documents")
        ));
        assert!(!inside(Path::new(r"D:\Games"), Path::new("")));
        assert_eq!(check_cfa(Some(1), &[]).status, Status::Ok);
        let hit = check_cfa(Some(1), &[("The install".into(), "Documents".into())]);
        assert_eq!(hit.status, Status::Warn);
        assert!(
            hit.detail.contains("The install is in Documents"),
            "{}",
            hit.detail
        );
        assert_eq!(check_cfa(Some(2), &[]).status, Status::Info);
        assert_eq!(check_cfa(None, &[]).status, Status::Ok);
        assert_eq!(check_long_paths(Some(1), None).status, Status::Ok);
        assert_eq!(
            check_long_paths(None, Some((250, "x".into()))).status,
            Status::Warn
        );
        assert_eq!(
            check_long_paths(Some(0), Some((120, "x".into()))).status,
            Status::Ok
        );
        assert_eq!(check_long_paths(None, None).status, Status::Info);
        let t = crate::fetch::TempDir::new("setuptest").unwrap();
        let deep = t.join("a").join("bb").join("ccc");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("f.txt"), "x").unwrap();
        let (n, p) = longest_path(&[&t.0], 100).unwrap();
        assert!(p.ends_with("f.txt"), "{p}");
        assert_eq!(
            n,
            deep.join("f.txt").to_string_lossy().encode_utf16().count()
        );
        assert!(longest_path(&[&t.join("missing")], 100).is_none());
    }

    /// This PC's checks, printed; reads only: `cargo test this_pc -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn this_pc() {
        let hw = crate::hardware::detect();
        let root = std::env::temp_dir();
        let checks = run(&Input {
            hw: &hw,
            root: &root,
            game_dir: None,
            cache_dir: crate::game::cache_dir(""),
        });
        println!("{}", serde_json::to_string_pretty(&checks).unwrap());
        assert_eq!(checks.len(), 8);
    }

    #[test]
    fn links_and_script() {
        for id in [
            "graphics",
            "gamemode",
            "storage",
            "defender",
            "tdr",
            "longpaths",
            "amd-driver",
            "nvidia-driver",
            "virtualmemory",
        ] {
            assert!(link_target(id).is_some(), "{id}");
        }
        assert!(link_target("https://evil.example").is_none());
        assert_eq!(encoded_command("ab"), "YQBiAA==");
        assert_eq!(encoded_command("abc"), "YQBiAGMA");
        assert_eq!(encoded_command(""), "");
        assert!(!PAGEFILE_SCRIPT.contains('"'));
        // Its modules come from Windows' own PowerShell folder, not from a folder the user can write.
        assert!(PAGEFILE_SCRIPT.contains(r"$env:PSModulePath = $PSHOME + '\Modules'"));
    }

    #[test]
    fn community_links() {
        assert_eq!(link_target("fluxer"), Some(FLUXER_INVITE));
        // Support opens the PayPal page once it is filled in, and there is no button while it is empty.
        assert_eq!(
            has_support(),
            !SUPPORT_PAYPAL.is_empty(),
            "SUPPORT_PAYPAL must be a plain https address"
        );
        // Only plain https addresses open.
        for bad in [
            "",
            "https://",
            "http://paypal.me/x",
            "javascript:alert(1)",
            "file:///C:/Windows/System32/calc.exe",
            "ms-settings:display",
            "https://paypal.me/x y",
            "https://paypal.me/x\" /select,C:\\",
            "https://paypal.me/%USERNAME%",
            "https://paypal.me/x%4",
            "https://paypal.me/x%zz",
            "https://paypal.me/x,/root",
            " https://paypal.me/x",
        ] {
            assert_eq!(community(bad), None, "{bad}");
        }
        for good in [
            "https://paypal.me/someone",
            "https://www.paypal.com/donate/?hosted_button_id=ABC123&locale.x=en_US",
            "https://www.paypal.com/donate?business=a%40b.example&item_name=ViCity%20support",
        ] {
            assert_eq!(community(good), Some(good));
        }
    }
}
