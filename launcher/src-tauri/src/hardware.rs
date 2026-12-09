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
    pub monitor_height: u32,
}

/// What Auto picks on this PC and why, one line per reason.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Auto {
    pub profile: String,
    pub upscaler: String,
    pub frame_rate: String,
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

fn is_laptop(name: &str) -> bool {
    // jaxe.ps1: 'RX\s*\d{4}\s*M\b|Radeon\s*\d{3}M|8\d0M'
    let up = name.to_ascii_uppercase();
    let words: Vec<&str> = up.split_whitespace().collect();
    words
        .windows(2)
        .any(|w| w[0].len() == 4 && w[0].chars().all(|c| c.is_ascii_digit()) && w[1] == "M")
        || words.iter().any(|w| {
            let b = w.as_bytes();
            (b.len() == 5 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'M')
                || (b.len() == 4 && b[..3].iter().all(u8::is_ascii_digit) && b[3] == b'M')
        })
}

pub fn auto(hw: &Hardware) -> Auto {
    let mut why = Vec::new();
    let laptop = is_laptop(&hw.gpu);
    let low = hw.vram_gb < 12 || hw.ram_gb < 24 || laptop;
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
    if laptop {
        why.push("Laptop graphics: Low end".to_owned());
    }
    let mut quality = if low { "Performance" } else { "Quality" };
    if !low {
        if hw.family == "RDNA2" || hw.vram_gb < 16 {
            quality = "Quality";
            let what = if hw.family == "RDNA2" {
                "RX 6000".to_owned()
            } else {
                format!("{} GB card", hw.vram_gb)
            };
            why.push(format!(
                "{what}: High end, upscaler Quality (renders at 2/3 size)"
            ));
        } else {
            why.push(format!(
                "{} with {} GB and {} GB RAM: High end",
                hw.family, hw.vram_gb, hw.ram_gb
            ));
        }
    }
    let upscaler = if hw.rtx {
        why.push("GeForce RTX: DLSS upscaling (in place of FSR 3.1)".to_owned());
        "DLSS"
    } else {
        "FSR"
    };
    let mut frame_rate = "60".to_owned();
    if hw.threads < 12 {
        frame_rate = "40".to_owned();
        why.push(format!(
            "{} processor threads: 40 fps cap (even frame pacing)",
            hw.threads
        ));
    }
    if hw.monitor_height > 0 && hw.monitor_height < 1080 {
        why.push(format!(
            "Monitor {}p: renders at the monitor's size",
            hw.monitor_height
        ));
    }
    why.push("Anti-Lag 2 on, frame generation off, smooth shader compiles".to_owned());
    Auto {
        profile: profile.to_owned(),
        upscaler: format!("{upscaler} {quality}"),
        frame_rate,
        why,
    }
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
    };
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CYSCREEN};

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
        hw.monitor_height = GetSystemMetrics(SM_CYSCREEN).max(0) as u32;
    }
    hw.family = generation(&hw.gpu).to_owned();
    hw.rtx = is_rtx(&hw.gpu);
    hw.threads = std::thread::available_parallelism().map_or(0, |n| n.get() as u32);
    hw.cpu = cpu_name().unwrap_or_default();
    hw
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
    fn rtx_and_laptops() {
        assert!(is_rtx("NVIDIA GeForce RTX 5050"));
        assert!(is_rtx("NVIDIA GeForce RTX 4060 Laptop GPU"));
        assert!(!is_rtx("NVIDIA GeForce GTX 1660 SUPER"));
        assert!(!is_rtx("AMD Radeon RX 9070 XT"));
        assert!(is_laptop("AMD Radeon RX 7600M XT") || is_laptop("AMD Radeon RX 7600 M"));
        assert!(is_laptop("AMD Radeon 890M Graphics"));
        assert!(!is_laptop("AMD Radeon RX 9070 XT"));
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
}
