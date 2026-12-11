//! The performance panel, in the output's top left corner
//! ([`super::show_card_in_corner`]), a card in the launcher's look
//! ([`super::card`]). F3 (`vicity_hle`'s gameinput) goes through its states:
//! compact, detailed, the frame rate alone, hidden, and around again;
//! `VICITY_PERF_OVERLAY=1` (the launcher's Overlay setting) shows it compact
//! from the start (`detail`: detailed, `fps`: the frame rate alone).
//!
//! Compact, for a player's report: the frame rate of the last second (with the
//! rate frame generation presents at, while it runs, in brackets) and the
//! frame time, the 1% low of the last ten seconds, a graph of the last frames'
//! times, what holds the frame up (the card, a thread of the processor, or
//! neither), the card's memory in use and its budget, the process's memory,
//! the picture's size before and after the upscaler and which upscaler, frame
//! generation, the shaders being compiled, and the release. Detailed adds the
//! processor, the card and the memory sticks, the session's length, the lows
//! of the last minute, the busiest threads, the card's memory by the layer's
//! pools (`crate::hostmem`), ray tracing, Anti-Lag 2 and the profile.
//!
//! Hidden, a present reads one atomic here. Shown, each of the title's frames
//! at the host's present notes its time ([`frame`]); twice a second a thread
//! of its own makes the card anew from counts kept elsewhere: atomics, the
//! frame line's per-second figures ([`second`]) and the system's memory
//! queries. No lock of the submission path is taken, and the present does
//! not wait on the making of the card.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use super::FontWeight as Weight;
use super::card::{Align, Card, Fill, Item, Piece, Theme, mix, piece, text_width, theme};

/// Toggles of the panel so far: its state is the count modulo 4 ([`Mode`]); [`UNREAD`] until the environment was
/// read.
static TOGGLES: AtomicU32 = AtomicU32::new(UNREAD);
const UNREAD: u32 = u32::MAX;

/// What the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Hidden,
    Compact,
    Detailed,
    FpsOnly,
}

impl Mode {
    fn of(toggles: u32) -> Mode {
        match toggles % 4 {
            0 => Mode::Hidden,
            1 => Mode::Compact,
            2 => Mode::Detailed,
            _ => Mode::FpsOnly,
        }
    }
}

/// The state `VICITY_PERF_OVERLAY` starts the panel in: unset, empty or 0 hidden; `detail` detailed; `fps` the
/// frame rate alone; anything else compact.
fn first_state(value: Option<&str>) -> u32 {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("" | "0" | "off") => 0,
        Some("2" | "detail" | "detailed" | "full") => 2,
        Some("3" | "fps") => 3,
        Some(_) => 1,
    }
}

/// [`TOGGLES`], read from the environment the first time.
fn toggles() -> u32 {
    let t = TOGGLES.load(Ordering::Acquire);
    if t != UNREAD {
        return t;
    }
    let first = first_state(std::env::var("VICITY_PERF_OVERLAY").ok().as_deref());
    let _ = TOGGLES.compare_exchange(UNREAD, first, Ordering::AcqRel, Ordering::Acquire);
    TOGGLES.load(Ordering::Acquire)
}

/// Whether the panel shows the threads' figures (compact and detailed): the threads and the card's 3D engine are
/// sampled while it does.
pub(super) fn sampling() -> bool {
    matches!(Mode::of(toggles()), Mode::Compact | Mode::Detailed)
}

/// F3: compact, detailed, the frame rate alone, hidden, and around again.
pub fn toggle() {
    toggles();
    // Under the sampler's lock, so that a card being made as it is hidden is
    // not shown after.
    let _sampler = sampler::lock();
    if Mode::of(TOGGLES.fetch_add(1, Ordering::AcqRel).wrapping_add(1)) == Mode::Hidden {
        super::hide_corner();
    }
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// Pictures a present showed besides the title's own: XeSS frame generation's swap chain adds its generated frames
/// itself, behind the one present call ([`crate::xefg`]), so they are counted here.
pub(crate) fn presented_besides(pictures: u32) {
    PRESENTS.fetch_add(u64::from(pictures), Ordering::Relaxed);
}

/// The frame line's megabytes of title memory a frame copied in its last second, as f32 bits (NaN before the first).
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter).
pub(crate) fn second(copied_mb: f64) {
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
}

pub(crate) use sampler::frame;

mod sampler {
    use std::collections::VecDeque;
    use std::sync::{Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    use super::{AtomicBool, Mode, Ordering, PRESENTS, TOGGLES, toggles};

    /// The frames the graph holds at most.
    pub(super) const GRAPH: usize = 160;
    /// How often the card is made anew.
    const REFRESH: Duration = Duration::from_millis(500);
    /// The frames the lows and the longest frame are of: the last minute's.
    pub(super) const LOWS_OVER_MS: f32 = 60_000.0;
    /// The samples of the presents' count the presented rate is over (the
    /// last second's, at [`REFRESH`]).
    const PRESENT_SAMPLES: usize = 3;

    /// The frames' times, kept while the panel shows.
    pub(super) struct Sampler {
        /// The [`TOGGLES`] it was started at: shown again, it starts anew.
        pub(super) toggles: u32,
        last: Option<Instant>,
        /// The last frames' times, milliseconds, oldest first.
        pub(super) times: VecDeque<f32>,
        /// The times of the last [`LOWS_OVER_MS`] of frames, oldest first,
        /// and their sum.
        pub(super) minute: VecDeque<f32>,
        minute_ms: f32,
    }

    static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);
    /// The thread that makes the card runs.
    static RUNNING: AtomicBool = AtomicBool::new(false);

    pub(super) fn lock() -> MutexGuard<'static, Option<Sampler>> {
        SAMPLER.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One of the title's frames reached the host's present (on either
    /// path): its time is noted, and the thread that makes the card started
    /// if it is not running.
    pub(crate) fn frame() {
        if Mode::of(toggles()) == Mode::Hidden {
            return;
        }
        let now = Instant::now();
        {
            let mut held = lock();
            let t = TOGGLES.load(Ordering::Acquire);
            if Mode::of(t) == Mode::Hidden {
                return;
            }
            if held.as_ref().is_none_or(|s| s.toggles != t) {
                *held = Some(Sampler {
                    toggles: t,
                    last: None,
                    times: VecDeque::with_capacity(GRAPH + 1),
                    minute: VecDeque::new(),
                    minute_ms: 0.0,
                });
            }
            let s = held.as_mut().expect("made above");
            if let Some(last) = s.last {
                let ms = now.duration_since(last).as_secs_f32() * 1000.0;
                s.times.push_back(ms);
                if s.times.len() > GRAPH {
                    s.times.pop_front();
                }
                s.minute.push_back(ms);
                s.minute_ms += ms;
                while s.minute.len() > 1 && s.minute_ms - s.minute[0] >= LOWS_OVER_MS {
                    s.minute_ms -= s.minute.pop_front().unwrap_or(0.0);
                }
            }
            s.last = Some(now);
        }
        if !RUNNING.load(Ordering::Acquire) && RUNNING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            let spawned = std::thread::Builder::new().name("vicity-f3".into()).spawn(refresh);
            if let Err(e) = spawned {
                RUNNING.store(false, Ordering::Release);
                tracing::warn!(error = %e, "performance panel: no thread to make it");
            }
        }
    }

    /// What the card is made from, taken under the lock.
    pub(super) struct Snapshot {
        pub(super) mode: Mode,
        pub(super) times: Vec<f32>,
        pub(super) minute: Vec<f32>,
        /// The rate the swap chain was given pictures at over the last second.
        pub(super) presented: Option<f64>,
    }

    /// Makes the card twice a second while the panel shows, then ends: the
    /// first at once, and soon after a change of state (the sampler is made
    /// anew at the next frame).
    fn refresh() {
        let mut presents: VecDeque<(Instant, u64)> = VecDeque::with_capacity(PRESENT_SAMPLES + 1);
        let mut first = true;
        loop {
            if !first {
                std::thread::sleep(REFRESH);
            }
            first = false;
            let now = Instant::now();
            presents.push_back((now, PRESENTS.load(Ordering::Relaxed)));
            if presents.len() > PRESENT_SAMPLES {
                presents.pop_front();
            }
            let presented = match (presents.front(), presents.back()) {
                (Some(&(t0, c0)), Some(&(t1, c1))) if t1 > t0 => Some((c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64()),
                _ => None,
            };
            let taken = {
                let held = lock();
                let t = TOGGLES.load(Ordering::Acquire);
                held.as_ref().filter(|s| s.toggles == t && Mode::of(t) != Mode::Hidden).map(|s| {
                    (t, Snapshot { mode: Mode::of(t), times: s.times.iter().copied().collect(), minute: s.minute.iter().copied().collect(), presented })
                })
            };
            let Some((t, snapshot)) = taken else {
                if Mode::of(toggles()) == Mode::Hidden {
                    RUNNING.store(false, Ordering::Release);
                    // Shown again between the look above and the store: no frame started another thread.
                    if Mode::of(toggles()) == Mode::Hidden
                        || RUNNING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err()
                    {
                        return;
                    }
                }
                // A new state: its card as soon as the next frame has made its sampler.
                std::thread::sleep(Duration::from_millis(40));
                first = true;
                continue;
            };
            let card = super::card_of(&snapshot);
            // Shown only if the panel was not hidden or moved on meanwhile (the toggle takes this lock).
            let held = lock();
            if TOGGLES.load(Ordering::Acquire) == t && held.is_some() {
                super::super::show_card_in_corner(card);
            }
        }
    }
}

/// The card's sides and its rows' heights, in the layout's pixels.
const PAD: f32 = 14.0;
const ROW: f32 = 19.0;
const LABEL: f32 = 12.5;
const VALUE: f32 = 12.5;

/// A card being laid out from the top down.
struct Layout {
    width: f32,
    y: f32,
    items: Vec<Item>,
    t: &'static Theme,
}

impl Layout {
    fn new(width: f32) -> Layout {
        Layout { width, y: 0.0, items: Vec::new(), t: theme() }
    }

    /// The mark, "ViCity" and the release, then the frame rate large with the frame time at the right.
    fn head(&mut self, s: &Snapshot, figures: &Figures) {
        let t = self.t;
        self.items.push(Item::Mark { x: PAD, y: 12.0, size: 20.0 });
        self.items.push(Item::Text {
            x: PAD + 27.0,
            y: 27.0,
            align: Align::Left,
            max: 0.0,
            pieces: vec![piece("ViCity", 13.0, Weight::Semibold, t.ink)],
        });
        self.items.push(Item::Text {
            x: self.width - PAD,
            y: 27.0,
            align: Align::Right,
            max: self.width - 2.0 * PAD - 80.0,
            pieces: vec![piece(release(), 11.5, Weight::Regular, t.dim)],
        });
        self.y = 68.0;
        self.items.push(Item::Text { x: PAD, y: self.y, align: Align::Left, max: 0.0, pieces: rate_pieces(figures, t, 34.0) });
        if let Some(ms) = figures.mean_ms {
            self.items.push(Item::Text {
                x: self.width - PAD,
                y: self.y,
                align: Align::Right,
                max: 0.0,
                pieces: vec![piece(format!("{ms:.1}"), 16.0, Weight::Semibold, t.ink), piece(" ms", 12.5, Weight::Regular, t.sub)],
            });
        }
        let _ = s;
        self.y += 6.0;
    }

    /// A label at the left and its value at the right.
    fn row(&mut self, label: &str, value: impl Into<String>, colour: [u8; 3]) {
        self.y += ROW;
        let t = self.t;
        let label_w = text_width(&[piece(label, LABEL, Weight::Regular, t.dim)]);
        self.items.push(Item::Text { x: PAD, y: self.y, align: Align::Left, max: 0.0, pieces: vec![piece(label, LABEL, Weight::Regular, t.dim)] });
        self.items.push(Item::Text {
            x: self.width - PAD,
            y: self.y,
            align: Align::Right,
            max: (self.width - 2.0 * PAD - label_w - 10.0).max(40.0),
            pieces: vec![piece(value, VALUE, Weight::Semibold, colour)],
        });
    }

    /// A row of one text in its own colour, indented under the row above.
    fn sub_row(&mut self, left: impl Into<String>, right: impl Into<String>, colour: [u8; 3]) {
        self.y += ROW - 2.0;
        let t = self.t;
        self.items.push(Item::Text {
            x: PAD + 10.0,
            y: self.y,
            align: Align::Left,
            max: self.width * 0.62,
            pieces: vec![piece(left, LABEL - 0.5, Weight::Regular, colour)],
        });
        self.items.push(Item::Text { x: self.width - PAD, y: self.y, align: Align::Right, max: 0.0, pieces: vec![piece(right, VALUE - 0.5, Weight::Regular, t.sub)] });
    }

    /// A section's title, small, in the accent.
    fn section(&mut self, title: &str) {
        self.y += ROW + 6.0;
        self.items.push(Item::Text {
            x: PAD,
            y: self.y,
            align: Align::Left,
            max: 0.0,
            pieces: vec![piece(title.to_uppercase(), 10.5, Weight::Bold, self.t.accent_text)],
        });
        self.y -= 2.0;
    }

    /// A thin bar across the card: the parts laid on its track from the left (each a share of it), and a mark.
    fn meter(&mut self, parts: &[(f32, [u8; 3])], mark: Option<f32>) {
        let (x, w, y, h) = (PAD, self.width - 2.0 * PAD, self.y + 6.0, 5.0);
        self.items.push(Item::Rect { x, y, w, h, r: h / 2.0, fill: Fill::Solid(self.t.track) });
        let mut at = 0.0f32;
        for &(share, colour) in parts {
            let len = (share.clamp(0.0, 1.0 - at)) * w;
            if len >= 0.5 {
                self.items.push(Item::Rect { x: x + at * w, y, w: len, h, r: if at == 0.0 { h / 2.0 } else { 0.0 }, fill: Fill::Solid(colour) });
            }
            at = (at + share).min(1.0);
        }
        if let Some(m) = mark {
            self.items.push(Item::Rect { x: x + m.clamp(0.0, 1.0) * w - 1.0, y: y - 2.0, w: 2.0, h: h + 4.0, r: 0.0, fill: Fill::Solid(self.t.ink) });
        }
        self.y += 8.0;
    }

    /// The last frames' times, a bar each on a faint ground: a hitch (half again as long as the median) in red.
    fn graph(&mut self, times: &[f32]) {
        let (x, w, y, h) = (PAD, self.width - 2.0 * PAD, self.y + 4.0, 34.0);
        let t = self.t;
        self.items.push(Item::Rect { x: x - 4.0, y: y - 3.0, w: w + 8.0, h: h + 6.0, r: 5.0, fill: Fill::Solid(mix(t.plate, t.ink, 0.05)) });
        let mut sorted = times.to_vec();
        sorted.sort_by(f32::total_cmp);
        let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
        let top = sorted.last().copied().unwrap_or(0.0).max(1000.0 / 30.0);
        let bars = times
            .iter()
            .map(|&ms| (ms / top, if ms > 1.5 * median { t.bad } else { mix(t.accent2, t.accent, 0.6) }))
            .collect();
        self.items.push(Item::Bars { x, y, w, h, bars });
        self.y += h + 6.0;
    }

    fn card(mut self) -> Card {
        self.y += 14.0;
        Card { width: self.width, height: self.y, items: self.items }
    }
}

/// The release the launcher names (`VICITY_RELEASE`, from version.txt); a build of the tree without one.
fn release() -> String {
    match std::env::var("VICITY_RELEASE").ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()) {
        Some(v) => format!("v{}", v.trim_start_matches('v')),
        None => "dev build".to_owned(),
    }
}

/// The figures of a snapshot: the last second's rate and mean frame time, and the presented rate while frame
/// generation runs.
struct Figures {
    rate: Option<f32>,
    mean_ms: Option<f32>,
    presented: Option<f64>,
}

fn figures(s: &Snapshot) -> Figures {
    let (mut n, mut sum) = (0u32, 0.0f32);
    for &ms in s.times.iter().rev() {
        if sum >= 1000.0 {
            break;
        }
        (n, sum) = (n + 1, sum + ms);
    }
    // DLSS or FSR frame generation (`dlssfg`), or XeSS's while it generates.
    let each = crate::dlssfg::generated_each().max(crate::xefg::status().map_or(0, |(_, n)| n.saturating_sub(1)));
    Figures {
        rate: (n > 0).then(|| n as f32 * 1000.0 / sum),
        mean_ms: (n > 0).then(|| sum / n as f32),
        presented: s.presented.filter(|_| each > 0),
    }
}

/// "62 fps (124)": the rate large, "fps", and in brackets what the swap chain was given while frame generation runs.
fn rate_pieces(f: &Figures, t: &Theme, size: f32) -> Vec<Piece> {
    let mut v = vec![
        piece(f.rate.map_or("-".to_owned(), |r| format!("{r:.0}")), size, Weight::Bold, t.ink),
        piece(" fps", size * 0.42, Weight::Semibold, t.sub),
    ];
    if let Some(shown) = f.presented {
        v.push(piece(format!("  {shown:.0}"), size * 0.5, Weight::Semibold, t.good));
        v.push(piece(" shown", size * 0.36, Weight::Regular, t.good));
    }
    v
}

/// The mean of the slowest `share` of `times` (at least one frame), as a rate and a time; `None` under 100 frames.
fn low(times: &[f32], share: f32) -> Option<(f32, f32)> {
    if times.len() < 100 {
        return None;
    }
    let mut slowest = times.to_vec();
    slowest.sort_by(|a, b| b.total_cmp(a));
    let k = ((slowest.len() as f32 * share).ceil() as usize).max(1);
    let ms = slowest[..k].iter().sum::<f32>() / k as f32;
    Some((1000.0 / ms.max(0.001), ms))
}

fn rate_and_time((rate, ms): (f32, f32)) -> String {
    format!("{rate:.0} fps  {ms:.1} ms")
}

/// The frames of the last `ms` of `times` (newest last).
fn last_ms(times: &[f32], ms: f32) -> &[f32] {
    let mut sum = 0.0;
    let mut from = times.len();
    while from > 0 && sum < ms {
        from -= 1;
        sum += times[from];
    }
    &times[from..]
}

/// What holds the frame up, as far as the layer knows: the card when its 3D engine ran this process's work nearly the
/// whole last second (the system's figure, [`super::gpuload`]); a thread of the processor when one was busy as long
/// (it holds the frame up on its own); else neither (a frame cap, V-Sync, or waits such as loading). Without the
/// card's figure nothing is said of the card: no "capped" either, which needs it.
fn limit(threads: Option<&super::threads::Figures>, t: &Theme) -> (String, [u8; 3]) {
    let gpu = threads.and_then(|f| f.gpu);
    if let Some(gpu) = gpu.filter(|&g| g >= 92.0) {
        return (format!("GPU-bound  (GPU 3D {gpu:.0}%)"), t.warn);
    }
    if let Some(top) = threads.and_then(|f| f.top.first()).filter(|b| b.percent >= 90.0) {
        return (format!("CPU-bound  ({} {:.0}%)", cut(&top.name, 16), top.percent), t.warn);
    }
    match gpu {
        Some(gpu) => (format!("capped or waiting  (GPU 3D {gpu:.0}%)"), t.sub),
        None => ("-".to_owned(), t.dim),
    }
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

/// A size as the pools' rows give it: GB with a decimal from 1 GB on, else MB.
fn size(bytes: u64) -> String {
    if bytes >= 1 << 30 { format!("{:.1} GB", gb(bytes)) } else { format!("{} MB", bytes >> 20) }
}

/// A name cut to `max` characters.
fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The major version of a runtime's version ("4.1.2" -> "4").
fn major(v: &str) -> String {
    v.trim().split('.').next().unwrap_or("?").to_owned()
}

/// The upscaler answering the title, with its version: the title's own FSR call is answered by AMD's PC runtime too
/// (its version shows), so "game's call" means the title picked it, not that the console's runs.
fn upscaler(t: &Theme) -> (String, [u8; 3]) {
    match (crate::dlss::upscaler(), crate::fsr::version()) {
        (crate::dlss::DLSS, _) => ("DLSS".to_owned(), t.good),
        (crate::dlss::XESS, _) => (format!("XeSS {}", crate::xess::version().unwrap_or_default()), t.good),
        (crate::dlss::FSR, Some(v)) => (format!("FSR {} ({v})", major(&v)), t.good),
        (_, Some(v)) => (format!("FSR {} ({v}), game's call", major(&v)), t.ink),
        _ => ("game's own".to_owned(), t.dim),
    }
}

/// The upscaler's mode (XeSS: the one it was made with; others: by the render size's part of the output's).
fn mode(ratio: f64) -> String {
    match crate::dlss::upscaler() {
        crate::dlss::XESS => crate::xess::mode().unwrap_or("?").to_owned(),
        _ => crate::caption::mode_by_ratio(ratio).to_owned(),
    }
}

/// The picture's size: rendered and shown when an upscaler ran, else the output's.
fn resolution() -> Option<(String, Option<f64>)> {
    let [rw, rh, ow, oh] = crate::dlss::sizes();
    if rw > 0 && ow > 0 {
        let ratio = f64::from(ow) / f64::from(rw);
        return Some((format!("{rw}x{rh} \u{2192} {ow}x{oh}"), Some(ratio)));
    }
    super::output_size().map(|(w, h)| (format!("{w}x{h}"), None))
}

/// Frame generation as presented now.
fn frame_gen(t: &Theme) -> (String, [u8; 3]) {
    let each = crate::dlssfg::generated_each();
    match crate::dlssfg::running() {
        _ if crate::xefg::status().is_some() => {
            let (v, shown) = crate::xefg::status().unwrap_or_default();
            (format!("XeSS FG {v} {shown}x"), t.good)
        }
        _ if crate::xefg::on() => ("XeSS FG waiting".to_owned(), t.dim),
        // VICITY_FG_LABEL: the launcher names a DLSS-G stand-in (ANR through OptiScaler) so the panel does not say DLSS.
        Some(crate::dlssfg::Generator::Dlss) if each > 0 => {
            let name = std::env::var("VICITY_FG_LABEL").unwrap_or_else(|_| "DLSS".to_owned());
            (format!("{name} {}x", each + 1), t.good)
        }
        Some(crate::dlssfg::Generator::Mv) if each > 0 => (format!("MV {}x", each + 1), t.good),
        Some(_) if each > 0 => {
            let v = crate::dlssfg::fsr_version();
            (format!("FSR {} ({v}) {}x", major(&v), each + 1), t.good)
        }
        _ => ("off".to_owned(), t.dim),
    }
}

/// The shaders: being compiled now and queued, while any are.
fn shaders_now() -> Option<String> {
    let [_, _, making, waiting] = crate::pipeline::host_counts();
    (waiting > 0).then(|| {
        vicity_core::i18n::format("perf.compiling_detail", &[&making, &waiting.saturating_sub(making)])
    })
}

/// The card for the panel's state.
fn card_of(s: &Snapshot) -> Card {
    let f = figures(s);
    match s.mode {
        Mode::FpsOnly => {
            let t = theme();
            let pieces = rate_pieces(&f, t, 24.0);
            let width = PAD + text_width(&pieces) + PAD + 2.0;
            Card { width, height: 44.0, items: vec![Item::Text { x: PAD, y: 31.0, align: Align::Left, max: 0.0, pieces }] }
        }
        Mode::Detailed => detailed(s, &f),
        _ => compact(s, &f),
    }
}

/// The compact card: what a player's report needs.
fn compact(s: &Snapshot, f: &Figures) -> Card {
    let mut l = Layout::new(300.0);
    let t = l.t;
    l.head(s, f);
    match low(last_ms(&s.minute, 10_000.0), 0.01) {
        Some(v) => l.row("1% low (10 s)", rate_and_time(v), t.ink),
        None => l.row("1% low (10 s)", "-", t.dim),
    }
    l.graph(&s.times);
    let threads = super::threads::figures(sampling);
    let (text, colour) = limit(threads.as_ref(), t);
    l.y -= 4.0;
    l.row("Limit", text, colour);
    vram(&mut l, false);
    l.row("RAM", format!("{:.1} GB", gb(crate::host::private_resident())), t.ink);
    picture_rows(&mut l, false);
    if let Some(now) = shaders_now() {
        l.row(&format!("Shaders {}", vicity_core::i18n::text("perf.compiling")), now, t.warn);
    }
    l.card()
}

/// The card's memory: in use against the budget, and the stacked meter of the layer's pools (detailed: a row for
/// each).
fn vram(l: &mut Layout, detailed: bool) {
    let t = l.t;
    let Some(g) = crate::host::host().and_then(|h| h.video_memory_groups()) else {
        l.row("VRAM", "-", t.dim);
        return;
    };
    let (budget, used) = (g[0][0], g[0][1]);
    let over = if used > budget { t.warn } else { t.ink };
    if detailed {
        let target = crate::cardmem::figures().map_or(budget, |f| f.target());
        l.row("VRAM used / target / budget", format!("{:.1} / {:.1} / {:.1} GB", gb(used), gb(target), gb(budget)), over);
    } else {
        l.row("VRAM", format!("{:.1} / {:.1} GB", gb(used), gb(budget)), over);
    }
    pools(l, budget, used, detailed);
    if detailed && g[1][1] >= 1 << 29 {
        let over = if g[1][1] > g[1][0] { t.warn } else { t.ink };
        l.row(vicity_core::i18n::text("perf.shared"), format!("{:.1} / {:.1} GB", gb(g[1][1]), gb(g[1][0])), over);
    }
}

/// The free space of the layer's heaps, what is under [`ROW_LEAST`] together, and the card's memory no pool names.
const FREE: [u8; 3] = [112, 132, 162];
const OTHER: [u8; 3] = [136, 140, 150];
const UNNAMED: [u8; 3] = [84, 92, 110];

/// A pool with less than this on the card has no row of its own.
const ROW_LEAST: u64 = 64 << 20;

/// The card's memory by the layer's pools: a bar of the pools and the free space of the layer's heaps stacked,
/// largest first, and the memory no pool names after them, on a scale whose whole width is the larger of `budget`
/// and `used` (or of what the pools hold), with a mark at the budget; detailed, then a row for each of these of
/// [`ROW_LEAST`] or more, largest first, its name in its colour and its size, and the smaller ones in one row.
fn pools(l: &mut Layout, budget: u64, used: u64, detailed: bool) {
    use crate::hostmem::Place;
    let a = crate::hostmem::now();
    let mut parts: Vec<(&str, u64, [u8; 3])> = a.largest(Place::Card).into_iter().map(|(p, bytes)| (p.name(), bytes, colour(p))).collect();
    if a.free[Place::Card as usize] > 0 {
        parts.push((vicity_core::i18n::text("perf.heaps_free"), a.free[Place::Card as usize], FREE));
    }
    parts.sort_by_key(|&(_, bytes, _)| std::cmp::Reverse(bytes));
    let named = a.total(Place::Card);
    let unnamed = used.saturating_sub(named);
    let scale = budget.max(used).max(named).max(1) as f32;
    let share = |bytes: u64| bytes as f32 / scale;
    let stacked: Vec<(f32, [u8; 3])> = parts.iter().map(|&(_, bytes, c)| (share(bytes), c)).chain([(share(unnamed), UNNAMED)]).collect();
    l.meter(&stacked, Some(share(budget)));
    if !detailed {
        return;
    }
    if unnamed > 0 {
        let at = parts.iter().position(|p| p.1 < unnamed).unwrap_or(parts.len());
        parts.insert(at, (vicity_core::i18n::text("perf.unnamed_vram"), unnamed, UNNAMED));
    }
    let small: u64 = parts.iter().filter(|p| p.1 < ROW_LEAST).map(|p| p.1).sum();
    parts.retain(|p| p.1 >= ROW_LEAST);
    if small > 0 {
        parts.push((vicity_core::i18n::text("perf.smaller_pools"), small, OTHER));
    }
    for (name, bytes, c) in parts {
        let c = if c == UNNAMED { l.t.dim } else { l.t.text_in(c) };
        l.sub_row(name, size(bytes), c);
    }
}

/// The picture's rows: its size (and the upscaler's mode, detailed), the upscaler and frame generation.
fn picture_rows(l: &mut Layout, detailed: bool) {
    let t = l.t;
    match resolution() {
        Some((text, ratio)) => {
            l.row("Resolution", text, t.ink);
            if let (true, Some(ratio)) = (detailed, ratio) {
                l.row("Upscaler mode", format!("{} {ratio:.2}x", mode(ratio)), t.ink);
            }
        }
        None => l.row("Resolution", "-", t.dim),
    }
    let (up, c) = upscaler(t);
    l.row("Upscaler", up, c);
    let (fg, c) = frame_gen(t);
    l.row("Frame generation", fg, c);
}

/// The detailed card: the compact one's figures, and the PC, the lows of the last minute, the threads, the card's
/// memory by pools and the picture's other settings.
fn detailed(s: &Snapshot, f: &Figures) -> Card {
    let mut l = Layout::new(340.0);
    let t = l.t;
    l.head(s, f);
    l.graph(&s.times);
    l.y -= 4.0;
    let lows = [("perf.1pct_low", 0.01), ("perf.01pct_low", 0.001)];
    for (key, share) in lows {
        match low(&s.minute, share) {
            Some(v) => l.row(&format!("{} (1 min)", vicity_core::i18n::text(key)), rate_and_time(v), t.ink),
            None => l.row(&format!("{} (1 min)", vicity_core::i18n::text(key)), "-", t.dim),
        }
    }
    match s.minute.iter().copied().fold(None, |m: Option<f32>, v| Some(m.map_or(v, |m| m.max(v)))) {
        Some(ms) if s.minute.len() >= 100 => l.row(vicity_core::i18n::text("perf.longest"), rate_and_time((1000.0 / ms.max(0.001), ms)), t.sub),
        _ => l.row(vicity_core::i18n::text("perf.longest"), "-", t.dim),
    }

    l.section("Frame");
    let threads = super::threads::figures(sampling);
    let copied = f32::from_bits(COPIED.load(Ordering::Relaxed));
    let (text, colour) = limit(threads.as_ref(), t);
    l.row("Limit", text, colour);
    let gpu = threads.as_ref().and_then(|f| f.gpu).map(|g| format!("{g:.0}% 3D"));
    let copied = (!copied.is_nan()).then(|| format!("{copied:.0} MB/frame"));
    match (gpu, copied) {
        (None, None) => {}
        (gpu, copied) => l.row("GPU", [gpu, copied].into_iter().flatten().collect::<Vec<_>>().join("  "), t.ink),
    }
    match &threads {
        Some(th) => {
            l.row("CPU", format!("{:.0}% of all cores", th.process), t.ink);
            let mut shown: Vec<&super::threads::Busy> = th.top.iter().collect();
            if let Some(sub) = th.submitter.as_ref().filter(|sub| !th.top.iter().any(|b| b.id == sub.id)) {
                shown.push(sub);
            }
            for b in shown {
                let c = if b.percent >= 90.0 { t.warn } else { t.sub };
                l.sub_row(cut(&b.name, 28), format!("{:.0}%", b.percent), c);
            }
        }
        None => l.row("CPU", "-", t.dim),
    }

    l.section("Memory");
    vram(&mut l, true);
    let (used, total) = system_ram();
    l.row("RAM (game)", format!("{:.1} GB", gb(crate::host::private_resident())), t.ink);
    l.row("RAM (system)", format!("{:.1} / {:.0} GB  {:.0}%", gb(used), gb(total), used as f64 * 100.0 / total.max(1) as f64), t.ink);

    l.section("Picture");
    picture_rows(&mut l, true);
    let (builds, host_rt) = crate::rt::activity();
    let rt_on = builds != RT_SEEN.swap(builds, Ordering::Relaxed);
    let rt = match (rt_on, host_rt) {
        (true, _) => ("on", t.good),
        (false, true) => ("idle", t.dim),
        (false, false) => ("off", t.dim),
    };
    l.row("Ray tracing", rt.0, rt.1);
    // Anti-Lag 2: on, with the driver's per-frame updates (they grow while it works, in the world only: the update
    // runs at the start of each simulation tick).
    let al = match crate::antilag::status() {
        (true, true, n) => (format!("on ({n})"), t.good),
        (true, false, _) => ("not in driver".to_owned(), t.dim),
        _ => ("off".to_owned(), t.dim),
    };
    l.row("Anti-Lag 2", al.0, al.1);
    if let Ok(console) = std::env::var("VICITY_CONSOLE_SHOWN") {
        l.row("Profile", console, t.ink);
    }

    l.section("Shaders");
    let [made, loaded, _, _] = crate::pipeline::host_counts();
    l.row(vicity_core::i18n::text("perf.pipelines"), format!("{}", made + loaded), t.ink);
    if let Some(now) = shaders_now() {
        l.row(vicity_core::i18n::text("perf.compiling"), now, t.warn);
    }
    // The performance log's marks (Ctrl+F3), once there is one.
    let marks = crate::perflog::marks();
    if marks > 0 {
        l.row("Marks", format!("{marks}"), t.ink);
    }

    l.section("System");
    l.row("CPU", cut(cpu_name(), 34), t.ink);
    let gpu = crate::host::host().map(|h| h.adapter_name()).unwrap_or_default();
    l.row("GPU", cut(gpu.trim(), 34), t.ink);
    let (sticks, latency) = memory_kind();
    l.row("Memory", latency.map_or(sticks.to_owned(), |ns| format!("{sticks}  {ns:.0} ns")), t.ink);
    l.row("Session", session(), t.ink);
    l.card()
}

/// The ray-tracing build count at the card's last making ([`crate::rt::activity`]).
static RT_SEEN: AtomicU64 = AtomicU64::new(0);

use sampler::Snapshot;


/// A pool's colour, distinct from the others' on the panel's dark
/// ground.
fn colour(pool: crate::hostmem::Pool) -> [u8; 3] {
    use crate::hostmem::Pool;
    match pool {
        Pool::Streamed => [86, 156, 255],
        Pool::Textures => [255, 146, 72],
        Pool::Copies => [96, 206, 124],
        Pool::FedHeap => [236, 206, 76],
        Pool::Geometry => [184, 124, 255],
        Pool::RayTracing => [255, 98, 124],
        Pool::Bind => [80, 214, 214],
        Pool::FrameGen => [244, 124, 206],
        Pool::Sharpen => [140, 232, 176],
        Pool::Upload => [168, 196, 92],
        Pool::ReadBack => [204, 164, 126],
        Pool::Diagnostics => [164, 164, 196],
        Pool::AliasPool => [226, 232, 120],
    }
}

/// The CPU's brand name (CPUID), trimmed of core counts.
fn cpu_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let mut raw = [0u8; 48];
        for (i, leaf) in (0x8000_0002u32..=0x8000_0004).enumerate() {
            // CPUID leaves of the brand string exist on every x86-64 CPU this runs on.
            let r = std::arch::x86_64::__cpuid(leaf);
            raw[i * 16..i * 16 + 4].copy_from_slice(&r.eax.to_le_bytes());
            raw[i * 16 + 4..i * 16 + 8].copy_from_slice(&r.ebx.to_le_bytes());
            raw[i * 16 + 8..i * 16 + 12].copy_from_slice(&r.ecx.to_le_bytes());
            raw[i * 16 + 12..i * 16 + 16].copy_from_slice(&r.edx.to_le_bytes());
        }
        let s = String::from_utf8_lossy(&raw).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_owned();
        let s = s.replace("(R)", "").replace("(TM)", "").replace("CPU", "");
        let s = s.split_whitespace().filter(|w| !w.ends_with("-Core") && *w != "Processor").collect::<Vec<_>>();
        s.join(" ")
    })
}

/// How long the game has run: since this process was made (its creation time), as h:mm:ss.
fn session() -> String {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    static STARTED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    let mut now = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    // SAFETY: fills a FILETIME.
    unsafe { GetSystemTimeAsFileTime(&mut now) };
    let now = ticks(now);
    let started = *STARTED.get_or_init(|| {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut made, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: our own process's times, into four FILETIMEs.
        let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut made, &mut ended, &mut kernel, &mut user) } != 0;
        if ok && ticks(made) <= now { ticks(made) } else { now }
    });
    let secs = now.saturating_sub(started) / 10_000_000;
    format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

/// The PC's memory sticks from the firmware's SMBIOS tables ("4x DDR4 3600 MT/s"), read once, and the
/// memory's latency once measured on a thread of its own (a pointer chase through 64 MB), None until then.
fn memory_kind() -> (&'static str, Option<f64>) {
    static KIND: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    static LATENCY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let kind = KIND.get_or_init(|| {
        std::thread::Builder::new()
            .name("vicity ram latency".to_owned())
            .spawn(|| LATENCY.store(chase_ns().to_bits(), std::sync::atomic::Ordering::Relaxed))
            .ok();
        smbios_sticks().unwrap_or_else(|| "RAM".to_owned())
    });
    let ns = f64::from_bits(LATENCY.load(std::sync::atomic::Ordering::Relaxed));
    (kind, (ns > 0.0).then_some(ns))
}

/// SMBIOS type 17 (memory device) records: count of populated sticks, their type and configured speed.
fn smbios_sticks() -> Option<String> {
    use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    // SAFETY: a size query, then the table into a buffer of that size.
    let len = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if len < 8 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    if unsafe { GetSystemFirmwareTable(RSMB, 0, buf.as_mut_ptr().cast(), len) } != len {
        return None;
    }
    parse_sticks(&buf[8..])
}

/// [`smbios_sticks`] on the structure table (after the 8-byte RawSMBIOSData header).
fn parse_sticks(table: &[u8]) -> Option<String> {
    let word = |b: &[u8], at: usize| b.get(at..at + 2).map(|w| u16::from_le_bytes([w[0], w[1]]));
    let (mut count, mut kind, mut speed) = (0u32, 0u8, 0u32);
    let mut at = 0;
    while at + 4 <= table.len() {
        let (ty, size) = (table[at], usize::from(table[at + 1]));
        if ty == 127 || size < 4 || at + size > table.len() {
            break;
        }
        let s = &table[at..at + size];
        // Size 0 is an empty slot; 0xFFFF unknown.
        if ty == 17 && word(s, 0x0C).is_some_and(|z| z != 0 && z != 0xFFFF) {
            count += 1;
            kind = s.get(0x12).copied().unwrap_or(kind);
            let configured = word(s, 0x20).filter(|&v| v != 0 && v != 0xFFFF).map(u32::from);
            let rated = word(s, 0x15).filter(|&v| v != 0 && v != 0xFFFF).map(u32::from);
            speed = speed.max(configured.or(rated).unwrap_or(0));
        }
        // The strings after the formatted part end with two zero bytes.
        let mut end = at + size;
        while end + 1 < table.len() && !(table[end] == 0 && table[end + 1] == 0) {
            end += 1;
        }
        at = end + 2;
    }
    let name = match kind {
        0x12 => "DDR",
        0x13 => "DDR2",
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "RAM",
    };
    (count > 0).then(|| if speed > 0 { format!("{count}x {name} {speed} MT/s") } else { format!("{count}x {name}") })
}

/// Nanoseconds a load takes from main memory: one random cycle through 64 MB (past every cache), the
/// best of three passes of a million dependent loads.
fn chase_ns() -> f64 {
    const N: usize = 16 << 20;
    let mut next: Vec<u32> = (0..N as u32).collect();
    // Sattolo's shuffle: one cycle through every slot.
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    for i in (1..N).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        next.swap(i, (seed % i as u64) as usize);
    }
    let mut at = 0u32;
    let mut best = f64::MAX;
    for _ in 0..3 {
        let t = std::time::Instant::now();
        for _ in 0..1_000_000 {
            at = next[at as usize];
        }
        best = best.min(t.elapsed().as_secs_f64() * 1e9 / 1e6);
    }
    std::hint::black_box(at);
    best
}

/// The PC's physical memory: (used, total) bytes.
fn system_ram() -> (u64, u64) {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a sized structure filled by the system.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return (0, 0);
    }
    (m.ullTotalPhys.saturating_sub(m.ullAvailPhys), m.ullTotalPhys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_cycle_and_start_from_the_environment() {
        assert_eq!(first_state(None), 0);
        assert_eq!(first_state(Some("0")), 0);
        assert_eq!(first_state(Some("1")), 1);
        assert_eq!(first_state(Some(" detail ")), 2);
        assert_eq!(first_state(Some("fps")), 3);
        let cycle: Vec<Mode> = (1..=5).map(Mode::of).collect();
        assert_eq!(cycle, [Mode::Compact, Mode::Detailed, Mode::FpsOnly, Mode::Hidden, Mode::Compact]);
    }

    #[test]
    fn lows_are_of_the_slowest_frames_and_of_the_last_seconds() {
        let mut times = vec![10.0f32; 990];
        times.extend([40.0f32; 10]);
        let (rate, ms) = low(&times, 0.01).expect("enough frames");
        assert_eq!(ms, 40.0);
        assert_eq!(rate, 25.0);
        assert_eq!(low(&times[..50], 0.01), None);
        assert_eq!(last_ms(&times, 100.0).len(), 3);
        assert_eq!(last_ms(&[], 100.0).len(), 0);
    }

    #[test]
    fn the_limit_is_said_only_when_known() {
        use super::super::threads::{Busy, Figures};
        let t = Theme::of(None, None);
        assert_eq!(limit(None, &t).0, "-");
        let of = |gpu: Option<f32>, thread: f32| Figures {
            process: 20.0,
            top: vec![Busy { id: 1, name: "render".into(), percent: thread }],
            submitter: None,
            gpu,
        };
        assert_eq!(limit(Some(&of(None, 40.0)), &t).0, "-");
        assert!(limit(Some(&of(Some(97.0), 40.0)), &t).0.starts_with("GPU-bound  (GPU 3D 97%"));
        assert!(limit(Some(&of(Some(60.0), 98.0)), &t).0.starts_with("CPU-bound  (render"));
        assert!(limit(Some(&of(None, 98.0)), &t).0.starts_with("CPU-bound  (render"));
        assert!(limit(Some(&of(Some(80.0), 40.0)), &t).0.starts_with("capped or waiting  (GPU 3D 80%"));
    }

    /// The three cards from made-up frames, at the scales of 1080p and 4K, into `VICITY_CARD_PREVIEW` (a folder).
    #[test]
    #[ignore]
    fn preview() {
        let Some(dir) = std::env::var_os("VICITY_CARD_PREVIEW") else { return };
        let dir = std::path::PathBuf::from(dir);
        let times: Vec<f32> = (0..3000).map(|i| if i % 97 == 0 { 38.0 } else { 15.0 + (i % 7) as f32 * 0.6 }).collect();
        second(12.0);
        for mode in [Mode::Compact, Mode::Detailed, Mode::FpsOnly] {
            let s = Snapshot { mode, times: times[times.len() - sampler::GRAPH..].to_vec(), minute: times.clone(), presented: Some(118.0) };
            let card = card_of(&s);
            for scale in [1.0f32, 2.0] {
                let p = card.raster(scale);
                crate::overlay::card::write_bmp(&p, [235, 238, 242], &dir.join(format!("perf-{mode:?}-{scale}.bmp")));
            }
        }
    }
}
