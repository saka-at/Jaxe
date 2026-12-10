//! The hang limit: a pipeline whose making runs past
//! `JAXE_COMPILE_HANG_S` (120 s by default; `0` or `off`: no limit) is given up on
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
//! A driver stuck as a whole (a fault that left its lock held) holds every
//! making, those that take the place of the ones given up on too: a making
//! past the limit is put in quarantine only if it was the only one under way
//! or the driver created a pipeline in the last [`PROGRESS`] ([`blamed`]). Else it is given
//! up on alone; the one that faulted is in quarantine already.
//!
//! The limit is that of a fork of this layer (GPL-3.0-or-later): a compile
//! run ended after 120 s without progress. The longest makings seen were 14 s
//! (a compute pipeline).

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::make::Pending;

/// The limit (`JAXE_COMPILE_HANG_S`, seconds; `0`: none).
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
        let limit = parse_limit(std::env::var("JAXE_COMPILE_HANG_S").ok().as_deref());
        match limit {
            Some(l) => tracing::info!(
                s = l.as_secs(),
                "pipelines: a making past this is given up on and put in quarantine (JAXE_COMPILE_HANG_S, 0: no limit)"
            ),
            None => tracing::info!("pipelines: no limit on a making's time (JAXE_COMPILE_HANG_S=0)"),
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
    /// Past the limit and handed to [`super::make::given_up`].
    given_up: bool,
}

pub(crate) struct InFlight<T> {
    next: u64,
    entries: Vec<Entry<T>>,
    /// When the driver last created a pipeline ([`InFlight::driver_made`]).
    progress: Option<Instant>,
}

/// One that ran past the limit: what, by whom, for how long, and whether it
/// is put in quarantine ([`blamed`]).
pub(crate) struct Overdue<T> {
    pub(crate) what: T,
    pub(crate) worker: Option<usize>,
    pub(crate) took: Duration,
    pub(crate) blamed: bool,
}

/// How recently the driver must have created a pipeline for a making past
/// the limit to be blamed ([`blamed`]): it was making others while this one
/// did not end.
const PROGRESS: Duration = Duration::from_secs(30);

/// Whether a making past the limit at `now` is put in quarantine: when no
/// other was under way (`others`, those given up on and still in the driver
/// among them), or the driver created a pipeline within [`PROGRESS`] of `now`
/// (`progress`: compiled or loaded from its blob, `super::blobs::MADE` and
/// `LOADED`; makings that reach no driver, passed over for their blob on disk
/// or left out, do not count). Not when the driver is stuck as a whole: every
/// making waits then, and it creates none.
fn blamed(others: usize, now: Instant, progress: Option<Instant>) -> bool {
    others == 0 || progress.is_some_and(|at| now.saturating_duration_since(at) < PROGRESS)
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
            given_up: false,
        });
        self.next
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
        }
    }

    /// Those past `limit` at `now` not given up on yet, now marked given up.
    fn overdue(&mut self, now: Instant, limit: Duration) -> Vec<Overdue<T>> {
        let late = |e: &Entry<T>| !e.given_up && now.saturating_duration_since(e.since) >= limit;
        let blamed = blamed(self.entries.len().saturating_sub(1), now, self.progress);
        let mut out = Vec::new();
        for e in &mut self.entries {
            if late(e) {
                e.given_up = true;
                out.push(Overdue {
                    what: e.what.clone(),
                    worker: e.worker,
                    took: now - e.since,
                    blamed,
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

/// `p` is being made by worker `worker` (`None`: a title thread).
pub(crate) fn begin(p: &Arc<Pending>, worker: Option<usize>) -> Making {
    if limit().is_none() {
        return Making(None);
    }
    watch();
    Making(Some(in_flight().begin(p.clone(), worker, Instant::now())))
}

impl Making {
    /// It returned: `false` if it was given up on meanwhile (the worker was
    /// counted out and replaced, and leaves).
    pub(crate) fn end(mut self) -> bool {
        self.0.take().is_none_or(|id| !in_flight().end(id))
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            in_flight().end(id);
        }
    }
}

/// Starts, once, the thread that looks at the makings every second.
fn watch() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let Some(limit) = limit() else { return };
        let spawned = std::thread::Builder::new().name("jaxe-pipelines-hang".into()).spawn(move || {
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
                    super::make::given_up(&o.what, o.worker, o.took, o.blamed);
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
