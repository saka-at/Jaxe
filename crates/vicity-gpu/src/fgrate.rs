//! What frame generation adds to the screen, and the cap it needs there.
//!
//! The window's caption ([`rate`]) and a line every five seconds tell the title's own rate (its presents,
//! counted by `host`'s meter) and, while frame generation runs, the rate with the generated pictures: [`generated`]
//! counts each generated picture whose present succeeded (FSR's and DLSS's frame generation present one each,
//! [`crate::dlssfg`]; XeSS's swap chain says how many pictures a present showed, [`crate::xefg`]). Nothing is
//! multiplied by the chosen factor.
//!
//! A display shows at most its refresh rate. With 2x on a 60 Hz display, 45 frames of the title's make 90 presents,
//! of which the display shows 60 (in a window Windows composes them and the newest at each refresh wins), some
//! generated and some not, unevenly. So while generated pictures are presented and the refresh of the window's
//! display is known, the title's frames are held to refresh / multiplier ([`cap`]: 30 for 2x at 60 Hz, 72 for 2x at
//! 144 Hz), as if a lower `VICITY_FRAME_RATE` were picked, and every picture presented can be shown, evenly.
//! `VICITY_FG_REFRESH_CAP=0` turns that off (on by default).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

/// Generated pictures presented so far.
static GENERATED: AtomicU64 = AtomicU64::new(0);
/// When the last was, in milliseconds since [`epoch`] plus one (0: never).
static LAST_GENERATED: AtomicU64 = AtomicU64::new(0);
/// The multiplier the last generated pictures were presented at (0: none yet): the cap's, steady across frames that
/// are presented without generated pictures (XeSS's own count drops to 0 for such a frame).
static LAST_MULTIPLIER: AtomicU32 = AtomicU32::new(0);
/// The refresh rate of the display the window is on, in millihertz (0: not known).
static REFRESH_MHZ: AtomicU32 = AtomicU32::new(0);

/// The cap holds while a generated picture was presented this recently: frame generation that stopped (switched
/// off, or presenting the title's frames as they are for want of inputs) lets the title's frames go free again.
const RECENT: Duration = Duration::from_secs(2);

fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

/// `pictures` generated pictures were presented (their present calls succeeded), by frame generation that shows each
/// of the title's frames as `multiplier` pictures.
pub(crate) fn generated(pictures: u32, multiplier: u32) {
    if pictures == 0 {
        return;
    }
    GENERATED.fetch_add(u64::from(pictures), Relaxed);
    if multiplier >= 2 {
        LAST_MULTIPLIER.store(multiplier, Relaxed);
    }
    LAST_GENERATED.store(epoch().elapsed().as_millis() as u64 + 1, Relaxed);
}

/// Generated pictures presented so far (read and kept by the reader: nothing here is reset).
pub(crate) fn generated_so_far() -> u64 {
    GENERATED.load(Relaxed)
}

fn generated_recently() -> bool {
    let last = LAST_GENERATED.load(Relaxed);
    // Saturating: another thread may have stored a moment later than this one's.
    last != 0 && (epoch().elapsed().as_millis() as u64 + 1).saturating_sub(last) <= RECENT.as_millis() as u64
}

/// Frame generation runs, or generated pictures were presented lately: the display's refresh is worth following.
pub(crate) fn active() -> bool {
    multiplier() > 1 || generated_recently()
}

/// The pictures shown to each of the title's frames by the frame generation running now (1: none runs).
pub(crate) fn multiplier() -> u32 {
    match crate::dlssfg::generated_each() {
        0 => crate::xefg::shown_each().max(1),
        n => n + 1,
    }
}

/// The refresh rate of the window's display in hertz, if known.
pub(crate) fn refresh_hz() -> Option<f64> {
    match REFRESH_MHZ.load(Relaxed) {
        0 => None,
        mhz => Some(f64::from(mhz) / 1000.0),
    }
}

/// Reads the refresh rate of the display `hwnd` is on (its current mode). Called once a second while frame
/// generation is [`active`]; the driver answers the mode query, which may take a while on some systems.
pub(crate) fn follow_refresh(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MONITORINFOEXW, MonitorFromWindow,
    };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    // SAFETY: plain queries into structures of ours whose sizes are set.
    let hz = unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, std::ptr::from_mut(&mut info).cast::<MONITORINFO>()).as_bool()
            && EnumDisplaySettingsW(windows::core::PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode)
                .as_bool()
        {
            mode.dmDisplayFrequency
        } else {
            0
        }
    };
    let mhz = millihertz(hz);
    if REFRESH_MHZ.swap(mhz, Relaxed) != mhz {
        tracing::info!(
            refresh_hz = f64::from(mhz) / 1000.0,
            "display: the window's display refreshes at this rate (0: not known)"
        );
    }
}

/// A mode's refresh as Windows gives it (whole hertz; 0 and 1 mean the hardware's default, not known) in millihertz:
/// 59, 119 and the like are the 1000/1001 rates (59.94 Hz).
fn millihertz(hz: u32) -> u32 {
    match hz {
        0 | 1 => 0,
        23 | 29 | 47 | 59 | 71 | 89 | 119 | 143 | 239 => ((hz + 1) * 1_000_000).div_ceil(1001),
        hz => hz.saturating_mul(1000),
    }
}

/// `VICITY_FG_REFRESH_CAP`: on unless `0`, `off` or `false`.
fn switched_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("VICITY_FG_REFRESH_CAP")
            .map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false"));
        if !on {
            tracing::info!("frame generation: the title's frames are not held to the display's refresh (VICITY_FG_REFRESH_CAP)");
        }
        on
    })
}

/// The shortest a frame of the title's may take now so that it and its generated pictures fit the display's
/// refresh: `None` while no generated picture is presented, the refresh is not known or the switch is off.
pub(crate) fn cap() -> Option<Duration> {
    if !switched_on() || !generated_recently() {
        return None;
    }
    cap_for(REFRESH_MHZ.load(Relaxed), LAST_MULTIPLIER.load(Relaxed))
}

/// The cap rule: `multiplier` pictures a frame at `refresh_mhz` millihertz take `multiplier / refresh` seconds.
pub(crate) fn cap_for(refresh_mhz: u32, multiplier: u32) -> Option<Duration> {
    (refresh_mhz != 0 && multiplier >= 2)
        .then(|| Duration::from_secs_f64(f64::from(multiplier) * 1000.0 / f64::from(refresh_mhz)))
}

/// Frame generation's part of a second, for the caption and the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Second {
    /// Generated pictures presented a second.
    pub generated: f64,
    /// The pictures each frame of the title's is shown as (1: frame generation is off).
    pub multiplier: u32,
    pub refresh_hz: Option<f64>,
    /// The title's frames are held to the refresh for it ([`cap`]).
    pub held: bool,
}

impl Second {
    /// Frame generation ran in the second, or generated pictures were presented in it.
    pub(crate) fn on(&self) -> bool {
        self.multiplier > 1 || self.generated > 0.0
    }
}

/// The caption's frame rate ([`crate::caption`]): the title's, and with frame generation on, the rate with the
/// generated pictures presented; without it, as short as it always was.
pub(crate) fn rate(fps: f64, fg: &Second) -> String {
    if !fg.on() {
        return format!("{fps:.0} fps");
    }
    if fg.generated <= 0.0 {
        return format!("{fps:.0} fps (frame generation on, none generated)");
    }
    let shown = fps + fg.generated;
    let note = match fg.refresh_hz {
        Some(hz) if fg.held => format!(", held to the {hz:.0} Hz display"),
        Some(hz) if shown > hz * 1.03 => format!(", over the {hz:.0} Hz display"),
        _ => String::new(),
    };
    format!("{fps:.0} fps ({shown:.0} with frame generation{note})")
}

/// The text the caption's short form (`VICITY_CAPTION=short`) puts after the window's own: [`rate`], the milliseconds
/// and draws a frame.
#[cfg(test)]
pub(crate) fn caption(fps: f64, ms: f64, draws: f64, fg: &Second) -> String {
    format!(" | ViCity {} {ms:.1} ms/frame {draws:.0} draws/frame", rate(fps, fg))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fg(generated: f64, multiplier: u32, refresh_hz: Option<f64>, held: bool) -> Second {
        Second { generated, multiplier, refresh_hz, held }
    }

    #[test]
    fn caption_without_frame_generation_is_as_before() {
        assert_eq!(caption(44.6, 22.4, 6000.0, &fg(0.0, 1, Some(60.0), false)), " | ViCity 45 fps 22.4 ms/frame 6000 draws/frame");
    }

    #[test]
    fn caption_counts_generated_pictures_not_the_factor() {
        // 30 of the title's and 30 generated, held for a 60 Hz display.
        assert_eq!(
            caption(30.0, 33.3, 6000.0, &fg(30.0, 2, Some(60.0), true)),
            " | ViCity 30 fps (60 with frame generation, held to the 60 Hz display) 33.3 ms/frame 6000 draws/frame"
        );
        // Over the display: 45 + 44 presented on 60 Hz.
        assert_eq!(
            caption(45.0, 22.2, 6000.0, &fg(44.0, 2, Some(60.0), false)),
            " | ViCity 45 fps (89 with frame generation, over the 60 Hz display) 22.2 ms/frame 6000 draws/frame"
        );
        // Half the frames generated to: 45 + 20, not 90.
        assert_eq!(
            caption(45.0, 22.2, 10.0, &fg(20.0, 2, None, false)),
            " | ViCity 45 fps (65 with frame generation) 22.2 ms/frame 10 draws/frame"
        );
        // On, nothing generated (no camera, no inputs): said.
        assert_eq!(
            caption(45.0, 22.2, 10.0, &fg(0.0, 2, Some(60.0), false)),
            " | ViCity 45 fps (frame generation on, none generated) 22.2 ms/frame 10 draws/frame"
        );
    }

    #[test]
    fn cap_is_refresh_over_multiplier() {
        assert_eq!(cap_for(0, 2), None);
        assert_eq!(cap_for(60_000, 1), None);
        assert_eq!(cap_for(60_000, 2), Some(Duration::from_secs_f64(2.0 / 60.0)));
        assert_eq!(cap_for(144_000, 2).map(|d| (1.0 / d.as_secs_f64()).round()), Some(72.0));
        assert_eq!(cap_for(120_000, 4).map(|d| (1.0 / d.as_secs_f64()).round()), Some(30.0));
        // 59.94 Hz: 29.97 frames a second, a little longer than a 30th.
        let ntsc = cap_for(millihertz(59), 2).unwrap();
        assert!(ntsc > Duration::from_micros(33_333) && ntsc < Duration::from_micros(33_400), "{ntsc:?}");
    }

    #[test]
    fn refresh_in_millihertz() {
        assert_eq!(millihertz(0), 0);
        assert_eq!(millihertz(1), 0);
        assert_eq!(millihertz(60), 60_000);
        assert_eq!(millihertz(59), 59_941);
        assert_eq!(millihertz(144), 144_000);
    }

    #[test]
    fn generated_counts_and_is_recent() {
        let before = generated_so_far();
        generated(0, 2);
        assert_eq!(generated_so_far(), before);
        generated(3, 4);
        assert!(generated_so_far() >= before + 3);
        assert!(generated_recently());
    }
}
