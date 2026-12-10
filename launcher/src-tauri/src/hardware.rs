//! The PC: graphics card, its memory, system RAM, processor, monitor height.
//! The same facts `jaxe.ps1` (Get-Hardware) reads, and the Auto profile it
//! picks from them (Get-AutoSettings), so the Play page can say what Auto
//! does before the game starts.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: String,
    /// RDNA4, RDNA3.5, RDNA3, RDNA2 or Other (as `jaxe.ps1` names them).
    pub family: String,
    pub vendor: String,
    /// A GeForce RTX card: DLSS runs on it.
    pub rtx: bool,
    pub vram_gb: u32,
    pub ram_gb: u32,
    pub threads: u32,
    pub cpu: String,
    pub monitor_width: u32,
    pub monitor_height: u32,
    /// The primary display's refresh in Hz, its current mode (0: not known).
    pub monitor_hz: u32,
}

/// What Auto picks on this PC and why, one line per reason.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Auto {
    pub profile: String,
    pub upscaler: String,
    pub why: Vec<String>,
}

/// Four digits after "RX" (spaces allowed between): "RX 9070 XT" -> 9070.
fn rx_number(name: &str) -> Option<u32> {
    let up = name.to_ascii_uppercase();
    let mut from = 0;
    while let Some(i) = up[from..].find("RX") {
        let rest = up[from + i + 2..].trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() == 4 {
            return digits.parse().ok();
        }
        from += i + 2;
    }
    None
}

pub fn generation(name: &str) -> &'static str {
    match rx_number(name).map(|n| n / 1000) {
        Some(9) => "RDNA4",
        Some(7) => "RDNA3",
        Some(6) => "RDNA2",
        _ => {
            // Radeon 8x0M / 8x00S (Strix Point, Strix Halo).
            let up = name.to_ascii_uppercase();
            let apu = up.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| {
                let b = w.as_bytes();
                (b.len() == 4
                    && b[0] == b'8'
                    && b[1..3].iter().all(u8::is_ascii_digit)
                    && b[3] == b'M')
                    || (b.len() == 5
                        && b[0] == b'8'
                        && b[1..3].iter().all(u8::is_ascii_digit)
                        && b[3] == b'0'
                        && b[4] == b'S')
            });
            if up.contains("RADEON") && apu {
                "RDNA3.5"
            } else {
                "Other"
            }
        }
    }
}

pub fn is_rtx(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    (up.contains("NVIDIA") || up.contains("GEFORCE")) && up.contains("RTX")
}

/// What Auto plays with on this PC: the profile `jaxe.ps1` picks at every start
/// (Get-Profile: Low end below 12 GB of video memory or 24 GB of RAM) and the
/// upscaler its Profile pick means (DLSS on GeForce RTX, else FSR).
pub fn auto(hw: &Hardware) -> Auto {
    let mut why = Vec::new();
    let low = hw.vram_gb < 12 || hw.ram_gb < 24;
    let profile = if low { "Low end" } else { "High end" };
    if hw.vram_gb < 12 {
        why.push(format!(
            "{} GB graphics memory: Low end (High end needs 12 GB+)",
            hw.vram_gb
        ));
    }
    if hw.ram_gb < 24 {
        why.push(format!(
            "{} GB RAM: Low end (High end needs 24 GB+)",
            hw.ram_gb
        ));
    }
    if !low {
        why.push(format!(
            "{} GB graphics memory and {} GB RAM: High end",
            hw.vram_gb, hw.ram_gb
        ));
    }
    let quality = if low { "Performance" } else { "Quality" };
    let upscaler = if hw.rtx {
        why.push("GeForce RTX: DLSS upscaling (in place of FSR 3.1)".to_owned());
        "DLSS"
    } else {
        "FSR"
    };
    Auto {
        profile: profile.to_owned(),
        upscaler: format!("{upscaler} {quality}"),
        why,
    }
}

/// One recommended setting: the `jaxe.ini` key, the value proposed and why, in one line.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Pick {
    pub key: &'static str,
    pub value: String,
    pub why: String,
}

/// Settings recommended for this PC: shown on the Play page for the player to
/// take or leave, never written by themselves. `signature` names the PC and the
/// rules (`RecommendSeen` keeps it once taken or hidden, so a new card asks again);
/// `notes` are cautions with nothing to set.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    pub signature: String,
    pub picks: Vec<Pick>,
    pub notes: Vec<String>,
}

/// The Detail presets by step, as `DetailPreset` names them (`launch::DETAIL_PRESETS`).
const STEPS: [&str; 5] = ["Potato", "Low", "Medium", "High", "Ultra"];

/// The GeForce RTX series, 20 to 50: the first two of the four digits after "RTX".
fn rtx_series(name: &str) -> Option<u32> {
    let up = name.to_ascii_uppercase();
    let i = up.find("RTX")?;
    let digits: String = up[i + 3..]
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (digits.len() == 4)
        .then(|| digits[..2].parse().ok())
        .flatten()
}

/// The recommendation for this PC. Pure: the same PC gives the same picks.
///
/// The rules, by the card's memory first, then what holds it back:
/// - Detail preset: under 8 GB Potato, 8-9 GB Low, 10-15 GB Medium, 16-19 GB
///   High, 20 GB and more Ultra; at most Medium with 16 GB of RAM, Low under 16
///   GB, High under 32 GB; at most Medium under 12 processor threads, Low under 8.
///   RAM is read as the whole GB the system reports, a little under the modules'
///   (graphics on the processor reserve some): 15 counts as 16, 22 as 24, 30 as 32.
/// - Console profile: Series X from 16 GB of card memory and 24 GB of RAM, else
///   Series S (12 GB cards and less ran at 10-25 fps on High end).
/// - Upscaler: DLSS on GeForce RTX, XeSS on Intel, FSR on every other card;
///   Performance under 8 GB, Balanced at 8-9 GB, Quality from 10 GB (never Ultra
///   Performance).
/// - Frame generation: FSR 2x from 12 GB on Radeon RX 6000 and newer and on
///   GeForce RTX 40 and 50, with 8 threads or more; else off.
/// - Streaming memory: Auto, never a number below (or above) the automatic one.
///
/// Ported from larp-amd's `larp recommend` and docs/recommended-settings.md
/// and VIctory-xmem's launcher recommendations (both GPL-3.0-or-later):
/// their tiers by card memory, the console and upscaler mode per tier, frame
/// generation on RTX 40/50 and Radeon from 12 GB, and their cautions for
/// Radeon (no stream budget below the automatic one, global illumination ultra
/// on RX 9000, never OptiScaler).
pub fn recommend(hw: &Hardware) -> Recommendation {
    let mut picks = Vec::new();
    let mut notes = Vec::new();
    let mut pick = |key: &'static str, value: &str, why: String| {
        picks.push(Pick {
            key,
            value: value.to_owned(),
            why,
        })
    };
    let amd = hw.vendor == "AMD";
    let known = hw.vram_gb > 0;
    // The preset: the card's memory, then capped by RAM and the processor.
    let (mut step, base) = match hw.vram_gb {
        0 => (1, "graphics memory not read".to_owned()),
        v @ 1..=7 => (0, format!("{v} GB graphics memory")),
        v @ 8..=9 => (1, format!("{v} GB graphics memory")),
        v @ 10..=15 => (2, format!("{v} GB graphics memory")),
        v @ 16..=19 => (3, format!("{v} GB graphics memory")),
        v => (4, format!("{v} GB graphics memory")),
    };
    let mut why = base;
    let caps = [
        (
            hw.ram_gb > 0 && hw.ram_gb < 14,
            1,
            format!("{} GB RAM", hw.ram_gb),
        ),
        (
            hw.ram_gb > 0 && hw.ram_gb < 22,
            2,
            format!("{} GB RAM", hw.ram_gb),
        ),
        (
            hw.ram_gb > 0 && hw.ram_gb < 30,
            3,
            format!("{} GB RAM", hw.ram_gb),
        ),
        (
            hw.threads > 0 && hw.threads < 8,
            1,
            format!("{} processor threads", hw.threads),
        ),
        (
            hw.threads > 0 && hw.threads < 12,
            2,
            format!("{} processor threads", hw.threads),
        ),
    ];
    for (holds, cap, what) in caps {
        if holds && step > cap {
            step = cap;
            why = format!("{why}, held at {} by {what}", STEPS[cap]);
        }
    }
    pick(
        "DetailPreset",
        STEPS[step],
        format!("{}: {why}", STEPS[step]),
    );
    // The console: Series X needs the memory on the card and in the PC.
    let series_x = hw.vram_gb >= 16 && hw.ram_gb >= 22;
    pick(
        "Console",
        if series_x { "Series X" } else { "Series S" },
        if series_x {
            format!(
                "Series X: {} GB graphics memory and {} GB RAM hold the full console detail",
                hw.vram_gb, hw.ram_gb
            )
        } else if !known {
            "Series S: graphics memory not read, the smaller memory pools are safe".to_owned()
        } else if hw.vram_gb < 16 {
            format!(
                "Series S: {} GB graphics memory (Series X needs 16 GB+; 12 GB cards ran at 10-25 fps on it)",
                hw.vram_gb
            )
        } else {
            format!("Series S: {} GB RAM (Series X needs 24 GB+)", hw.ram_gb)
        },
    );
    // The upscaler and how much it renders.
    let (up, up_why) = if hw.rtx {
        ("DLSS", "GeForce RTX: DLSS")
    } else if hw.vendor == "Intel" {
        ("XeSS", "Intel graphics: XeSS")
    } else if hw.family == "RDNA4" {
        ("FSR", "RX 9000: FSR 4")
    } else {
        ("FSR", "FSR, which runs on every card")
    };
    pick("Upscaler", up, up_why.to_owned());
    let (q, q_why) = match hw.vram_gb {
        1..=7 => ("Performance", "renders at half size to fit a small card"),
        // Unread: as the Low preset it gets.
        0 | 8..=9 => (
            "Balanced",
            "renders at 0.58 of the size, the mode most reported on 8 GB cards",
        ),
        _ => (
            "Quality",
            "renders at 2/3 of the size: the mode barely moves the frame rate, the processor is the limit",
        ),
    };
    pick("UpscaleQuality", q, format!("{q}: {q_why}"));
    // Frame generation, where the base rate carries it.
    let series = rtx_series(&hw.gpu);
    let radeon_fg = amd && matches!(hw.family.as_str(), "RDNA2" | "RDNA3" | "RDNA3.5" | "RDNA4");
    let nvidia_fg = hw.rtx && series.is_some_and(|n| n >= 40);
    let (fg, fg_why) = if hw.threads > 0 && hw.threads < 8 {
        (
            "Off",
            format!(
                "Off: {} processor threads give too low a base rate to double",
                hw.threads
            ),
        )
    } else if hw.vram_gb < 12 {
        (
            "Off",
            "Off: on cards under 12 GB it lowered the base rate".to_owned(),
        )
    } else if radeon_fg || nvidia_fg {
        (
            "FSR 2x",
            "FSR 2x: one generated picture to each frame, smoother motion on this card".to_owned(),
        )
    } else if hw.rtx {
        (
            "Off",
            "Off: on RTX 20 and 30 the built-in 2x was poor at their base rate".to_owned(),
        )
    } else {
        (
            "Off",
            "Off: no reports of frame generation on this card".to_owned(),
        )
    };
    pick("FrameGen", fg, fg_why);
    pick(
        "StreamBudget",
        "Auto",
        "Auto: below it streaming starves (stuck menus, a crash under about 2500 MB), above it the card evicts".to_owned(),
    );
    if amd {
        notes.push("OptiScaler is not proposed on Radeon: crashes right after loading and black flicker beside the built-in frame generation".to_owned());
    }
    if hw.family == "RDNA4" {
        notes.push(
            "Global illumination stays at high at most: ultra draws artifacts on RX 9000"
                .to_owned(),
        );
    }
    Recommendation {
        signature: format!("1|{}|{}|{}|{}", hw.gpu, hw.vram_gb, hw.ram_gb, hw.threads),
        picks,
        notes,
    }
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
    };
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    let mut hw = Hardware::default();
    // The card: the hardware adapter with the most dedicated memory (the
    // discrete card on a PC that also has a processor's graphics).
    // SAFETY: plain DXGI enumeration; every out value is checked.
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut best: Option<(String, u64, u32)> = None;
            let mut i = 0;
            while let Ok(adapter) = factory.EnumAdapters1(i) {
                i += 1;
                let Ok(desc) = adapter.GetDesc1() else {
                    continue;
                };
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let len = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..len])
                    .trim()
                    .to_owned();
                let mem = desc.DedicatedVideoMemory as u64;
                if best.as_ref().is_none_or(|b| mem > b.1) {
                    best = Some((name, mem, desc.VendorId));
                }
            }
            if let Some((name, mem, vendor)) = best {
                hw.gpu = name;
                hw.vram_gb = ((mem as f64) / (1u64 << 30) as f64).round() as u32;
                hw.vendor = match vendor {
                    0x1002 => "AMD",
                    0x10DE => "NVIDIA",
                    0x8086 => "Intel",
                    _ => "Other",
                }
                .to_owned();
            }
        }
        let mut mem = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut mem).is_ok() {
            hw.ram_gb = ((mem.ullTotalPhys as f64) / (1u64 << 30) as f64).round() as u32;
        }
        hw.monitor_width = GetSystemMetrics(SM_CXSCREEN).max(0) as u32;
        hw.monitor_height = GetSystemMetrics(SM_CYSCREEN).max(0) as u32;
        hw.monitor_hz = refresh_hz();
    }
    hw.family = generation(&hw.gpu).to_owned();
    hw.rtx = is_rtx(&hw.gpu);
    hw.threads = std::thread::available_parallelism().map_or(0, |n| n.get() as u32);
    hw.cpu = cpu_name().unwrap_or_default();
    hw
}

/// The primary display's refresh in Hz, its current mode as the engine reads it (`jaxe-gpu`'s `fgrate`); 0 when
/// not known (Windows' 0 and 1 are the hardware's default). WMI's CurrentRefreshRate said 480 for a 60 Hz display.
#[cfg(windows)]
fn refresh_hz() -> u32 {
    use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: a structure of ours whose size is set; no name: the display of the calling thread (the primary one).
    let ok = unsafe {
        EnumDisplaySettingsW(
            windows::core::PCWSTR::null(),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
    };
    if ok.as_bool() && mode.dmDisplayFrequency > 1 {
        mode.dmDisplayFrequency
    } else {
        0
    }
}

#[cfg(windows)]
fn cpu_name() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its size in bytes are passed together.
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]).trim().to_owned())
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    Hardware::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generations() {
        assert_eq!(generation("AMD Radeon RX 9070 XT"), "RDNA4");
        assert_eq!(generation("AMD Radeon RX 7800 XT"), "RDNA3");
        assert_eq!(generation("AMD Radeon RX6700XT"), "RDNA2");
        assert_eq!(generation("AMD Radeon 890M Graphics"), "RDNA3.5");
        assert_eq!(generation("AMD Radeon 8060S Graphics"), "RDNA3.5");
        assert_eq!(generation("NVIDIA GeForce RTX 5050"), "Other");
    }

    #[test]
    fn rtx() {
        assert!(is_rtx("NVIDIA GeForce RTX 5050"));
        assert!(is_rtx("NVIDIA GeForce RTX 4060 Laptop GPU"));
        assert!(!is_rtx("NVIDIA GeForce GTX 1660 SUPER"));
        assert!(!is_rtx("AMD Radeon RX 9070 XT"));
    }

    #[test]
    fn auto_profiles() {
        let hw = Hardware {
            gpu: "NVIDIA GeForce RTX 5050".into(),
            family: "Other".into(),
            rtx: true,
            vram_gb: 8,
            ram_gb: 16,
            threads: 12,
            ..Default::default()
        };
        let a = auto(&hw);
        assert_eq!(a.profile, "Low end");
        assert_eq!(a.upscaler, "DLSS Performance");
        let hw = Hardware {
            gpu: "AMD Radeon RX 9070 XT".into(),
            family: "RDNA4".into(),
            vram_gb: 16,
            ram_gb: 32,
            threads: 16,
            ..Default::default()
        };
        let a = auto(&hw);
        assert_eq!(a.profile, "High end");
        assert_eq!(a.upscaler, "FSR Quality");
    }

    fn pc(gpu: &str, vendor: &str, family: &str, vram: u32, ram: u32, threads: u32) -> Hardware {
        Hardware {
            gpu: gpu.into(),
            vendor: vendor.into(),
            family: family.into(),
            rtx: is_rtx(gpu),
            vram_gb: vram,
            ram_gb: ram,
            threads,
            ..Default::default()
        }
    }

    /// The picks as `key=value`, in order.
    fn picks(hw: &Hardware) -> Vec<String> {
        recommend(hw)
            .picks
            .iter()
            .map(|p| format!("{}={}", p.key, p.value))
            .collect()
    }

    /// A PC (card, vendor, family, VRAM, RAM, threads) and the five picks it gets.
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        u32,
        u32,
        u32,
        [&'static str; 5],
    );

    #[test]
    fn recommendation_table() {
        // (card, vendor, family, VRAM, RAM, threads) -> preset, console, upscaler, mode, frame generation.
        #[rustfmt::skip]
        let cases: &[Case] = &[
            ("AMD Radeon RX 7600", "AMD", "RDNA3", 8, 16, 12, ["Low", "Series S", "FSR", "Balanced", "Off"]),
            ("AMD Radeon RX 7600", "AMD", "RDNA3", 8, 32, 12, ["Low", "Series S", "FSR", "Balanced", "Off"]),
            ("NVIDIA GeForce RTX 4060", "NVIDIA", "Other", 8, 16, 12, ["Low", "Series S", "DLSS", "Balanced", "Off"]),
            ("NVIDIA GeForce RTX 4060", "NVIDIA", "Other", 8, 32, 16, ["Low", "Series S", "DLSS", "Balanced", "Off"]),
            ("AMD Radeon RX 6700 XT", "AMD", "RDNA2", 12, 16, 12, ["Medium", "Series S", "FSR", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 6700 XT", "AMD", "RDNA2", 12, 32, 12, ["Medium", "Series S", "FSR", "Quality", "FSR 2x"]),
            ("NVIDIA GeForce RTX 3060", "NVIDIA", "Other", 12, 32, 12, ["Medium", "Series S", "DLSS", "Quality", "Off"]),
            ("NVIDIA GeForce RTX 4070 SUPER", "NVIDIA", "Other", 12, 16, 16, ["Medium", "Series S", "DLSS", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 9070 XT", "AMD", "RDNA4", 16, 16, 16, ["Medium", "Series S", "FSR", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 9070 XT", "AMD", "RDNA4", 16, 32, 16, ["High", "Series X", "FSR", "Quality", "FSR 2x"]),
            ("NVIDIA GeForce RTX 5080", "NVIDIA", "Other", 16, 32, 24, ["High", "Series X", "DLSS", "Quality", "FSR 2x"]),
            ("NVIDIA GeForce RTX 5080", "NVIDIA", "Other", 16, 16, 24, ["Medium", "Series S", "DLSS", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 7900 XTX", "AMD", "RDNA3", 24, 32, 24, ["Ultra", "Series X", "FSR", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 7900 XTX", "AMD", "RDNA3", 24, 16, 24, ["Medium", "Series S", "FSR", "Quality", "FSR 2x"]),
            ("NVIDIA GeForce RTX 4090", "NVIDIA", "Other", 24, 32, 32, ["Ultra", "Series X", "DLSS", "Quality", "FSR 2x"]),
            ("NVIDIA GeForce RTX 4090", "NVIDIA", "Other", 24, 24, 32, ["High", "Series X", "DLSS", "Quality", "FSR 2x"]),
            ("NVIDIA GeForce RTX 3090", "NVIDIA", "Other", 24, 32, 16, ["Ultra", "Series X", "DLSS", "Quality", "Off"]),
            // The processor holds the preset back, and frame generation with few threads.
            ("AMD Radeon RX 7900 XTX", "AMD", "RDNA3", 24, 32, 8, ["Medium", "Series X", "FSR", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 9070 XT", "AMD", "RDNA4", 16, 32, 6, ["Low", "Series X", "FSR", "Quality", "Off"]),
            ("NVIDIA GeForce RTX 3050", "NVIDIA", "Other", 6, 16, 8, ["Potato", "Series S", "DLSS", "Performance", "Off"]),
            ("NVIDIA GeForce GTX 1660 SUPER", "NVIDIA", "Other", 6, 16, 12, ["Potato", "Series S", "FSR", "Performance", "Off"]),
            ("Intel(R) Arc(TM) B580 Graphics", "Intel", "Other", 12, 32, 16, ["Medium", "Series S", "XeSS", "Quality", "Off"]),
            // RAM as the system reports it, under the modules' size.
            ("AMD Radeon RX 9070 XT", "AMD", "RDNA4", 16, 15, 16, ["Medium", "Series S", "FSR", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 7900 XTX", "AMD", "RDNA3", 24, 31, 24, ["Ultra", "Series X", "FSR", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 7900 XTX", "AMD", "RDNA3", 24, 23, 24, ["High", "Series X", "FSR", "Quality", "FSR 2x"]),
            ("AMD Radeon RX 7600", "AMD", "RDNA3", 8, 12, 12, ["Low", "Series S", "FSR", "Balanced", "Off"]),
            ("AMD Radeon RX 9070 XT", "AMD", "RDNA4", 16, 12, 16, ["Low", "Series S", "FSR", "Quality", "FSR 2x"]),
        ];
        for (gpu, vendor, family, vram, ram, threads, want) in cases {
            let hw = pc(gpu, vendor, family, *vram, *ram, *threads);
            let got = picks(&hw);
            let want: Vec<String> = [
                "DetailPreset",
                "Console",
                "Upscaler",
                "UpscaleQuality",
                "FrameGen",
            ]
            .iter()
            .zip(want)
            .map(|(k, v)| format!("{k}={v}"))
            .chain(["StreamBudget=Auto".to_owned()])
            .collect();
            assert_eq!(
                got, want,
                "{gpu} {vram} GB, {ram} GB RAM, {threads} threads"
            );
            // Every pick says why, in one line.
            for p in recommend(&hw).picks {
                assert!(
                    !p.why.is_empty() && !p.why.contains('\n'),
                    "{}: {:?}",
                    p.key,
                    p.why
                );
            }
        }
    }

    #[test]
    fn radeon_cautions() {
        for (gpu, family, vram) in [
            ("AMD Radeon RX 9070 XT", "RDNA4", 16),
            ("AMD Radeon RX 7600", "RDNA3", 8),
        ] {
            let r = recommend(&pc(gpu, "AMD", family, vram, 32, 16));
            // Never OptiScaler, never a streaming budget other than the automatic one.
            assert!(r.picks.iter().all(|p| !p.value.contains("OptiScaler")));
            assert!(
                r.picks
                    .iter()
                    .any(|p| p.key == "StreamBudget" && p.value == "Auto")
            );
            assert!(r.notes.iter().any(|n| n.contains("OptiScaler")));
            assert_eq!(
                r.notes.iter().any(|n| n.contains("RX 9000")),
                family == "RDNA4"
            );
        }
        let n = recommend(&pc(
            "NVIDIA GeForce RTX 5080",
            "NVIDIA",
            "Other",
            16,
            32,
            24,
        ));
        assert!(n.notes.is_empty());
    }

    #[test]
    fn unread_card_and_signature() {
        let hw = pc("", "", "Other", 0, 0, 0);
        assert_eq!(
            picks(&hw)[..4],
            [
                "DetailPreset=Low",
                "Console=Series S",
                "Upscaler=FSR",
                "UpscaleQuality=Balanced"
            ]
        );
        let a = recommend(&pc("AMD Radeon RX 7600", "AMD", "RDNA3", 8, 16, 12));
        let b = recommend(&pc("AMD Radeon RX 7600", "AMD", "RDNA3", 8, 32, 12));
        assert_ne!(a.signature, b.signature);
        assert_eq!(rtx_series("NVIDIA GeForce RTX 4070 Ti SUPER"), Some(40));
        assert_eq!(rtx_series("NVIDIA GeForce RTX 5060 Laptop GPU"), Some(50));
        assert_eq!(rtx_series("NVIDIA RTX A4000"), None);
    }
}
