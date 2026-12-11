//! HDR10 presentation (`VICITY_HDR=1`): queries the host display's HDR luminance
//! via `IDXGIOutput6::GetDesc1` for `XDisplayTryEnableHdrMode` and configures
//! the swap chain color space (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
//!
//! The title states each presented plane's colour space; [`plane_space`] reads
//! it. Told HDR, the title presents its SDR interface first and its HDR scene
//! second, so `crate::host` swaps them and `crate::planes` composes both in
//! linear light: PQ or scRGB becomes PQ for the HDR10 chain, and an SDR plane
//! is placed at paper white. A single PQ 10-bit plane is copied untouched.
//!
//! The output follows the display the window is on ([`Follow`]): Windows HDR
//! switched, the window moved, or another display made the main one changes
//! the chain's colour space and HDR10 metadata. HDR10 metadata carries
//! Rec.2020/D65 and the display's mastering luminances.
//!
//! The settings' `hdr`, `hdr_paper_white` and `hdr_peak_nits` rows (F10 and
//! `settings.ini`) ask for the same things as the variables. A variable
//! wins over its row, and that is decided in one place for all three:
//! `vicity_hle::settings` gives the `ask_*` functions here the variable's
//! value where one is set, else the row's. What was asked is then taken
//! first for all three ([`hdr_wanted`], [`nits_wanted`]); the variable is
//! read here only with nothing asked (a value the settings do not take).
//! That rule is ported from larp (GPL-3.0-or-later), commits be515ff and
//! 0154d7f.
//!
//! Ported from a GPL-3.0-or-later project.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_FORMAT, DXGI_FORMAT_R10G10B10A2_UNORM,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_HDR_METADATA_HDR10, DXGI_HDR_METADATA_TYPE_HDR10, DXGI_OUTPUT_DESC1,
    IDXGIFactory1, IDXGIOutput6, IDXGISwapChain3, IDXGISwapChain4,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::core::Interface;

static HDR_ACTIVE: AtomicBool = AtomicBool::new(false);

/// What the settings ask of HDR10 output: 0 nothing, 1 off, 2 on.
static HDR_ASKED: AtomicU8 = AtomicU8::new(0);
/// The paper white the settings ask for, as an `f32`'s bits; 0 nothing.
static PAPER_WHITE_ASKED: AtomicU32 = AtomicU32::new(0);
/// The peak luminance the settings ask for, as an `f32`'s bits; 0 nothing
/// (the display's own).
static MAX_NITS_ASKED: AtomicU32 = AtomicU32::new(0);

const PAPER_WHITE_RANGE: (f32, f32) = (80.0, 500.0);
const MAX_NITS_RANGE: (f32, f32) = (200.0, 10_000.0);
/// The paper white with nothing asked and no variable.
const PAPER_WHITE_DEFAULT: f32 = 150.0;

/// The settings' `hdr` row: on, off, or `None` for the default (the
/// variable, else off). Read once, when the title asks for HDR mode
/// ([`display_info`]), so it is for the next start; the settings ask before
/// a title thread runs.
pub fn ask_hdr(on: Option<bool>) {
    HDR_ASKED.store(
        match on {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        Ordering::Relaxed,
    );
}

/// The settings' `hdr_paper_white` row, in nits; `None` for the default
/// (the variable, else 150). Live: read at every present.
pub fn ask_paper_white(nits: Option<f32>) {
    PAPER_WHITE_ASKED.store(asked_bits(nits, PAPER_WHITE_RANGE), Ordering::Relaxed);
}

/// The settings' `hdr_peak_nits` row: the peak luminance the title is told
/// the display has, which its own tone mapping aims at; `None` for the
/// display's own (the variable, else what DXGI reports). Read once
/// ([`display_info`]), so it is for the next start.
pub fn ask_max_nits(nits: Option<f32>) {
    MAX_NITS_ASKED.store(asked_bits(nits, MAX_NITS_RANGE), Ordering::Relaxed);
}

/// A value asked for as kept in its atomic: within `range`, 0 for none or
/// one that is not a number.
fn asked_bits(nits: Option<f32>, range: (f32, f32)) -> u32 {
    match nits {
        Some(v) if v.is_finite() => v.clamp(range.0, range.1).to_bits(),
        _ => 0,
    }
}

/// What [`asked_bits`] kept.
fn asked_nits(bits: u32) -> Option<f32> {
    (bits != 0).then(|| f32::from_bits(bits))
}

/// A number of nits: what the settings ask (the variable's value where one
/// is set, else the row's), else the variable as read here, as
/// [`hdr_wanted`] decides on and off.
fn nits_wanted(asked: Option<f32>, env: Option<f32>) -> Option<f32> {
    asked.or(env)
}

/// Whether HDR10 output is on: what the settings ask (0 nothing, 1 off,
/// 2 on), else the variable.
fn hdr_wanted(asked: u8, env_on: bool) -> bool {
    match asked {
        1 => false,
        2 => true,
        _ => env_on,
    }
}

/// A number of nits a variable gives: none for one that is not a number,
/// else the number within `range`.
fn env_nits(value: Option<&str>, range: (f32, f32)) -> Option<f32> {
    value
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|n| n.clamp(range.0, range.1))
}

/// A plane colour space the title's present call did not give us (or one we
/// could not read).
pub const UNKNOWN_SPACE: u32 = u32::MAX;

/// How a presented plane is read, in the plane pass's numeric codes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Space {
    /// Gamma 2.2 on Rec.709 primaries (SDR).
    Gamma22 = 0,
    /// Linear light on Rec.709 primaries, 1.0 = 80 nits (scRGB).
    Linear709 = 1,
    /// PQ on Rec.2020 primaries (HDR10).
    Pq2020 = 2,
    /// Linear light on Rec.709 primaries, 1.0 = paper white. What a sampler
    /// hands back for an sRGB view the hardware has already decoded.
    LinearPaper = 3,
}

/// What the plane pass writes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Out {
    /// PQ on Rec.2020 primaries, for the HDR10 swap chain.
    Pq = 1,
    /// Gamma 2.2 on Rec.709 primaries, for an SDR swap chain: the way down
    /// for a title told HDR when the output is not HDR10.
    Sdr = 2,
}

/// A display's HDR luminance in nits: minimum, maximum and full-frame maximum.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Display {
    pub min_nits: f32,
    pub max_nits: f32,
    pub max_full_frame_nits: f32,
}

impl Display {
    fn from_nits([min_nits, max_nits, max_full_frame_nits]: [f32; 3]) -> Display {
        Display { min_nits, max_nits, max_full_frame_nits }
    }
}

/// Whether HDR10 output was opted in, by the settings' `hdr` row or
/// `VICITY_HDR=1` (the variable through the settings, or read here with
/// nothing asked).
pub fn hdr_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    let env_on = *ON.get_or_init(|| std::env::var("VICITY_HDR").is_ok_and(|v| asked_on(&v)));
    hdr_wanted(HDR_ASKED.load(Ordering::Relaxed), env_on)
}

/// Whether a `VICITY_HDR` value asks for HDR: `1`, with spaces around it left
/// out (`set VICITY_HDR=1 && vicity-engine.exe` in cmd leaves `1 `).
fn asked_on(value: &str) -> bool {
    value.trim() == "1"
}

/// Whether the swap chain is currently presenting in HDR10 (PQ / BT.2020).
pub fn hdr_active() -> bool {
    HDR_ACTIVE.load(Ordering::Relaxed)
}

/// SDR UI paper white brightness in nits on an HDR10 output: what the
/// settings ask (the `hdr_paper_white` row, or `VICITY_HDR_PAPER_WHITE`
/// through it), else the variable (80..=500), else 150.
pub fn paper_white() -> f32 {
    static NITS: OnceLock<Option<f32>> = OnceLock::new();
    let env = *NITS.get_or_init(|| env_nits(std::env::var("VICITY_HDR_PAPER_WHITE").ok().as_deref(), PAPER_WHITE_RANGE));
    nits_wanted(asked_nits(PAPER_WHITE_ASKED.load(Ordering::Relaxed)), env).unwrap_or(PAPER_WHITE_DEFAULT)
}

fn output_desc() -> Option<DXGI_OUTPUT_DESC1> {
    // SAFETY: plain factory creation; the factory is live for the walk.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1().ok()? };
    let found = outputs(&factory);
    // An HDR output wins over an SDR one; among HDR outputs, the brightest.
    if let Some(desc) = found
        .iter()
        .filter(|desc| desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
        .max_by(|a, b| a.MaxLuminance.total_cmp(&b.MaxLuminance))
        .cloned()
    {
        return Some(desc);
    }
    found.into_iter().next()
}

/// Host display HDR luminance `[min, max, max_full_frame]` in nits when
/// `VICITY_HDR=1` and the Windows display is in HDR mode.
pub fn display_info() -> Option<[f32; 3]> {
    static INFO: OnceLock<Option<[f32; 3]>> = OnceLock::new();
    *INFO.get_or_init(|| {
        if !hdr_enabled() {
            return None;
        }
        let Some(d) = output_desc() else {
            tracing::warn!("HDR: could not query DXGI output; falling back to SDR");
            return None;
        };
        tracing::info!(
            asked_by = if HDR_ASKED.load(Ordering::Relaxed) == 2 { "the settings (the hdr row, or VICITY_HDR through it)" } else { "VICITY_HDR" },
            color_space = d.ColorSpace.0,
            min_nits = d.MinLuminance,
            max_nits = d.MaxLuminance,
            max_full_nits = d.MaxFullFrameLuminance,
            "HDR display output queried via DXGI"
        );
        if d.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
            tracing::warn!(
                color_space = d.ColorSpace.0,
                "HDR: Windows display is not in HDR mode; falling back to SDR"
            );
            return None;
        }
        let env_max = env_nits(std::env::var("VICITY_HDR_MAX_NITS").ok().as_deref(), MAX_NITS_RANGE);
        let override_max = nits_wanted(asked_nits(MAX_NITS_ASKED.load(Ordering::Relaxed)), env_max);
        let min = if d.MinLuminance > 0.0 && d.MinLuminance.is_finite() {
            d.MinLuminance
        } else {
            0.001
        };
        let mut max = if d.MaxLuminance > 100.0 && d.MaxLuminance.is_finite() {
            d.MaxLuminance
        } else {
            1000.0
        };
        let mut max_full = if d.MaxFullFrameLuminance > 100.0 && d.MaxFullFrameLuminance.is_finite() {
            d.MaxFullFrameLuminance
        } else {
            max
        };
        if let Some(m) = override_max {
            max = m;
            max_full = max_full.min(m);
        }
        Some([min, max, max_full])
    })
}

/// The display that was read at the start, when it was in HDR: what the title
/// was told and what the first swap chain was set up for.
fn start_display() -> Option<Display> {
    display_info().map(Display::from_nits)
}

/// Whether the title was told HDR is on at the start.
pub fn title_hdr() -> bool {
    start_display().is_some()
}

fn luminances(desc: &DXGI_OUTPUT_DESC1) -> Display {
    let max = if desc.MaxLuminance.is_finite() && desc.MaxLuminance > 0.0 {
        desc.MaxLuminance
    } else {
        1000.0
    };
    let min = if desc.MinLuminance.is_finite() {
        desc.MinLuminance.clamp(0.0, max)
    } else {
        0.0
    };
    let full = if desc.MaxFullFrameLuminance.is_finite() {
        desc.MaxFullFrameLuminance.clamp(0.0, max)
    } else {
        0.0
    };
    Display { min_nits: min, max_nits: max, max_full_frame_nits: full }
}

fn outputs(factory: &IDXGIFactory1) -> Vec<DXGI_OUTPUT_DESC1> {
    let mut found = Vec::new();
    let mut adapter_index = 0;
    // SAFETY: the factory is live for the whole walk.
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(adapter_index) } {
        adapter_index += 1;
        let mut output_index = 0;
        // SAFETY: the adapter is live for the whole walk.
        while let Ok(output) = unsafe { adapter.EnumOutputs(output_index) } {
            output_index += 1;
            let Ok(output6) = output.cast::<IDXGIOutput6>() else { continue };
            // SAFETY: the output is live and the call fills a value we own.
            if let Ok(desc) = unsafe { output6.GetDesc1() } {
                found.push(desc);
            }
        }
    }
    found
}

/// The output that shows `monitor`, else the one at desktop (0,0), else the
/// first found.
fn output_for_monitor(factory: &IDXGIFactory1, monitor: HMONITOR) -> Option<DXGI_OUTPUT_DESC1> {
    let found = outputs(factory);
    let pick = found
        .iter()
        .position(|desc| !monitor.0.is_null() && desc.Monitor == monitor)
        .or_else(|| {
            found.iter().position(|desc| {
                let r = desc.DesktopCoordinates;
                r.left <= 0 && 0 < r.right && r.top <= 0 && 0 < r.bottom
            })
        })
        .or_else(|| (!found.is_empty()).then_some(0))?;
    found.into_iter().nth(pick)
}

/// How often the window's display is looked at, in presents.
const FOLLOW_EVERY: u32 = 32;

/// Follows the display the window is on, so Windows HDR being switched off,
/// the window moving to another monitor, or another display being made the
/// main one is noticed after the start.
pub struct Follow {
    factory: Option<IDXGIFactory1>,
    monitor: Option<HMONITOR>,
    presents: u32,
    state: Option<(bool, Display)>,
    said_restart: bool,
}

impl Follow {
    pub fn new() -> Follow {
        Follow { factory: None, monitor: None, presents: 0, state: None, said_restart: false }
    }

    /// The last state read, if there is one.
    pub fn current(&self) -> Option<(bool, Display)> {
        self.state
    }

    /// Looks at the display `hwnd` is on on the first present and every
    /// `FOLLOW_EVERY`th after. Returns the new state when it differs.
    pub fn check(&mut self, hwnd: HWND) -> Option<(bool, Display)> {
        let due = self.presents % FOLLOW_EVERY == 0;
        // (FOLLOW_EVERY divides 2^32, so the count keeps its rhythm when it wraps.)
        self.presents = self.presents.wrapping_add(1);
        if !due || hwnd.0.is_null() {
            return None;
        }
        // SAFETY: a window of this process; the call only answers, and
        // nearest always names a monitor.
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        // Only a move to another monitor is looked at: with an HDR swap chain the factory reads as not current
        // at every check, and making a factory and walking every output on the present thread each time was a
        // regular frame-time spike (HDR on, 07.1). The title takes HDR at its start anyway.
        if self.monitor == Some(monitor) {
            return None;
        }
        // SAFETY: plain queries of our own objects; plain factory creation.
        if self.factory.as_ref().is_none_or(|factory| !unsafe { factory.IsCurrent() }.as_bool()) {
            self.factory = unsafe { CreateDXGIFactory1().ok() };
        }
        let factory = self.factory.as_ref()?;
        let desc = output_for_monitor(factory, monitor)?;
        self.monitor = Some(monitor);
        let hdr10 = desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
        let shown = luminances(&desc);
        if !title_hdr() && hdr10 && !self.said_restart {
            self.said_restart = true;
            tracing::info!("HDR: this display reports HDR10 now, but the title was told SDR at the start; start again for HDR");
        }
        let changed = self.state != Some((hdr10, shown));
        self.state = Some((hdr10, shown));
        if changed {
            tracing::info!(
                hdr10,
                min_nits = shown.min_nits,
                max_nits = shown.max_nits,
                max_full_nits = shown.max_full_frame_nits,
                "HDR: the window's display"
            );
        }
        changed.then_some((hdr10, shown))
    }
}

/// The colour space a presented plane is in. The word the title states for
/// the plane in its present call decides; the format decides only for a word
/// we do not know.
///
/// The words are `DXGI_COLOR_SPACE_TYPE`: 0 full-range G22 709, 1 scRGB,
/// 2 studio-range G22 709, 12 full-range G2084 2020, 14 studio-range G2084
/// 2020. `told_hdr` is whether the title was told HDR is on, which is what
/// lets a 10-bit plane without a readable word be read as PQ.
pub fn plane_space(colour_space: u32, format: DXGI_FORMAT, told_hdr: bool) -> Space {
    match colour_space {
        12 | 14 => Space::Pq2020,
        1 => Space::Linear709,
        0 | 2 => {
            // The pair a misread word would give: an HDR format called SDR.
            // Said once, because it would mean the word is read from the
            // wrong place (`crate::queue`'s 72-byte plane).
            if told_hdr && matches!(format.0, 9 | 10 | 23..=26) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    tracing::warn!(
                        format = format.0,
                        colour_space,
                        "HDR: the title was told HDR and presents this plane as SDR; read as it says"
                    );
                });
            }
            Space::Gamma22
        }
        // No word we know: the format is all there is to go by.
        _ => match format.0 {
            9 | 10 | 26 => Space::Linear709,
            23..=25 if told_hdr => Space::Pq2020,
            _ => Space::Gamma22,
        },
    }
}

/// Whether the two planes of a present came in the order the title uses with
/// HDR: its SDR interface first and its HDR scene second. The scene has to go
/// to the bottom, so the caller swaps the planes when this is true.
pub fn scene_second(base: Space, over: Space) -> bool {
    matches!(over, Space::Pq2020 | Space::Linear709)
        && matches!(base, Space::Gamma22 | Space::LinearPaper)
}

/// A single plane that can be copied untouched into the HDR10 back buffer.
pub fn passthrough(space: Space, format: DXGI_FORMAT) -> bool {
    space == Space::Pq2020 && matches!(format.0, 23..=25)
}

/// Whether a plane is already HDR light (PQ or scRGB).
pub fn is_hdr_plane(space: Space) -> bool {
    matches!(space, Space::Pq2020 | Space::Linear709)
}

/// ST 2084 (PQ) encoding of linear light at `nits`, as a signal in 0..=1.
pub fn pq_encode_nits(nits: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 4096.0 * 128.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 4096.0 * 32.0;
    const C3: f32 = 2392.0 / 4096.0 * 32.0;
    let y = (nits / 10000.0).clamp(0.0, 1.0);
    let p = y.powf(M1);
    ((C1 + C2 * p) / (1.0 + C3 * p)).powf(M2)
}

/// Puts the swap chain in HDR10 (`hdr10`) or SDR, and sends HDR10's static
/// metadata when it is HDR10. `format` is the buffers' format: only a 10-bit
/// chain can be HDR10.
pub(crate) fn set_swap_chain(
    swap_chain: &IDXGISwapChain3,
    hdr10: bool,
    format: DXGI_FORMAT,
    display: Option<Display>,
) -> bool {
    let want_hdr = hdr10 && format == DXGI_FORMAT_R10G10B10A2_UNORM;
    let cs = if want_hdr {
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
    } else {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
    };
    let ok = unsafe { swap_chain.SetColorSpace1(cs) }.is_ok();
    HDR_ACTIVE.store(want_hdr && ok, Ordering::Relaxed);
    if want_hdr && ok {
        if let Some(display) = display {
            set_metadata(swap_chain, display);
        }
        tracing::info!("swap chain: HDR10 (DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020) active");
    } else {
        if want_hdr {
            tracing::warn!("swap chain: SetColorSpace1(HDR10) failed; presenting SDR");
        } else {
            tracing::info!("swap chain: SDR (DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709) active");
        }
    }
    want_hdr && ok
}

/// Sends HDR10's static metadata: Rec.2020 primaries and D65, the display's
/// mastering luminances, and its peak and full-frame nits.
fn set_metadata(swap_chain: &IDXGISwapChain3, display: Display) {
    let metadata = DXGI_HDR_METADATA_HDR10 {
        RedPrimary: [35400, 14600],
        GreenPrimary: [8500, 39850],
        BluePrimary: [6550, 2300],
        WhitePoint: [15635, 16450],
        MaxMasteringLuminance: display.max_nits.round().clamp(0.0, u32::MAX as f32) as u32,
        MinMasteringLuminance: display.min_nits.round().clamp(0.0, u32::MAX as f32) as u32,
        MaxContentLightLevel: display.max_nits.round().clamp(0.0, u16::MAX as f32) as u16,
        MaxFrameAverageLightLevel: display
            .max_full_frame_nits
            .round()
            .clamp(0.0, u16::MAX as f32) as u16,
    };
    let Ok(chain) = swap_chain.cast::<IDXGISwapChain4>() else {
        tracing::warn!("HDR: this swap chain cannot carry HDR10 metadata");
        return;
    };
    // SAFETY: the struct is plain data and lives through the call.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            std::ptr::from_ref(&metadata).cast::<u8>(),
            std::mem::size_of::<DXGI_HDR_METADATA_HDR10>(),
        )
    };
    // SAFETY: the live swap chain and a struct of the type named.
    if let Err(e) = unsafe { chain.SetHDRMetaData(DXGI_HDR_METADATA_TYPE_HDR10, Some(bytes)) } {
        tracing::warn!(error = %e, "swap chain: HDR10 metadata refused");
    }
}

/// Configures a new or resized swap chain from the display read at the start.
pub(crate) fn apply_swap_chain(swap_chain: &IDXGISwapChain3, format: DXGI_FORMAT) {
    let display = start_display();
    set_swap_chain(swap_chain, display.is_some(), format, display);
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    };

    const R10: DXGI_FORMAT = DXGI_FORMAT_R10G10B10A2_UNORM;
    const R8: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
    const R16F: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;

    #[test]
    fn on_off_paper_white_and_peak_are_decided_the_same_way() {
        // What the settings ask goes first for each (they hand over the
        // variable's value where one is set), the variable read here last.
        assert_eq!(nits_wanted(Some(200.0), Some(150.0)), Some(200.0));
        assert_eq!(nits_wanted(None, Some(150.0)), Some(150.0));
        assert_eq!(nits_wanted(None, None), None);
        assert!(!hdr_wanted(1, true), "the row's off over the variable read here");
        assert!(hdr_wanted(2, false));
        assert!(hdr_wanted(0, true) && !hdr_wanted(0, false), "nothing asked: the variable");
    }

    #[test]
    fn a_value_asked_for_or_given_is_kept_within_its_range_and_none_is_none() {
        assert_eq!(asked_nits(asked_bits(None, PAPER_WHITE_RANGE)), None);
        assert_eq!(asked_nits(asked_bits(Some(f32::NAN), PAPER_WHITE_RANGE)), None);
        assert_eq!(asked_nits(asked_bits(Some(200.0), PAPER_WHITE_RANGE)), Some(200.0));
        assert_eq!(asked_nits(asked_bits(Some(20.0), PAPER_WHITE_RANGE)), Some(80.0));
        assert_eq!(asked_nits(asked_bits(Some(99_999.0), MAX_NITS_RANGE)), Some(10_000.0));
        assert_eq!(env_nits(None, MAX_NITS_RANGE), None);
        assert_eq!(env_nits(Some("bright"), MAX_NITS_RANGE), None);
        assert_eq!(env_nits(Some(" 1450 "), MAX_NITS_RANGE), Some(1450.0));
        assert_eq!(env_nits(Some("50"), MAX_NITS_RANGE), Some(200.0));
        assert_eq!(env_nits(Some("2000"), PAPER_WHITE_RANGE), Some(500.0));
    }

    #[test]
    fn the_paper_white_is_150_with_nothing_asked_or_set_and_follows_the_row_at_once() {
        // `VICITY_HDR_PAPER_WHITE` is not set in the tests.
        if std::env::var_os("VICITY_HDR_PAPER_WHITE").is_some() {
            return;
        }
        ask_paper_white(None);
        assert_eq!(paper_white(), 150.0);
        ask_paper_white(Some(250.0));
        assert_eq!(paper_white(), 250.0);
        ask_paper_white(None);
        assert_eq!(paper_white(), 150.0);
    }

    #[test]
    fn the_hdr_row_is_kept_as_asked() {
        ask_hdr(Some(true));
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 2);
        ask_hdr(Some(false));
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 1);
        ask_hdr(None);
        assert_eq!(HDR_ASKED.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn hdr_is_asked_for_by_1_with_spaces_around_it() {
        for value in ["1", "1 ", " 1", "\t1\r\n"] {
            assert!(asked_on(value), "{value:?} asks for HDR");
        }
        for value in ["", "0", " 0 ", "10", "on"] {
            assert!(!asked_on(value), "{value:?} does not");
        }
    }

    #[test]
    fn a_stated_colour_space_decides_over_the_format() {
        assert_eq!(plane_space(12, R10, true), Space::Pq2020);
        assert_eq!(plane_space(14, R10, true), Space::Pq2020);
        assert_eq!(plane_space(1, R16F, true), Space::Linear709);
        assert_eq!(plane_space(0, R10, true), Space::Gamma22);
        assert_eq!(plane_space(2, R8, false), Space::Gamma22);
    }

    #[test]
    fn an_unknown_word_falls_back_to_the_format() {
        assert_eq!(plane_space(UNKNOWN_SPACE, R16F, true), Space::Linear709);
        assert_eq!(plane_space(UNKNOWN_SPACE, R10, true), Space::Pq2020);
        assert_eq!(plane_space(UNKNOWN_SPACE, R10, false), Space::Gamma22);
        assert_eq!(plane_space(UNKNOWN_SPACE, R8, true), Space::Gamma22);
    }

    #[test]
    fn only_a_pq_10_bit_plane_is_copied_untouched() {
        assert!(passthrough(Space::Pq2020, R10));
        assert!(!passthrough(Space::Pq2020, R8));
        assert!(!passthrough(Space::Linear709, R10));
        assert!(!passthrough(Space::Gamma22, R10));
    }

    #[test]
    fn pq_encoding_ends_and_paper_white_land_where_the_standard_says() {
        assert!(pq_encode_nits(0.0) < 1e-6);
        assert!((pq_encode_nits(10_000.0) - 1.0).abs() < 1e-6);
        let code = pq_encode_nits(203.0) * 1023.0;
        assert!((592.0..=595.0).contains(&code), "203 nits is code {code}");
    }

    #[test]
    fn the_hdr_scene_second_is_what_gets_swapped() {
        assert!(scene_second(Space::Gamma22, Space::Pq2020));
        assert!(scene_second(Space::LinearPaper, Space::Linear709));
        assert!(!scene_second(Space::Pq2020, Space::Gamma22));
        assert!(!scene_second(Space::Gamma22, Space::Gamma22));
        assert!(!scene_second(Space::Pq2020, Space::Linear709));
    }
}
