//! The hang limit: a pipeline whose making runs past
//! `VICITY_COMPILE_HANG_S` (120 s by default; `0` or `off`: no limit) is given up on
//! for the run and put in quarantine (`super::quarantine`), and the run goes
//! on (`super::make::given_up`).
//!
//! A watchdog in the process, not a process per batch of pipelines: the
//! title makes its pipelines in its own process, where a draw that waits for
//! one the driver hangs on would wait for good, and processes of our own
//! would cover only the launcher's precompile (with a device, a list and its
//! shaders read again for each). The thread the driver hangs on is not
//! ended: `TerminateThread` would leave held whatever it held (the driver's
//! locks, the process heap's), and the next creation would wait on it. It is
//! left where it is and counted out; a worker takes its place
//! (`super::make`), and what it returns with, if it ever does, is dropped.
//! The process ending is what reclaims it: the precompile ends its process
//! without the driver's unloading when it left one so
//! (`super::make::precompile`).
//!
//! A making has two phases: our translator's (the translation of its shaders,
//! or the wait for another making's translation of them, [`translating`]) and
//! the driver's (creating the pipeline). Each making's time in translation is
//! kept, so a making past the limit says which phase it was in and how its
//! time split, and what is recorded names the one that was slow.
//!
//! A driver stuck as a whole (a fault that left its lock held) holds every
//! making in the driver, those that take the place of the ones given up on too:
//! a making past the limit whose time went mostly to the driver is put in
//! quarantine only if no other making is in the driver now, or the driver
//! created a pipeline in the last [`PROGRESS`] ([`blamed`]). Else it is given
//! up on alone; the one that faulted is in quarantine already. A making whose
//! time went mostly to our translator is put in quarantine whatever the driver
//! does: the driver has no part in that time, and makings in our translator
//! (the last ones of a queue, slow together on one shader, among them) say
//! nothing of whether the driver is stuck.
//!
//! The limit is that of a fork of this layer (GPL-3.0-or-later): a compile
//! run ended after 120 s without progress. The longest makings seen were 14 s
//! (a compute pipeline).

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::make::Pending;

/// The limit (`VICITY_COMPILE_HANG_S`, seconds; `0`: none).
fn parse_limit(value: Option<&str>) -> Option<Duration> {
    let value = value.map(str::trim);
    if matches!(value, Some("off" | "false")) {
        return None;
    }
    let s = value.and_then(|v| v.parse::<u64>().ok()).unwrap_or(120);
    (s > 0).then(|| Duration::from_secs(s.max(10)))
}

pub(crate) fn limit() -> Option<Duration> {
    static LIMIT: OnceLock<Option<Duration>> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        let limit = parse_limit(std::env::var("VICITY_COMPILE_HANG_S").ok().as_deref());
        match limit {
            Some(l) => tracing::info!(
                s = l.as_secs(),
                "pipelines: a making past this is given up on and put in quarantine (VICITY_COMPILE_HANG_S, 0: no limit)"
            ),
            None => tracing::info!("pipelines: no limit on a making's time (VICITY_COMPILE_HANG_S=0)"),
        }
        limit
    })
}

/// A watchdog tick later than this says the process was stopped (the PC
/// asleep, a debugger): the makings under way are timed from then.
const STOPPED: Duration = Duration::from_secs(30);

/// The makings under way: what makes them (`worker`: a worker's index, else
/// a title thread) and since when.
struct Entry<T> {
    id: u64,
    what: T,
    worker: Option<usize>,
    since: Instant,
    /// In our translator since then ([`translating`]), else in the driver.
    translating: Option<Instant>,
    /// Its time in our translator before that.
    translated: Duration,
    /// Past the limit and handed to [`super::make::given_up`].
    given_up: bool,
}

impl<T> Entry<T> {
    /// Its time in our translator by `now`.
    fn in_translation(&self, now: Instant) -> Duration {
        self.translated + self.translating.map_or(Duration::ZERO, |at| now.saturating_duration_since(at))
    }
}

pub(crate) struct InFlight<T> {
    next: u64,
    entries: Vec<Entry<T>>,
    /// When the driver last created a pipeline ([`InFlight::driver_made`]).
    progress: Option<Instant>,
}

/// One that ran past the limit: what, by whom, for how long, how much of it in
/// our translator, which phase most of it went to ([`Phase`]), and whether it is
/// put in quarantine ([`blamed`]).
pub(crate) struct Overdue<T> {
    pub(crate) what: T,
    pub(crate) worker: Option<usize>,
    pub(crate) took: Duration,
    pub(crate) translating: Duration,
    pub(crate) phase: Phase,
    pub(crate) blamed: bool,
}

/// Where a making is: in our translator (its shaders' translation, or the wait
/// for another making's translation of them), or in the driver (creating the
/// pipeline, or reading its blob).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Translator,
    Driver,
}

impl<T> Overdue<T> {
    /// What is recorded for it in quarantine: which phase was slow, how its
    /// time split, and `shaders`.
    pub(crate) fn why(&self, shaders: &str) -> String {
        let (s, t) = (self.took.as_secs(), self.translating.as_secs());
        match self.phase {
            Phase::Translator => format!(
                "slow translation: making it took over {s} s, {t} s of them in our translator (translating its \
                 shaders or waiting for their translation): {shaders}"
            ),
            Phase::Driver => format!(
                "hung: making it took over {s} s, {} s of them in the driver's compiler ({t} s in our translator): \
                 {shaders}",
                s.saturating_sub(t)
            ),
        }
    }
}

/// How recently the driver must have created a pipeline for a making past
/// the limit to be blamed ([`blamed`]): it was making others while this one
/// did not end.
const PROGRESS: Duration = Duration::from_secs(30);

/// Whether a making past the limit at `now` whose time went mostly to `phase` is
/// put in quarantine: our translator, always (the driver has no part in it);
/// the driver, when no other making is in the driver now (`others`: those given
/// up on and still in the driver among them; makings in our translator do not
/// count), or the driver created a pipeline within [`PROGRESS`] of `now`
/// (`progress`: compiled or loaded from its blob, `super::blobs::MADE` and
/// `LOADED`; makings that reach no driver, passed over for their blob on disk
/// or left out, do not count). Not when the driver is stuck as a whole: every
/// making in it waits then, and it creates none.
fn blamed(phase: Phase, others: usize, now: Instant, progress: Option<Instant>) -> bool {
    phase == Phase::Translator
        || others == 0
        || progress.is_some_and(|at| now.saturating_duration_since(at) < PROGRESS)
}

impl<T: Clone> InFlight<T> {
    pub(crate) const fn new() -> Self {
        InFlight {
            next: 0,
            entries: Vec::new(),
            progress: None,
        }
    }

    fn begin(&mut self, what: T, worker: Option<usize>, now: Instant) -> u64 {
        self.next += 1;
        self.entries.push(Entry {
            id: self.next,
            what,
            worker,
            since: now,
            translating: None,
            translated: Duration::ZERO,
            given_up: false,
        });
        self.next
    }

    /// The making `id` went into our translator (`true`) or came out of it at `now`.
    fn translation(&mut self, id: u64, into: bool, now: Instant) {
        let Some(e) = self.entries.iter_mut().find(|e| e.id == id) else {
            return;
        };
        match (into, e.translating) {
            (true, None) => e.translating = Some(now),
            (false, Some(at)) => {
                e.translated += now.saturating_duration_since(at);
                e.translating = None;
            }
            _ => {}
        }
    }

    /// The making `id` ended at `now`: whether it was given up on meanwhile.
    fn end(&mut self, id: u64) -> bool {
        let Some(at) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        self.entries.swap_remove(at).given_up
    }

    /// The driver created a pipeline by `now`.
    fn driver_made(&mut self, now: Instant) {
        self.progress = Some(now);
    }

    /// The process was stopped until `now`: every making is timed from it.
    fn resumed(&mut self, now: Instant) {
        for e in &mut self.entries {
            e.since = now;
            e.translated = Duration::ZERO;
            if e.translating.is_some() {
                e.translating = Some(now);
            }
        }
    }

    /// Those past `limit` at `now` not given up on yet, now marked given up.
    fn overdue(&mut self, now: Instant, limit: Duration) -> Vec<Overdue<T>> {
        let late = |e: &Entry<T>| !e.given_up && now.saturating_duration_since(e.since) >= limit;
        // Those in the driver now: a driver stuck as a whole holds every one of them.
        let in_driver = self.entries.iter().filter(|e| e.translating.is_none()).count();
        let mut out = Vec::new();
        for e in &mut self.entries {
            if late(e) {
                e.given_up = true;
                let took = now - e.since;
                // Where its time went, not where it is at this moment: a making that translated for
                // 115 s and is 5 s into the driver was slow in our translator.
                let translating = e.in_translation(now);
                let phase = if translating * 2 >= took { Phase::Translator } else { Phase::Driver };
                let waiting = in_driver - usize::from(e.translating.is_none());
                out.push(Overdue {
                    what: e.what.clone(),
                    worker: e.worker,
                    took,
                    translating,
                    phase,
                    blamed: blamed(phase, waiting, now, self.progress),
                });
            }
        }
        out
    }
}

static IN_FLIGHT: Mutex<InFlight<Arc<Pending>>> = Mutex::new(InFlight::new());

fn in_flight() -> std::sync::MutexGuard<'static, InFlight<Arc<Pending>>> {
    IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner())
}

/// A making under the limit's watch ([`begin`]); [`Making::end`] when it
/// returns.
pub(crate) struct Making(Option<u64>);

thread_local! {
    /// The making under way on this thread ([`begin`]), for [`translating`].
    static MAKING_HERE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// Whether this thread is in [`translating`] already (a quad mask variant's
    /// translation has its program's in it).
    static TRANSLATING_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `p` is being made by worker `worker` (`None`: a title thread), on this thread.
pub(crate) fn begin(p: &Arc<Pending>, worker: Option<usize>) -> Making {
    if limit().is_none() {
        return Making(None);
    }
    watch();
    let id = in_flight().begin(p.clone(), worker, Instant::now());
    MAKING_HERE.set(Some(id));
    Making(Some(id))
}

/// `f`, the translation of a shader for the making under way on this thread
/// (or the wait for another thread's translation of it), timed as the making's
/// time in our translator ([`Phase::Translator`]); `f` alone outside a making.
pub(crate) fn translating<R>(f: impl FnOnce() -> R) -> R {
    let Some(id) = MAKING_HERE.get() else {
        return f();
    };
    if TRANSLATING_HERE.replace(true) {
        return f();
    }
    /// Out of the translator when `f` returns or unwinds.
    struct Out(u64);
    impl Drop for Out {
        fn drop(&mut self) {
            TRANSLATING_HERE.set(false);
            in_flight().translation(self.0, false, Instant::now());
        }
    }
    in_flight().translation(id, true, Instant::now());
    let _out = Out(id);
    f()
}

impl Making {
    /// It returned: `false` if it was given up on meanwhile (the worker was
    /// counted out and replaced, and leaves).
    pub(crate) fn end(mut self) -> bool {
        MAKING_HERE.set(None);
        self.0.take().is_none_or(|id| !in_flight().end(id))
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            MAKING_HERE.set(None);
            in_flight().end(id);
        }
    }
}

/// Starts, once, the thread that looks at the makings every second.
fn watch() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let Some(limit) = limit() else { return };
        let spawned = std::thread::Builder::new().name("vicity-pipelines-hang".into()).spawn(move || {
            let mut tick = Instant::now();
            let created = || super::blobs::MADE.load(Relaxed) + super::blobs::LOADED.load(Relaxed);
            let mut seen = created();
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let now = Instant::now();
                let overdue = {
                    let mut in_flight = in_flight();
                    let made = created();
                    if made != seen {
                        seen = made;
                        in_flight.driver_made(now);
                    }
                    if now - tick > STOPPED {
                        in_flight.resumed(now);
                    }
                    in_flight.overdue(now, limit)
                };
                tick = now;
                for o in overdue {
                    super::make::given_up(&o);
                }
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "pipelines: no thread for the hang limit, a hung making is waited for");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(120);

    #[test]
    fn the_limit_reads_seconds_and_off() {
        assert_eq!(parse_limit(None), Some(Duration::from_secs(120)));
        assert_eq!(parse_limit(Some(" 300 ")), Some(Duration::from_secs(300)));
        assert_eq!(parse_limit(Some("0")), None);
        assert_eq!(parse_limit(Some(" off ")), None);
        assert_eq!(parse_limit(Some("3")), Some(Duration::from_secs(10)));
        assert_eq!(parse_limit(Some("soon")), Some(Duration::from_secs(120)));
    }

    #[test]
    fn a_making_past_the_limit_is_given_up_on_once() {
        let t0 = Instant::now();
        let mut f = InFlight::<&str>::new();
        let slow = f.begin("slow", Some(0), t0);
        let quick = f.begin("quick", Some(1), t0 + Duration::from_secs(5));
        assert!(!f.end(quick));
        assert!(
            f.overdue(t0 + LIMIT - Duration::from_secs(1), LIMIT)
                .is_empty()
        );
        let over = f.overdue(t0 + LIMIT, LIMIT);
        assert_eq!(over.len(), 1);
        assert_eq!(
            (over[0].what, over[0].worker, over[0].blamed),
            ("slow", Some(0), true)
        );
        assert!(f.overdue(t0 + LIMIT * 2, LIMIT).is_empty());
        // Its thread comes back late: told it was given up on.
        assert!(f.end(slow));
        assert!(f.entries.is_empty());
    }

    #[test]
    fn a_driver_stuck_as_a_whole_blames_none() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = InFlight::<&str>::new();
        // Makings end until the driver is stuck at 200 s (a fault left its lock held).
        let a = f.begin("a", Some(0), s(150));
        f.begin("b", Some(1), s(199));
        f.begin("c", Some(2), s(199));
        f.end(a);
        f.driver_made(s(200));
        f.begin("d", Some(3), s(205));
        // Each crosses the limit on a tick of its own, long after the last end.
        for (at, names) in [(319, vec!["b", "c"]), (325, vec!["d"])] {
            let over = f.overdue(s(at), LIMIT);
            let mut over_names: Vec<_> = over.iter().map(|o| o.what).collect();
            over_names.sort_unstable();
            assert_eq!(over_names, names);
            assert!(over.iter().all(|o| !o.blamed));
        }
        // What takes their place ends makings the driver has no part in
        // (passed over for their blob on disk, left out): no progress.
        for n in 330..340 {
            let passed = f.begin("passed over", Some(4), s(n));
            f.end(passed);
        }
        // And is stuck as well, beside them.
        f.begin("e", Some(4), s(340));
        let over = f.overdue(s(460), LIMIT);
        assert_eq!((over.len(), over[0].blamed), (1, false));
    }

    #[test]
    fn a_hang_while_others_end_or_alone_is_blamed() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = InFlight::<&str>::new();
        f.begin("hung", Some(0), s(0));
        for n in 0..12 {
            let other = f.begin("other", Some(1), s(n * 10));
            f.end(other);
            f.driver_made(s(n * 10 + 5));
        }
        let busy = f.begin("busy", Some(1), s(116));
        let over = f.overdue(s(120), LIMIT);
        assert_eq!(
            (over.len(), over[0].what, over[0].blamed),
            (1, "hung", true)
        );
        f.end(busy);
        // The last one, alone at the end of a precompile, its last end long ago.
        let mut alone = InFlight::<&str>::new();
        alone.begin("last", Some(2), s(200));
        let over = alone.overdue(s(320), LIMIT);
        assert_eq!((over.len(), over[0].blamed), (1, true));
    }

    #[test]
    fn the_last_ones_of_a_queue_slow_together_are_blamed() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = InFlight::<&str>::new();
        // The driver's last creation before the queue ran out; three makings of one pixel
        // program are what is left: one translates it, two wait for that translation, a second
        // apart; one more waits in the driver, which creates nothing.
        f.driver_made(s(2));
        for (n, what) in ["a", "b", "c"].into_iter().enumerate() {
            let m = f.begin(what, Some(n), s(3 + n as u64));
            f.translation(m, true, s(3 + n as u64));
        }
        f.begin("in the driver", Some(3), s(60));
        let mut blamed = Vec::new();
        for at in 123..=125 {
            for o in f.overdue(s(at), LIMIT) {
                assert_eq!(o.phase, Phase::Translator);
                blamed.extend(o.blamed.then_some(o.what));
            }
        }
        assert_eq!(blamed, ["a", "b", "c"]);
    }

    #[test]
    fn makings_held_in_the_driver_after_a_pause_blame_none() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = InFlight::<&str>::new();
        f.driver_made(s(0));
        for (n, what) in ["a", "b", "c"].into_iter().enumerate() {
            f.begin(what, Some(n), s(1));
        }
        // The PC slept; after it the driver is stuck and holds all three, timed from the resumption.
        f.resumed(s(600));
        let over = f.overdue(s(720), LIMIT);
        assert_eq!(over.len(), 3);
        assert!(over.iter().all(|o| !o.blamed && o.phase == Phase::Driver));
    }

    #[test]
    fn the_phase_is_where_the_time_went() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = InFlight::<&str>::new();
        let m = f.begin("translated long", Some(0), s(0));
        f.translation(m, true, s(0));
        f.translation(m, false, s(115));
        // Another making waits in the driver, which creates nothing: no matter for a slow translation.
        f.begin("waiting", Some(1), s(10));
        let over = f.overdue(s(120), LIMIT);
        let o = &over[0];
        assert_eq!((o.what, o.phase, o.blamed), ("translated long", Phase::Translator, true));
        assert_eq!(o.translating, Duration::from_secs(115));
    }

    #[test]
    fn a_making_slow_in_our_translator_is_blamed_and_named() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = InFlight::<&str>::new();
        let slow = f.begin("translating", Some(0), s(0));
        f.translation(slow, true, s(1));
        // Another making waits in the driver and the driver creates nothing: were the slow
        // one in the driver it would not be blamed, but the driver has no part in it.
        f.begin("waiting", Some(1), s(10));
        let over = f.overdue(s(120), LIMIT);
        assert_eq!(over.len(), 1);
        let o = &over[0];
        assert_eq!((o.what, o.phase, o.blamed), ("translating", Phase::Translator, true));
        assert_eq!(o.translating, Duration::from_secs(119));
        let why = o.why("[shaders]");
        assert!(why.starts_with("slow translation: making it took over 120 s, 119 s of them in our translator"), "{why}");
        assert!(why.ends_with("[shaders]"));
    }

    #[test]
    fn a_making_in_the_driver_says_its_time_in_our_translator_before() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = InFlight::<&str>::new();
        let m = f.begin("m", Some(0), s(0));
        // Translated for 50 s (twice, the second a nested call that changes nothing), then in the driver.
        f.translation(m, true, s(10));
        f.translation(m, true, s(20));
        f.translation(m, false, s(60));
        f.translation(m, false, s(61));
        let over = f.overdue(s(130), LIMIT);
        let o = &over[0];
        assert_eq!((o.phase, o.translating, o.blamed), (Phase::Driver, Duration::from_secs(50), true));
        let why = o.why("[shaders]");
        assert!(why.starts_with("hung: making it took over 130 s, 80 s of them in the driver's compiler (50 s in our translator)"), "{why}");
    }

    #[test]
    fn a_making_in_our_translator_is_no_sign_of_a_stuck_driver() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let mut f = InFlight::<&str>::new();
        f.begin("hung", Some(0), s(0));
        let other = f.begin("translating", Some(1), s(50));
        f.translation(other, true, s(50));
        let over = f.overdue(s(120), LIMIT);
        assert_eq!((over.len(), over[0].what, over[0].blamed), (1, "hung", true));
        // Once the other is in the driver and waits there too, a hang is the driver's as a whole.
        let mut g = InFlight::<&str>::new();
        g.begin("hung", Some(0), s(0));
        g.begin("waiting", Some(1), s(50));
        let over = g.overdue(s(120), LIMIT);
        assert_eq!((over.len(), over[0].blamed), (1, false));
    }

    #[test]
    fn a_stopped_process_times_from_its_resumption() {
        let t0 = Instant::now();
        let mut f = InFlight::<&str>::new();
        f.begin("a", None, t0);
        f.resumed(t0 + LIMIT * 2);
        assert!(
            f.overdue(t0 + LIMIT * 2 + Duration::from_secs(1), LIMIT)
                .is_empty()
        );
        assert_eq!(f.overdue(t0 + LIMIT * 3, LIMIT).len(), 1);
    }
}
