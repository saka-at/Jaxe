//! DualSense audio haptics: the title's haptic sounds played on the
//! DualSense's actuators through the controller's USB audio device.
//!
//! `VICITY_DS_HAPTICS`: unset (or `auto`) on when a DualSense is connected
//! as the game starts (then also after it is unplugged and plugged back),
//! `0` off, `1` on whether or not one is seen (for a pad connected later).
//! In auto without a DualSense at the start nothing is placed at all.
//! `VICITY_HAPTICS_GAIN_DB` (default 8) sets the gain, `VICITY_HAPTICS_LOG=1`
//! logs levels every few seconds.
//!
//! Sounds meant for the pad's actuators carry the effect route both builds'
//! mixers send to the `PadHaptics` mix group, one of the title's software
//! submixes: per channel a buffer of 256 floats each mixer frame (pointers
//! at group+0x670, channel count at group+0x7d0). The PS5 build hands that
//! stereo submix to its pad's haptics port; the Xbox build makes the same
//! group but gives it no output, so it reaches no speaker.
//!
//! A detour in front of the mixer's per-group output step (run on the
//! title's mixer thread once per frame for each live group) copies that
//! group's two channels into a ring. A thread of ours plays the ring on
//! channels 3 and 4 (the actuators) of the controller's own 4-channel USB
//! audio endpoint ("Speakers (DualSense Wireless Controller)"), found by its
//! name, through WASAPI in shared mode; channels 1 and 2 (the pad's speaker)
//! stay silent. Nothing else is opened or changed: the default playback
//! device stays the user's. Over Bluetooth the pad has no such endpoint
//! (Windows does not expose its audio there), so this plays nothing.
//!
//! Gain: the title gives haptics +14 dB on PC with a PS5 controller and +20
//! dB on the PS5; the Xbox build applies neither. In play the group peaks
//! around -5 dBFS, so +14 clips the loudest events; +8 is the reference's
//! choice on a wired pad.
//!
//! Ported from LarpCity (`larp-hle` `gameinput/haptics.rs`, itself from
//! lobomfz/VIctory-xmem#273, `haptics.rs`), GPL-3.0-or-later like this
//! crate. Series 1.0.2.1 offsets; another build's code is left alone.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

/// The mixer's per-group output step (title offset) and its first
/// instructions (`push rsi; push rdi; push rbx; sub rsp, 0xa0`), which the
/// detour displaces.
const OUTPUT_STEP: usize = 0x4E5_9960;
const OUTPUT_PROLOGUE: [u8; 10] = [0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xA0, 0x00, 0x00, 0x00];
/// The mix group manager (a pointer, title offset) and the `PadHaptics`
/// group's index (u16, title offset).
const MANAGER: usize = 0xA92_4088;
const PAD_HAPTICS_ID: usize = 0xAA3_6944;
/// In the manager: group count (u32) and the groups (pointer).
const GROUP_COUNT: usize = 0x14;
const GROUPS: usize = 0x18;
const GROUP_SIZE: usize = 0x820;
/// In a group: channel buffer pointers and channel count.
const GROUP_BUFFERS: usize = 0x670;
const GROUP_CHANNELS: usize = 0x7D0;

/// Samples per channel in a mixer frame.
const FRAME: usize = 256;
/// The mixer's and the controller's rate.
const RATE: u32 = 48_000;
/// Ring capacity in stereo samples (~85 ms); older audio is dropped beyond it.
const RING: usize = 4096;
/// Most samples kept waiting for the player (~43 ms).
const BACKLOG: usize = 2048;
const DEFAULT_GAIN_DB: f32 = 8.0;

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
static PLAYER_STARTED: AtomicBool = AtomicBool::new(false);
/// The player has the endpoint open: only then does the hook copy frames.
static PLAYING: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);
static LOG: AtomicBool = AtomicBool::new(false);
/// Linear gain, as f32 bits.
static GAIN: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Setting {
    Off,
    Auto,
    On,
}

fn parse_setting(raw: Option<&str>) -> Setting {
    let Some(value) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return Setting::Auto;
    };
    let is = |word: &str| value.eq_ignore_ascii_case(word);
    if value == "0" || is("off") || is("false") || is("no") {
        Setting::Off
    } else if value == "1" || is("on") || is("true") || is("yes") {
        Setting::On
    } else {
        Setting::Auto
    }
}

/// Stereo samples from the mixer to the player.
struct Ring {
    data: Box<[[f32; 2]]>,
    start: usize,
    len: usize,
    /// For the log: mixer frames seen, samples dropped, peak before gain.
    frames: u64,
    dropped: u64,
    peak: f32,
}

impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            data: vec![[0.0; 2]; capacity].into_boxed_slice(),
            start: 0,
            len: 0,
            frames: 0,
            dropped: 0,
            peak: 0.0,
        }
    }

    fn push(&mut self, left: &[f32], right: &[f32]) {
        let cap = self.data.len();
        for (&l, &r) in left.iter().zip(right) {
            if self.len == cap {
                self.start = (self.start + 1) % cap;
                self.len -= 1;
                self.dropped += 1;
            }
            self.data[(self.start + self.len) % cap] = [l, r];
            self.len += 1;
            self.peak = self.peak.max(l.abs()).max(r.abs());
        }
        self.frames += 1;
    }

    /// Takes up to `out.len()` samples; returns how many.
    fn pop_into(&mut self, out: &mut [[f32; 2]]) -> usize {
        let n = out.len().min(self.len);
        let cap = self.data.len();
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = self.data[(self.start + i) % cap];
        }
        self.start = (self.start + n) % cap;
        self.len -= n;
        n
    }

    /// Drops the oldest samples beyond `max`, so latency stays bounded when
    /// the mixer runs a little faster than the controller.
    fn trim(&mut self, max: usize) {
        if self.len > max {
            let extra = self.len - max;
            self.start = (self.start + extra) % self.data.len();
            self.len = max;
            self.dropped += extra as u64;
        }
    }

    fn clear(&mut self) {
        self.start = 0;
        self.len = 0;
    }
}

static RING_STATE: Mutex<Option<Ring>> = Mutex::new(None);

fn lock() -> std::sync::MutexGuard<'static, Option<Ring>> {
    RING_STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Writes `samples` (stereo, before gain) into `out`, interleaved for
/// `channels` channels, on channels 3 and 4; every other channel is zero.
/// Fewer than 4 channels: all silence.
fn interleave(samples: &[[f32; 2]], gain: f32, channels: usize, out: &mut [f32]) {
    out.fill(0.0);
    if channels < 4 {
        return;
    }
    for (sample, o) in samples.iter().zip(out.chunks_exact_mut(channels)) {
        o[2] = (sample[0] * gain).clamp(-1.0, 1.0);
        o[3] = (sample[1] * gain).clamp(-1.0, 1.0);
    }
}

fn gain(db: Option<&str>) -> f32 {
    let db = db
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|db| db.is_finite())
        .unwrap_or(DEFAULT_GAIN_DB)
        .clamp(-24.0, 24.0);
    10f32.powf(db / 20.0)
}

/// The `PadHaptics` group, once the title has made it.
///
/// # Safety
/// The title's image is mapped at `base`.
unsafe fn pad_haptics_group(base: usize) -> Option<usize> {
    // SAFETY: globals of the mapped image; the manager and its groups are
    // the title's, alive while its mixer runs.
    unsafe {
        let manager = std::ptr::read_volatile((base + MANAGER) as *const usize);
        if manager == 0 {
            return None;
        }
        let id = std::ptr::read_volatile((base + PAD_HAPTICS_ID) as *const u16);
        let count = std::ptr::read_volatile((manager + GROUP_COUNT) as *const u32);
        let groups = std::ptr::read_volatile((manager + GROUPS) as *const usize);
        (id != 0xFFFF && u32::from(id) < count && groups != 0)
            .then(|| groups + usize::from(id) * GROUP_SIZE)
    }
}

/// In front of the mixer's per-group output step. The step is called with
/// the group in the first argument; the other three register arguments are
/// passed on as they came, whatever they hold.
unsafe extern "system" fn output_step(group: usize, b: usize, c: usize, d: usize) -> usize {
    if PLAYING.load(Ordering::Relaxed) {
        let base = IMAGE.load(Ordering::Relaxed);
        // SAFETY: the title's group, on its mixer thread, after the frame's
        // mix and effects.
        unsafe {
            if pad_haptics_group(base) == Some(group) {
                take(group);
            }
        }
    }
    let original = ORIGINAL.load(Ordering::Relaxed);
    // SAFETY: the detour's copy of the step, set before the detour was.
    let original: unsafe extern "system" fn(usize, usize, usize, usize) -> usize =
        unsafe { std::mem::transmute(original) };
    // SAFETY: forwarded from the title's call.
    unsafe { original(group, b, c, d) }
}

/// Copies the group's frame into the ring; drops it rather than wait when
/// the player holds the ring (the mixer thread never waits on ours).
///
/// # Safety
/// `group` is the title's `PadHaptics` group, during its output step.
unsafe fn take(group: usize) {
    // SAFETY: fields of the title's group; its buffers hold FRAME floats each.
    unsafe {
        let channels = std::ptr::read_volatile((group + GROUP_CHANNELS) as *const u32) as usize;
        if channels == 0 {
            return;
        }
        let buffers = (group + GROUP_BUFFERS) as *const *const f32;
        let left = std::ptr::read_volatile(buffers);
        let right = if channels >= 2 {
            std::ptr::read_volatile(buffers.add(1))
        } else {
            left
        };
        if left.is_null() || right.is_null() {
            return;
        }
        let left = std::slice::from_raw_parts(left, FRAME);
        let right = std::slice::from_raw_parts(right, FRAME);
        if let Ok(mut ring) = RING_STATE.try_lock()
            && let Some(ring) = ring.as_mut()
        {
            ring.push(left, right);
        }
    }
}

#[cfg(windows)]
static WAKE_SEQ: Mutex<u64> = Mutex::new(0);
#[cfg(windows)]
static WAKE: std::sync::Condvar = std::sync::Condvar::new();

#[cfg(windows)]
fn wake_seq() -> u64 {
    *WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(windows)]
fn wake_player() {
    let mut seq = WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *seq = seq.wrapping_add(1);
    WAKE.notify_all();
}

/// Waits `timeout`, less when [`wake_player`] is called after `since` was read.
#[cfg(windows)]
fn wait_for_retry(since: u64, timeout: std::time::Duration) {
    let guard = WAKE_SEQ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _ = WAKE.wait_timeout_while(guard, timeout, |seq| {
        *seq == since && !STOPPING.load(Ordering::Acquire)
    });
}

/// Starts the player thread, once.
#[cfg(windows)]
fn start_player() {
    if STOPPING.load(Ordering::Acquire) || PLAYER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    *lock() = Some(Ring::new(RING));
    if let Err(error) = std::thread::Builder::new()
        .name("DualSense haptics".into())
        .spawn(player::run)
    {
        PLAYER_STARTED.store(false, Ordering::Release);
        tracing::warn!(%error, "haptics: the player thread did not start");
        return;
    }
    tracing::info!(
        gain_db = format_args!(
            "{:.1}",
            20.0 * f32::from_bits(GAIN.load(Ordering::Relaxed)).log10()
        ),
        "haptics: the title's PadHaptics submix goes to a USB DualSense's actuators (VICITY_DS_HAPTICS, VICITY_HAPTICS_GAIN_DB)"
    );
}

/// A PlayStation pad connected after the start ([`super::playstation`]'s
/// scan): starts the player if it was waiting, or has it look for the
/// endpoint now instead of at its next retry.
#[cfg(windows)]
pub(super) fn on_playstation_connected() {
    if HOOKED.load(Ordering::Acquire) && !STOPPING.load(Ordering::Acquire) {
        start_player();
        wake_player();
    }
}

/// Stops the player (the process is ending). Safe to call more than once,
/// and when haptics never started.
#[cfg(windows)]
pub(super) fn stop() {
    STOPPING.store(true, Ordering::Release);
    PLAYING.store(false, Ordering::Release);
    if let Some(ring) = lock().as_mut() {
        ring.clear();
    }
    wake_player();
}

/// Places the detour on the mixer's output step and starts the player when
/// `VICITY_DS_HAPTICS` asks: in auto only with a DualSense connected now, so
/// that nothing of the title's mixer changes for anyone else. Once; before
/// the title runs.
#[cfg(windows)]
pub(super) fn install() {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let setting = parse_setting(std::env::var("VICITY_DS_HAPTICS").ok().as_deref());
    match setting {
        Setting::Off => {
            tracing::debug!("haptics: off (VICITY_DS_HAPTICS=0)");
            return;
        }
        Setting::Auto if !super::playstation::dualsense_present() => {
            tracing::debug!(
                "haptics: off (no DualSense at the start; VICITY_DS_HAPTICS=1 places it anyway)"
            );
            return;
        }
        Setting::Auto | Setting::On => {}
    }
    let Some(base) = crate::runtime::main_image() else {
        return;
    };
    if OUTPUT_STEP + OUTPUT_PROLOGUE.len() > crate::runtime::image_size(base) {
        return;
    }
    LOG.store(
        std::env::var("VICITY_HAPTICS_LOG").is_ok_and(|v| v.trim() == "1"),
        Ordering::Relaxed,
    );
    GAIN.store(
        gain(std::env::var("VICITY_HAPTICS_GAIN_DB").ok().as_deref()).to_bits(),
        Ordering::Relaxed,
    );
    IMAGE.store(base, Ordering::Relaxed);
    // SAFETY: the step's first bytes are whole instructions with no
    // relative operand (compared before anything is written); the hook has
    // the step's register signature; no title code runs yet.
    let placed = unsafe {
        vicity_loader::detour(
            base + OUTPUT_STEP,
            &OUTPUT_PROLOGUE,
            &[],
            output_step as *const () as usize,
            &ORIGINAL,
        )
    };
    if let Err(error) = placed {
        tracing::warn!(%error, "haptics: not placed (another build?)");
        return;
    }
    HOOKED.store(true, Ordering::Release);
    start_player();
}

/// Whether the haptics are playing on a pad's endpoint now (its HID
/// reports then leave the motor bits off while the motors are still).
#[cfg(windows)]
pub(super) fn playing() -> bool {
    PLAYING.load(Ordering::Acquire)
}

/// Plays the ring on the controller's audio endpoint.
#[cfg(windows)]
mod player {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, DEVICE_STATE_ACTIVE, IAudioClient, IAudioRenderClient, IMMDevice,
        IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        STGM_READ,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::core::GUID;

    use super::{BACKLOG, GAIN, LOG, PLAYING, RATE, STOPPING, interleave, lock};

    /// `PKEY_Device_FriendlyName`.
    const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    /// Buffer asked of WASAPI (100 ns units) and how full it is kept (frames).
    const BUFFER_HNS: i64 = 400_000;
    const TARGET_FRAMES: u32 = RATE / 1000 * 25;
    /// How long the player waits before looking for the endpoint again.
    const RETRY: Duration = Duration::from_secs(3);
    /// `WAVE_FORMAT_IEEE_FLOAT` and `WAVE_FORMAT_EXTENSIBLE`.
    const FLOAT_TAG: u16 = 3;
    const EXTENSIBLE_TAG: u16 = 0xFFFE;
    /// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`.
    const FLOAT_SUBTYPE: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

    pub(super) fn run() {
        // SAFETY: COM on this thread of ours.
        if let Err(error) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            tracing::warn!(%error, "haptics: no COM; not played");
            return;
        }
        let mut announced = false;
        while !STOPPING.load(Ordering::Acquire) {
            let since = super::wake_seq();
            // SAFETY: COM calls with parameters built here.
            match unsafe { find() } {
                Ok(Some((device, name))) => {
                    announced = false;
                    // SAFETY: as above.
                    let played = unsafe { play(&device, &name) };
                    PLAYING.store(false, Ordering::Release);
                    if let Err(error) = played
                        && !STOPPING.load(Ordering::Acquire)
                    {
                        tracing::info!(%error, "haptics: playback stopped; looking for the controller again");
                    }
                }
                Ok(None) if !announced => {
                    tracing::info!(
                        "haptics: no 4-channel DualSense audio endpoint (it needs USB); looking again every few seconds"
                    );
                    announced = true;
                }
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "haptics: could not list audio endpoints"),
            }
            if let Some(ring) = lock().as_mut() {
                ring.clear();
            }
            if STOPPING.load(Ordering::Acquire) {
                break;
            }
            super::wait_for_retry(since, RETRY);
        }
    }

    /// Whether an endpoint's name is the controller's.
    pub(super) fn is_dualsense(name: &str) -> bool {
        name.contains("DualSense") || name.contains("Wireless Controller")
    }

    /// The first candidate named as the controller whose mix format has 4
    /// channels; others are skipped, and so is one whose probe fails (a
    /// stale or asleep endpoint, a DualShock 4's 2-channel one).
    pub(super) fn select<D, E, I, F>(candidates: I, mut channels: F) -> Option<(D, String)>
    where
        I: IntoIterator<Item = (D, String)>,
        F: FnMut(&D) -> Result<u16, E>,
        E: std::fmt::Display,
    {
        for (device, name) in candidates {
            if !is_dualsense(&name) {
                continue;
            }
            match channels(&device) {
                Ok(4) => return Some((device, name)),
                Ok(count) => tracing::debug!(name, count, "haptics: not a 4-channel endpoint"),
                Err(error) => tracing::debug!(name, %error, "haptics: endpoint unavailable"),
            }
        }
        None
    }

    /// The controller's render endpoint, by its name, with 4 channels.
    unsafe fn find() -> windows::core::Result<Option<(IMMDevice, String)>> {
        // SAFETY: COM calls with parameters built here; the property and the
        // mix format are read, then freed.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let count = list.GetCount()?;
            let mut candidates = Vec::with_capacity(count as usize);
            for i in 0..count {
                let Ok(device) = list.Item(i) else {
                    continue;
                };
                let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                    continue;
                };
                let Ok(mut value) = store.GetValue(&FRIENDLY_NAME) else {
                    continue;
                };
                let inner = &value.Anonymous.Anonymous;
                let name = if inner.vt == VT_LPWSTR && !inner.Anonymous.pwszVal.is_null() {
                    inner.Anonymous.pwszVal.to_string().unwrap_or_default()
                } else {
                    String::new()
                };
                let _ = PropVariantClear(&mut value);
                candidates.push((device, name));
            }
            Ok(select(candidates, |device| {
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let format = client.GetMixFormat()?;
                if format.is_null() {
                    return Ok(0);
                }
                let channels = (*format).nChannels;
                CoTaskMemFree(Some(format as *const _));
                Ok::<u16, windows::core::Error>(channels)
            }))
        }
    }

    /// Plays the ring on `device` until it fails (unplugged) or the process
    /// ends. `Ok` when it cannot play this format at all.
    unsafe fn play(device: &IMMDevice, name: &str) -> windows::core::Result<()> {
        // SAFETY: COM calls with parameters built here; the render buffer is
        // written only between `GetBuffer` and `ReleaseBuffer`.
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            if format.is_null() {
                return Ok(());
            }
            let f = *format;
            let float = f.wFormatTag == FLOAT_TAG
                || (f.wFormatTag == EXTENSIBLE_TAG && f.cbSize >= 22 && {
                    // WAVEFORMATEXTENSIBLE: the sub-format GUID at byte 24.
                    (format as *const u8)
                        .add(24)
                        .cast::<GUID>()
                        .read_unaligned()
                        == FLOAT_SUBTYPE
                });
            let channels = usize::from(f.nChannels);
            let (rate, bits) = (f.nSamplesPerSec, f.wBitsPerSample);
            let initialized =
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, BUFFER_HNS, 0, format, None);
            CoTaskMemFree(Some(format as *const _));
            initialized?;
            if !(float && bits == 32 || !float && bits == 16) {
                tracing::warn!(
                    bits,
                    float,
                    "haptics: the controller's format is not 32-bit float or 16-bit; not played"
                );
                return Ok(());
            }
            if rate != RATE {
                tracing::warn!(
                    rate,
                    "haptics: the controller's rate is not 48 kHz; haptics play off pitch"
                );
            }
            let size = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;
            if let Some(ring) = lock().as_mut() {
                ring.clear();
            }
            PLAYING.store(true, Ordering::Release);
            tracing::info!(
                name,
                channels,
                rate,
                bits,
                "haptics: playing on the controller's channels 3 and 4"
            );
            let target = TARGET_FRAMES.min(size);
            let mut samples = vec![[0f32; 2]; size as usize];
            let mut mixed = vec![0f32; size as usize * channels];
            let mut logged = Instant::now();
            let (mut played, mut starved) = (0u64, 0u64);
            let result = loop {
                std::thread::sleep(Duration::from_millis(3));
                if STOPPING.load(Ordering::Acquire) {
                    break Ok(());
                }
                let padding = match client.GetCurrentPadding() {
                    Ok(padding) => padding,
                    Err(error) => break Err(error),
                };
                if padding >= target {
                    continue;
                }
                let want = (target - padding) as usize;
                let log_now =
                    LOG.load(Ordering::Relaxed) && logged.elapsed() >= Duration::from_secs(5);
                let (got, stats) = {
                    let mut guard = lock();
                    let Some(ring) = guard.as_mut() else {
                        break Ok(());
                    };
                    ring.trim(BACKLOG);
                    let got = ring.pop_into(&mut samples[..want]);
                    let stats = (ring.frames, ring.dropped, ring.peak);
                    if log_now {
                        (ring.frames, ring.dropped, ring.peak) = (0, 0, 0.0);
                    }
                    (got, stats)
                };
                // Nothing to play: the endpoint runs dry (it plays silence)
                // rather than add latency ahead of the next haptic sound.
                if got > 0 {
                    let data = match render.GetBuffer(got as u32) {
                        Ok(data) => data,
                        Err(error) => break Err(error),
                    };
                    let gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
                    let out = &mut mixed[..got * channels];
                    interleave(&samples[..got], gain, channels, out);
                    if float {
                        std::ptr::copy_nonoverlapping(out.as_ptr(), data.cast::<f32>(), out.len());
                    } else {
                        let data = std::slice::from_raw_parts_mut(data.cast::<i16>(), out.len());
                        for (d, &s) in data.iter_mut().zip(out.iter()) {
                            *d = (s * 32767.0) as i16;
                        }
                    }
                    if let Err(error) = render.ReleaseBuffer(got as u32, 0) {
                        break Err(error);
                    }
                    played += got as u64;
                } else if padding == 0 {
                    starved += 1;
                }
                if log_now {
                    let secs = logged.elapsed().as_secs_f32();
                    tracing::info!(
                        mixer_frames_per_s = stats.0 as f32 / secs,
                        dropped = stats.1,
                        peak_db = 20.0 * stats.2.max(1e-9).log10(),
                        played_per_s = played as f32 / secs,
                        starved,
                        "haptics: levels"
                    );
                    logged = Instant::now();
                    (played, starved) = (0, 0);
                }
            };
            PLAYING.store(false, Ordering::Release);
            let _ = client.Stop();
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_order_and_drops_the_oldest() {
        let mut r = Ring::new(4);
        r.push(&[1.0, 2.0, 3.0], &[-1.0, -2.0, -3.0]);
        r.push(&[4.0, 5.0], &[-4.0, -5.0]);
        assert_eq!((r.dropped, r.frames, r.peak), (1, 2, 5.0));
        let mut out = [[0.0; 2]; 8];
        assert_eq!(r.pop_into(&mut out), 4);
        assert_eq!(
            out[..4],
            [[2.0, -2.0], [3.0, -3.0], [4.0, -4.0], [5.0, -5.0]]
        );
        assert_eq!(r.pop_into(&mut out), 0);
        r.push(&[1.0, 2.0, 3.0], &[0.0; 3]);
        r.trim(1);
        assert_eq!(r.pop_into(&mut out), 1);
        assert_eq!(out[0], [3.0, 0.0]);
    }

    #[test]
    fn haptics_go_on_channels_3_and_4_only() {
        let mut out = [9.0f32; 8];
        interleave(&[[0.1, -0.2], [0.5, 0.9]], 2.0, 4, &mut out);
        assert_eq!(out, [0.0, 0.0, 0.2, -0.4, 0.0, 0.0, 1.0, 1.0]);
        // Fewer than 4 channels (a pad's speaker alone): silence.
        let mut out = [9.0f32; 4];
        interleave(&[[0.1, 0.2], [0.3, 0.4]], 1.0, 2, &mut out);
        assert_eq!(out, [0.0; 4]);
    }

    #[test]
    fn the_switch_and_the_gain_read_as_documented() {
        assert_eq!(parse_setting(None), Setting::Auto);
        assert_eq!(parse_setting(Some("  ")), Setting::Auto);
        assert_eq!(parse_setting(Some("auto")), Setting::Auto);
        assert_eq!(parse_setting(Some("0 ")), Setting::Off);
        assert_eq!(parse_setting(Some("Off")), Setting::Off);
        assert_eq!(parse_setting(Some("1")), Setting::On);
        assert!((gain(None) - 10f32.powf(0.4)).abs() < 1e-5);
        assert!((gain(Some(" 0 ")) - 1.0).abs() < 1e-6);
        assert!((gain(Some("100")) - 10f32.powf(24.0 / 20.0)).abs() < 1e-3);
        assert!((gain(Some("nan")) - 10f32.powf(0.4)).abs() < 1e-5);
    }

    #[cfg(windows)]
    #[test]
    fn only_the_controllers_4_channel_endpoint_is_picked() {
        assert!(player::is_dualsense(
            "Speakers (DualSense Wireless Controller)"
        ));
        assert!(player::is_dualsense(
            "Speakers (DualSense Edge Wireless Controller)"
        ));
        assert!(!player::is_dualsense("Speakers (Realtek(R) Audio)"));
        let candidates = vec![
            (0u32, "Speakers (Realtek(R) Audio)".to_owned()),
            (1, "Speakers (Wireless Controller)".to_owned()),
            (2, "Headset (Wireless Controller)".to_owned()),
            (3, "Speakers (DualSense Wireless Controller)".to_owned()),
        ];
        let picked = player::select(candidates, |&id| match id {
            1 => Err("AUDCLNT_E_DEVICE_INVALIDATED"),
            2 => Ok(2),
            3 => Ok(4),
            other => panic!("endpoint {other} is not the controller's and is not opened"),
        });
        assert_eq!(
            picked,
            Some((3, "Speakers (DualSense Wireless Controller)".to_owned()))
        );
        let none = player::select(
            vec![(10u32, "Speakers (Wireless Controller)".to_owned())],
            |_| Ok::<_, &str>(2),
        );
        assert_eq!(none, None);
    }

    #[cfg(windows)]
    #[test]
    fn a_connecting_pad_wakes_the_waiting_player() {
        use std::time::{Duration, Instant};
        let since = wake_seq();
        let waker = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            wake_player();
        });
        let started = Instant::now();
        wait_for_retry(since, Duration::from_secs(3));
        assert!(started.elapsed() < Duration::from_millis(500));
        waker.join().unwrap();
    }
}
