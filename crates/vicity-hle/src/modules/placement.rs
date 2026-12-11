//! Which of the host's processors the title runs on.
//!
//! The console is uniform: eight cores of one kind with two hardware
//! threads each, seven of them the title's, which are the fourteen
//! processors its masks count. The title places its threads by those
//! numbers with `SetThreadGroupAffinity`, its only placement call (the five
//! recording threads share 8 to 12). On the console that only keeps groups
//! of threads apart; it says nothing about which of a host's cores are the
//! better ones, and a host has kinds: cores with a larger shared cache, or
//! cores of a faster class.
//!
//! `VICITY_CORES` says what is done:
//! - `fast`, the default: the threads that run the title are bound to the
//!   host's better cores ([`better`]), with the layer's threads that do a
//!   frame's work beside them, and the title's masks are not passed on: the
//!   host's scheduler spreads those threads over those cores. Every other
//!   thread runs on all the processors the process was started with, so
//!   that compiles and writes do not take processors from the title's
//!   threads while the others idle: the layer's pipeline workers, its
//!   writers and watchers, the emulated console units (storage, XMA), and
//!   the host libraries' threads (the host D3D12's, the card driver's, the
//!   host's thread pool). The process itself is not bound: a thread's mask
//!   must lie inside its process's. A new thread starts with its process's
//!   mask, not its creator's (on Windows; Wine's server does the same), so
//!   each thread is bound by itself, before it runs anything of its own:
//!   - the title's main thread first thing (`spawn_main`'s start, [`title_thread`]);
//!   - every thread a title image creates: the title's `CreateThread` is
//!     this module's, which creates it suspended and binds it ([`CreateThread`]);
//!   - the layer's threads that run title code (the task queues' workers,
//!     delayed deliveries and completions, input callbacks, suspend
//!     routines) as each starts ([`title_thread`]);
//!   - the layer's frame threads as each starts (`vicity_gpu::on_frame_thread`).
//!
//!   A mask a title image gives a thread with `SetThreadAffinityMask` (the
//!   video library's, for its own threads: one console processor) is not
//!   passed on either ([`SetThreadAffinityMask`]): it would take the thread
//!   off those cores, or put it on one processor of them.
//!
//!   A thread the card driver starts from the host's own side under Proton
//!   is not a Windows thread: it takes its creator's mask (Linux), which is
//!   all of the process's processors unless a bound thread created it. A host
//!   whose cores are all alike to the process binds nothing.
//! - `title`: the process is not bound, and a mask of console processors is
//!   translated: each console processor is one host core, taken in the
//!   host's order, and the thread may run on every hardware thread of the
//!   cores its mask names. (The call as it was put the five recording
//!   threads on two cores and a half on Windows, which numbers a core's two
//!   hardware threads next to each other: the other hardware thread of a
//!   recording thread's core busy for 76 to 84% of its running time, kernel
//!   traces.) A host that cannot give each console processor
//!   a core of its own gets no placement.
//! - `free`: nothing is bound and no mask is passed on.
//!
//! Three settings of the threads besides where they run, said in one line
//! at [`start`] (ported from DropItLikeItsHot's `larp-hle` `placement.rs`
//! and `recordside.rs`, there from GIMZZY's larp fork v3.0.0, and from
//! vodka's `placement.rs`, all GPL-3.0-or-later; re-implemented here):
//! - `VICITY_DENORMALS` ([`console_float_mode`]): the title's threads flush
//!   denormal floats to zero (`flush`, the default) or keep the host's mode
//!   (`keep`). Only threads that run title code; the layer's own workers
//!   keep the host's mode.
//! - `VICITY_PRIORITY_BOOST` ([`SetProcessPriorityBoost`]): the title's call
//!   that turns the host's wake-up boost off for the whole process is
//!   answered done and not passed on (`keep`, the default), passed on and
//!   said (`report`), or passed on as before (`off`).
//! - `VICITY_RECORD_PRIORITY` (above, [`recording_priority`]): with it on, a
//!   recording thread it raised is also held there when the title later
//!   asks a lower level for it ([`SetThreadPriority`]).
#![allow(non_snake_case)]
// Title code calls this through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Mutex, OnceLock};

use crate::modules::files::host;
use crate::{HleModule, hle_export};

/// `GROUP_AFFINITY`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GroupAffinity {
    mask: usize,
    group: u16,
    reserved: [u16; 3],
}

/// Processors the console gives a title, numbered from 0.
const CONSOLE_PROCESSORS: usize = 14;

/// Why the host has no core for each console processor.
#[derive(Clone, Copy)]
enum NoCores {
    /// The host would not describe its cores.
    NotTold,
    /// Its processors are in more than one group: a thread's mask names
    /// processors of one group only.
    Groups,
    /// It has this many cores of its fastest kind, fewer than the console
    /// has processors.
    Few(usize),
}

/// The host's cores of its fastest kind in the host's order, as the mask of
/// each core's processors: the first [`CONSOLE_PROCESSORS`] of them, one
/// for each console processor.
fn cores() -> &'static Result<[u64; CONSOLE_PROCESSORS], NoCores> {
    static CORES: OnceLock<Result<[u64; CONSOLE_PROCESSORS], NoCores>> = OnceLock::new();
    CORES.get_or_init(|| {
        let cores = host_cores();
        match &cores {
            Ok(cores) => tracing::info!(
                "thread placement: a console processor is a host core; console processors 0 to {} are the host's \
                 processors {}",
                CONSOLE_PROCESSORS - 1,
                cores.iter().map(|&core| listed(core)).collect::<Vec<_>>().join(", ")
            ),
            Err(why) => tracing::info!(
                "thread placement: the host has no core for each of the console's {CONSOLE_PROCESSORS} processors \
                 ({}); the title's placement of its threads is not passed on",
                match why {
                    NoCores::NotTold => "it would not describe its cores".to_owned(),
                    NoCores::Groups => "its processors are in more than one group".to_owned(),
                    NoCores::Few(cores) => format!("it has {cores} cores of its fastest kind"),
                }
            ),
        }
        cores
    })
}

/// `RelationProcessorCore`.
const CORE: u32 = 0;
/// `RelationCache`.
const CACHE: u32 = 2;

/// The host's description of itself by `relation`
/// (`GetLogicalProcessorInformationEx`): of each entry, its bytes.
fn described(relation: u32) -> Option<Vec<Vec<u8>>> {
    let describe = host!("kernel32.dll", "GetLogicalProcessorInformationEx": extern "system" fn(u32, *mut u8, *mut u32) -> i32);
    let mut len = 0u32;
    describe(relation, std::ptr::null_mut(), &mut len);
    // (In 8-byte words: the entries hold 8-byte masks.)
    let mut words = vec![0u64; (len as usize).div_ceil(8)];
    if len == 0 || describe(relation, words.as_mut_ptr().cast(), &mut len) == 0 {
        return None;
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take(len as usize).collect();
    let mut entries = Vec::new();
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let size = word(&bytes, at + 4, 4) as usize;
        if size < 8 || at + size > bytes.len() {
            return None;
        }
        if word(&bytes, at, 4) as u32 == relation {
            entries.push(bytes[at..at + size].to_vec());
        }
        at += size;
    }
    Some(entries)
}

/// The `n` bytes of `bytes` at `at` as a number.
fn word(bytes: &[u8], at: usize, n: usize) -> u64 {
    bytes[at..at + n].iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b))
}

/// The host's cores: of each, its efficiency class and its processors.
fn classed_cores() -> Result<Vec<(u8, u64)>, NoCores> {
    /// A `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` of a core with one group:
    /// relationship and size, flags, efficiency class, 20 reserved bytes,
    /// the group count at 30, the group's mask at 32 and its number at 40.
    const ENTRY: usize = 48;
    let mut found = Vec::new();
    for entry in described(CORE).ok_or(NoCores::NotTold)? {
        if entry.len() < ENTRY {
            return Err(NoCores::NotTold);
        }
        if word(&entry, 30, 2) != 1 || word(&entry, 40, 2) != 0 {
            return Err(NoCores::Groups);
        }
        found.push((entry[9], word(&entry, 32, 8)));
    }
    Ok(found)
}

/// Opt-in single-CCD L3 domain pinning on symmetric multi-CCD CPUs
/// (`VICITY_CCD_SINGLE=1`, off by default).
fn single_ccd_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = matches!(
            std::env::var("VICITY_CCD_SINGLE").ok().as_deref().map(str::trim),
            Some("1" | "on" | "ON" | "true" | "TRUE")
        );
        if on {
            tracing::info!("thread placement: VICITY_CCD_SINGLE=1; symmetric multi-CCD hosts pin to one L3 domain");
        }
        on
    })
}

/// Processors under the largest L3 cache(s), restricted to the fastest core
/// class. When `pin_single` is enabled on symmetric multi-CCD CPUs, picks
/// the lowest-numbered L3 domain that holds at least [`CONSOLE_PROCESSORS`]
/// logical processors instead of unioning all equal-sized domains.
fn largest_cache_mask(caches: &[(u64, u64)], fast: u64, pin_single: bool) -> u64 {
    let largest = caches
        .iter()
        .filter(|(_, mask)| *mask & fast != 0)
        .map(|(size, _)| *size)
        .max();
    let Some(largest) = largest else {
        return 0;
    };
    let mut masks: Vec<u64> = caches
        .iter()
        .filter(|(size, mask)| *size == largest && *mask & fast != 0)
        .map(|(_, mask)| *mask & fast)
        .collect();
    masks.sort_unstable();
    masks.dedup();
    masks.sort_unstable_by_key(|mask| mask.trailing_zeros());
    if pin_single
        && masks.len() > 1
        && let Some(mask) = masks
            .iter()
            .copied()
            .find(|mask| mask.count_ones() >= CONSOLE_PROCESSORS as u32)
    {
        return mask;
    }
    masks.into_iter().fold(0, |all, mask| all | mask)
}

/// The host's better cores, as a mask of their processors: of its cores of
/// the fastest class, those under the largest third-level cache where the
/// sizes of those caches differ (a processor with the stacked cache on one
/// half of its cores), or one console-sized L3 domain when `VICITY_CCD_SINGLE=1`
/// is set on symmetric multi-CCD CPUs; else all of that class. `None` where
/// the host does not describe its cores or has several processor groups.
fn better() -> Option<u64> {
    /// A cache's entry: its level at 8, its size at 12, its processors'
    /// mask at 40 and their group at 48.
    const ENTRY: usize = 56;
    let cores = classed_cores().ok()?;
    let fastest = cores.iter().map(|core| core.0).max()?;
    let fast = cores.iter().filter(|core| core.0 == fastest).fold(0, |all, core| all | core.1);
    // (size, the processors under it) of each third-level cache over them.
    let caches: Vec<(u64, u64)> = described(CACHE)
        .unwrap_or_default()
        .iter()
        .filter(|entry| entry.len() >= ENTRY && entry[8] == 3 && word(entry, 48, 2) == 0)
        .map(|entry| (word(entry, 12, 4), word(entry, 40, 8)))
        .filter(|cache| cache.1 & fast != 0)
        .collect();
    let under = largest_cache_mask(&caches, fast, single_ccd_on());
    Some(if under & fast != 0 { under & fast } else { fast })
}

/// Fewest processors the title's threads are bound to ([`chosen`]): fewer better ones bind nothing. (One L3 domain
/// that `VICITY_CCD_SINGLE=1` pins to has 14 or more: [`largest_cache_mask`].) Ported from Jaxe v2026.12.11.1.
const MIN_BOUND: u32 = 12;

/// What `VICITY_CORES` asks for (the module's text).
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Fast,
    Title,
    Free,
}

/// The mode, read when first asked ([`start`]).
fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("VICITY_CORES").as_deref().map(str::trim) {
            Ok("title") => Mode::Title,
            Ok("free") => Mode::Free,
            Ok("fast") | Err(_) => Mode::Fast,
            Ok(other) => {
                tracing::warn!("thread placement: VICITY_CORES={other} is none of fast, title and free; fast is used");
                Mode::Fast
            }
        };
        if mode == Mode::Free {
            tracing::info!("thread placement: VICITY_CORES=free; nothing is bound");
        }
        mode
    })
}

/// Reads the mode and, in [`Mode::Fast`], which processors threads are
/// bound to, and has the layer's frame threads bound and optionally raised
/// as they start ([`frame_thread`]). Called once, before any title code runs.
pub fn start() {
    said_thread_settings();
    if flush_denormals() {
        // (Its threads are the title's, not Rust's, though they start in our exe.)
        vicity_loader::title_thread_start(title_start_address() as usize);
    }
    if bound_to().is_some() || recording_on() {
        vicity_gpu::on_frame_thread(frame_thread);
    }
    if bound_to().is_some() {
        #[cfg(feature = "diagnostics")]
        vicity_gpu::on_report(report);
    }
}

/// The processors the title's threads and the layer's frame threads are
/// bound to (the module's text): in [`Mode::Fast`] the host's better cores
/// within the process's processors, where they are fewer than those;
/// otherwise none, and nothing is bound.
fn bound_to() -> Option<usize> {
    static BOUND: OnceLock<Option<usize>> = OnceLock::new();
    *BOUND.get_or_init(|| if mode() == Mode::Fast { chosen() } else { None })
}

fn chosen() -> Option<usize> {
    let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
    let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
    let (mut allowed, mut system) = (0usize, 0usize);
    if get(process, &mut allowed, &mut system) == 0 {
        tracing::warn!("thread placement: the host would not say the process's processors; nothing is bound");
        return None;
    }
    let Some(better) = better() else {
        tracing::info!("thread placement: the host does not describe its cores in one group; nothing is bound");
        return None;
    };
    // (Inside what the process was started with.)
    let wanted = better & allowed as u64;
    if wanted == 0 || wanted == allowed as u64 {
        tracing::info!(
            processors = listed(allowed as u64),
            "thread placement: the host's cores are all alike to the process; nothing is bound"
        );
        return None;
    }
    // The console gives the title 14 processors: squeezed onto fewer (a laptop's four fast cores, Core Ultra 5
    // class) its threads queue behind each other and the game stutters; the host's scheduler does better with all.
    if wanted.count_ones() < MIN_BOUND {
        tracing::info!(
            better = listed(wanted),
            "thread placement: the host's better cores are too few for the title's threads; nothing is bound"
        );
        return None;
    }
    tracing::info!(
        bound = listed(wanted),
        free = listed(allowed as u64),
        "thread placement: the title's threads and the layer's frame threads are bound to the host's better cores \
         as each starts; every other thread (pipeline compiles, the layer's writers, storage and XMA, the host \
         libraries' threads) runs on all of the process's processors"
    );
    Some(wanted as usize)
}

/// Whose a bound thread is.
#[derive(Clone, Copy)]
enum Side {
    Title,
    Layer,
}

/// Threads bound so far: the title's, the layer's frame threads; and binds
/// the host refused.
static BOUND_THREADS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Binds `thread` to [`bound_to`]'s processors, if any.
fn bind(thread: *mut c_void, side: Side) {
    let Some(mask) = bound_to() else { return };
    let set = host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize);
    if set(thread, mask) == 0 {
        if BOUND_THREADS[2].fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "thread placement: the host refused to bind a thread; it runs on all of the process's processors"
            );
        }
        return;
    }
    BOUND_THREADS[side as usize].fetch_add(1, Relaxed);
}

fn current_thread() -> *mut c_void {
    host!("kernel32.dll", "GetCurrentThread": extern "system" fn() -> *mut c_void)()
}

/// Binds the calling thread, one that runs title code, where the title's
/// threads run (the module's text), and sets its float mode
/// ([`console_float_mode`]). Called first by such a thread.
pub fn title_thread() {
    console_float_mode();
    bind(current_thread(), Side::Title);
}

/// Which threads a thread setting is for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// A thread that runs title code: the main thread, those a title image
    /// creates, the layer's threads that run title code ([`title_thread`]).
    Title,
    /// One of the layer's frame threads (`vicity_gpu::on_frame_thread`).
    Frame,
    /// Any other thread of the layer's (pipeline workers, writers, storage,
    /// XMA), or of the host libraries. (Nothing asks for a worker's settings:
    /// they get none; named for the tests.)
    #[cfg_attr(not(test), allow(dead_code))]
    Worker,
}

/// Whether a thread of `kind` flushes denormal floats, when `flush` is asked
/// (`VICITY_DENORMALS`): the title's threads only. That changes the title's
/// float results, which the source projects take to be the console's mode;
/// the layer's own threads keep the host's.
fn flushes(kind: Kind, flush: bool) -> bool {
    flush && kind == Kind::Title
}

/// MXCSR's flush-to-zero (results, bit 15) and denormals-are-zero (inputs,
/// bit 6) bits.
const FTZ_DAZ: u32 = 0x8000 | 0x0040;

/// `VICITY_DENORMALS` unset: flush. The source projects turn it on by default
/// (DropItLikeItsHot since larp-dilih 1.2.3, vodka) for the title's audio:
/// a Windows thread starts with both bits off, and reverb tails, filters and
/// voices fading out decay into denormal floats, which the processor handles
/// 10 to 100 times slower, until the mixer misses its 5 ms blocks and the
/// sound crackles (after 20 to 30 minutes of play). DropItLikeItsHot measured
/// it together with the wake boost kept and its recording-side priority: two
/// 5-minute pans each, frames over 50 ms 20.6 and 15.5 a minute before, 0.4
/// and 2.6 after (not measured alone, nor here).
const DENORMALS_FLUSH_DEFAULT: bool = true;

/// What `VICITY_DENORMALS` asks for: `Ok(true)` flush, `Ok(false)` keep the
/// host's mode, `Err` neither (the value, for the warning).
fn denormals_from(value: Option<&str>) -> Result<bool, &str> {
    match value.map(str::trim) {
        None | Some("") => Ok(DENORMALS_FLUSH_DEFAULT),
        Some(v) if ["flush", "1", "on"].iter().any(|w| v.eq_ignore_ascii_case(w)) => Ok(true),
        Some(v) if ["keep", "0", "off"].iter().any(|w| v.eq_ignore_ascii_case(w)) => Ok(false),
        Some(other) => Err(other),
    }
}

/// Whether the title's threads flush denormals (`VICITY_DENORMALS`), read once.
fn flush_denormals() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = std::env::var("VICITY_DENORMALS").ok();
        denormals_from(value.as_deref()).unwrap_or_else(|other| {
            tracing::warn!(
                "thread settings: VICITY_DENORMALS={other} is none of flush and keep; {} is used",
                if DENORMALS_FLUSH_DEFAULT { "flush" } else { "keep" }
            );
            DENORMALS_FLUSH_DEFAULT
        })
    })
}

/// Sets flush-to-zero and denormals-are-zero on the calling thread, one that
/// runs title code, when `VICITY_DENORMALS` asks for it ([`DENORMALS_FLUSH_DEFAULT`]).
pub(crate) fn console_float_mode() {
    if flushes(Kind::Title, flush_denormals()) {
        set_ftz_daz();
    }
}

/// [`FTZ_DAZ`] on for the calling thread; the other bits as they are.
fn set_ftz_daz() {
    #[cfg(target_arch = "x86_64")]
    {
        let mut csr = 0u32;
        // SAFETY: reads and writes this thread's SSE control word; only the
        // two denormal bits change.
        unsafe {
            std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut csr, options(nostack, preserves_flags));
            csr |= FTZ_DAZ;
            std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const csr, options(nostack, preserves_flags));
        }
    }
}

/// A title thread's start routine and its parameter, for [`title_start`].
struct Start {
    start: extern "system" fn(*mut c_void) -> u32,
    parameter: *mut c_void,
}

/// [`title_start`]'s address, as the title's threads are made with it and
/// the loader is told it.
fn title_start_address() -> *const c_void {
    title_start as *const c_void
}

/// Where a title image's new thread starts when its threads flush
/// denormals: the float mode first, then the title's own routine.
extern "system" fn title_start(start: *mut c_void) -> u32 {
    // SAFETY: made by `CreateThread` with `Box::into_raw`, for this thread
    // alone.
    let Start { start, parameter } = *unsafe { Box::from_raw(start.cast::<Start>()) };
    console_float_mode();
    start(parameter)
}

/// [`title_thread`] for a thread of the layer's that does a frame's work
/// (`vicity_gpu::on_frame_thread`), also raised to the task workers' priority
/// when [`recording_on`] ([`raise_frame_thread`]).
fn frame_thread() {
    bind(current_thread(), Side::Layer);
    raise_frame_thread();
}

/// Raises the calling layer frame thread (relay, helper, lander, memory value
/// watcher, shadow refresh workers, texture thread, frame pacer) to
/// `THREAD_PRIORITY_HIGHEST` when [`recording_on`] (`VICITY_RECORD_PRIORITY`), so
/// the title's task workers do not preempt the render-to-present chain.
fn raise_frame_thread() {
    if !raised(Kind::Frame, None, recording_on()) {
        return;
    }
    let set = host!("kernel32.dll", "SetThreadPriority": extern "system" fn(*mut c_void, i32) -> i32);
    if set(current_thread(), PRIORITY_HIGHEST) == 0 {
        if RAISED[1].fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "frame threads: the host refused to raise one's priority"
            );
        }
        return;
    }
    if RAISED[2].fetch_add(1, Relaxed) == 0 {
        tracing::info!(
            "frame threads: raised to the task workers' priority (highest) as each starts (VICITY_RECORD_PRIORITY)"
        );
    }
}

/// The report's line, when threads were bound since the last one.
#[cfg(feature = "diagnostics")]
fn report() {
    static SAID: Mutex<[u64; 3]> = Mutex::new([0; 3]);
    let now: [u64; 3] = std::array::from_fn(|i| BOUND_THREADS[i].load(Relaxed));
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if *said == now {
        return;
    }
    *said = now;
    tracing::debug!(
        "thread placement: bound to the better cores so far: {} title threads, {} of the layer's frame threads; \
         {} binds refused",
        now[0],
        now[1],
        now[2]
    );
}

/// `CREATE_SUSPENDED`.
const CREATE_SUSPENDED: u32 = 4;

/// A title image's new thread, bound where the title's threads run (the
/// module's text) before it runs: created suspended, bound, then let go
/// unless the title asked for it suspended.
pub extern "system" fn CreateThread(
    attributes: *const c_void,
    stack: usize,
    start: *const c_void,
    parameter: *mut c_void,
    flags: u32,
    id: *mut u32,
) -> *mut c_void {
    let create = host!("kernel32.dll", "CreateThread": extern "system" fn(*const c_void, usize, *const c_void, *mut c_void, u32, *mut u32) -> *mut c_void);
    // (`VICITY_DENORMALS`: the title's routine behind ours, which sets the
    // float mode first, [`title_start`].)
    let (start, parameter, wrapped) = if !start.is_null() && flushes(Kind::Title, flush_denormals()) {
        // SAFETY: the title passes a thread start routine.
        let routine = unsafe { std::mem::transmute::<*const c_void, extern "system" fn(*mut c_void) -> u32>(start) };
        let wrapped = Box::into_raw(Box::new(Start { start: routine, parameter }));
        (title_start_address(), wrapped.cast::<c_void>(), Some(wrapped))
    } else {
        (start, parameter, None)
    };
    let created = |thread: *mut c_void| {
        if thread.is_null()
            && let Some(wrapped) = wrapped
        {
            // SAFETY: no thread was made to take it.
            drop(unsafe { Box::from_raw(wrapped) });
        }
        thread
    };
    if bound_to().is_none() {
        return created(create(attributes, stack, start, parameter, flags, id));
    }
    let thread = created(create(attributes, stack, start, parameter, flags | CREATE_SUSPENDED, id));
    if thread.is_null() {
        return thread;
    }
    bind(thread, Side::Title);
    if flags & CREATE_SUSPENDED == 0 {
        host!("kernel32.dll", "ResumeThread": extern "system" fn(*mut c_void) -> u32)(thread);
    }
    thread
}

/// A title image's mask for a thread: in [`Mode::Fast`] not passed on (the
/// module's text; the answer is the mask the thread is taken to have, the
/// better cores); in the other modes the host's call as it is.
pub extern "system" fn SetThreadAffinityMask(thread: *mut c_void, mask: usize) -> usize {
    static SAID: std::sync::Once = std::sync::Once::new();
    match bound_to() {
        Some(bound) => {
            SAID.call_once(|| {
                tracing::debug!(
                    asked = listed(mask as u64),
                    "thread placement: a title image places a thread with SetThreadAffinityMask; not passed on"
                )
            });
            bound
        }
        None => host!("kernel32.dll", "SetThreadAffinityMask": extern "system" fn(*mut c_void, usize) -> usize)(thread, mask),
    }
}

fn host_cores() -> Result<[u64; CONSOLE_PROCESSORS], NoCores> {
    // (efficiency class, the core's processors)
    let found = classed_cores()?;
    // On a host with two kinds of core, the faster kind (the higher class).
    let fastest = found.iter().map(|core| core.0).max().ok_or(NoCores::NotTold)?;
    let mut masks: Vec<u64> = found.iter().filter(|core| core.0 == fastest && core.1 != 0).map(|core| core.1).collect();
    masks.sort_unstable_by_key(|mask| mask.trailing_zeros());
    if masks.len() < CONSOLE_PROCESSORS {
        return Err(NoCores::Few(masks.len()));
    }
    Ok(std::array::from_fn(|k| masks[k]))
}

/// The processors of `mask` as text: "8-12", "0-7, 13".
fn listed(mask: u64) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut n = 0;
    while n < 64 {
        if mask >> n & 1 == 0 {
            n += 1;
            continue;
        }
        let first = n;
        while n < 64 && mask >> n & 1 == 1 {
            n += 1;
        }
        out.push(if n - 1 == first { format!("{first}") } else { format!("{first}-{}", n - 1) });
    }
    out.join(", ")
}

/// What the layer does with a mask the title places a thread with, in
/// [`Mode::Title`].
enum Placed {
    /// A mask of console processors: these host processors.
    Host(u64),
    /// A mask of console processors on a host with no core for each: the
    /// thread is not placed.
    Dropped,
    /// Not console processors (no processor, or one past the console's:
    /// the title's mask of "all", which it makes from the host's own
    /// count): to the host as it is.
    AsItIs,
}

fn placed(mask: u64) -> Placed {
    if mask == 0 || mask >> CONSOLE_PROCESSORS != 0 {
        return Placed::AsItIs;
    }
    match cores() {
        Ok(cores) => Placed::Host(
            (0..CONSOLE_PROCESSORS).filter(|k| mask >> k & 1 == 1).fold(0, |host, k| host | cores[k]),
        ),
        Err(_) => Placed::Dropped,
    }
}

/// Says each mask of console processors the title places threads with once,
/// with what became of it.
fn said(mask: u64, host: Option<u64>, done: bool) {
    static SAID: Mutex<Vec<u64>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.contains(&mask) {
        return;
    }
    said.push(mask);
    match host {
        Some(host) => tracing::debug!(
            console = listed(mask),
            host = listed(host),
            accepted = done,
            "thread placement: the title places a thread on console processors; it runs on the host's"
        ),
        None => tracing::debug!(console = listed(mask), "thread placement: the title places a thread on console processors; not passed on"),
    }
}

/// Console processors the title assigns to its command-list recording
/// threads (processors 8 to 12), apart from its task workers (0 to 7).
const RECORDING_PROCESSORS: u64 = 0x1F00;

/// `THREAD_PRIORITY_HIGHEST`.
const PRIORITY_HIGHEST: i32 = 2;

/// Threads raised so far: title recording threads, refused raises, and
/// layer frame threads.
static RAISED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// `VICITY_RECORD_PRIORITY` unset: on when the title's threads have at least
/// this many logical processors ([`title_processors`]), off with fewer. The
/// title keeps about eight task workers at highest; with the recording and
/// frame threads raised beside them, few processors leave the threads at
/// normal level (the title's and the layer's) little time. vodka
/// (GPL-3.0-or-later, `host.rs` `boost_mmcss_games`, `placement.rs`
/// `title_priority_max`) raises its submit threads only above 12 logical
/// processors for that reason. Measured here (Ryzen 7 9800X3D, the process
/// held to the first N logical processors, spin, 2 gate pairs each, off
/// against on): 16, median fps of the frames about +14%; 12, +18% with the
/// 1% low +4.6 fps and frames over 25 ms from 67 to 367 down to 16 to 25;
/// 8, +11% on the median but the 1% low -0.9 and the 0.1% low -3.2 fps,
/// the starving this rule avoids. So 12 and more.
const RECORD_PRIORITY_MIN_PROCESSORS: u32 = 12;

/// What `VICITY_RECORD_PRIORITY` asks for: `Some(true)` on (`1`, `on`,
/// `true`, `yes`), `Some(false)` off (`0`, `off`, `false`, `no`), `None` the
/// default rule (unset, empty, `auto`, or a value it does not know, which is
/// said).
fn record_priority_from(value: Option<&str>) -> Option<bool> {
    let v = value.map(str::trim).unwrap_or("");
    if ["1", "on", "true", "yes"].iter().any(|w| v.eq_ignore_ascii_case(w)) {
        Some(true)
    } else if ["0", "off", "false", "no"].iter().any(|w| v.eq_ignore_ascii_case(w)) {
        Some(false)
    } else {
        None
    }
}

/// The default rule: on with [`RECORD_PRIORITY_MIN_PROCESSORS`] or more.
fn record_priority_default(processors: u32) -> bool {
    processors >= RECORD_PRIORITY_MIN_PROCESSORS
}

/// The logical processors the title's threads run on: those they are bound
/// to ([`bound_to`]), else the process's; 0 when the host would not say. A
/// process whose threads are in more than one processor group (over 64
/// processors) has no mask (0): then every active processor counts.
fn title_processors() -> u32 {
    /// `ALL_PROCESSOR_GROUPS`.
    const ALL_GROUPS: u16 = 0xFFFF;
    if let Some(mask) = bound_to() {
        return mask.count_ones();
    }
    let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
    let get = host!("kernel32.dll", "GetProcessAffinityMask": extern "system" fn(*mut c_void, *mut usize, *mut usize) -> i32);
    let (mut allowed, mut system) = (0usize, 0usize);
    if get(process, &mut allowed, &mut system) == 0 {
        return 0;
    }
    if allowed != 0 {
        return allowed.count_ones();
    }
    host!("kernel32.dll", "GetActiveProcessorCount": extern "system" fn(u16) -> u32)(ALL_GROUPS)
}

/// Whether the recording threads and the layer's frame threads are raised
/// to highest (`VICITY_RECORD_PRIORITY`: `1` on, `0` off, unset the default
/// rule, [`RECORD_PRIORITY_MIN_PROCESSORS`]). Read once. The XMA decoder
/// follows it (`audio.rs`, `set_decoder_priority`).
pub(crate) fn recording_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = std::env::var("VICITY_RECORD_PRIORITY").ok();
        let asked = record_priority_from(value.as_deref());
        if asked.is_none() && value.as_deref().is_some_and(|v| !v.trim().is_empty() && !v.trim().eq_ignore_ascii_case("auto")) {
            tracing::warn!(
                "thread settings: VICITY_RECORD_PRIORITY={} is none of 1 (on, true, yes), 0 (off, false, no) and \
                 auto; the default rule is used",
                value.as_deref().unwrap_or_default()
            );
        }
        let processors = title_processors();
        let on = asked.unwrap_or_else(|| record_priority_default(processors));
        tracing::info!(
            processors,
            "recording and frame threads: {} ({})",
            if on { "raised to the task workers' priority (highest)" } else { "as the title and the layer set them" },
            match asked {
                Some(true) => "VICITY_RECORD_PRIORITY=1".to_owned(),
                Some(false) => "VICITY_RECORD_PRIORITY=0".to_owned(),
                None => format!(
                    "the default: on with {RECORD_PRIORITY_MIN_PROCESSORS} or more logical processors for the title's \
                     threads, here {processors}; VICITY_RECORD_PRIORITY=0 turns it off, =1 on"
                ),
            }
        );
        on
    })
}

/// Raises a thread placed strictly on the console's recording processors
/// (8 to 12) to `THREAD_PRIORITY_HIGHEST` when [`recording_on`].
/// On the console recording threads and task workers run on disjoint cores so
/// their Windows priorities never collide; on a PC they share cores and
/// highest-priority task workers preempt normal-priority recording threads.
fn recording_priority(thread: *mut c_void, mask: u64) {
    if !raised(Kind::Title, Some(mask), recording_on()) {
        if recording_on() {
            // (Placed elsewhere: no longer held.)
            hold(thread, false);
        }
        return;
    }
    // (Held first: a call of the title's on it from now on keeps it raised.)
    hold(thread, true);
    let set = host!("kernel32.dll", "SetThreadPriority": extern "system" fn(*mut c_void, i32) -> i32);
    if set(thread, PRIORITY_HIGHEST) == 0 {
        if RAISED[1].fetch_add(1, Relaxed) == 0 {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "recording threads: the host refused to raise one's priority"
            );
        }
        return;
    }
    if RAISED[0].fetch_add(1, Relaxed) == 0 {
        tracing::info!(
            console = listed(mask),
            "recording threads: raised to the task workers' priority (highest) (VICITY_RECORD_PRIORITY)"
        );
    }
}

/// Whether `VICITY_RECORD_PRIORITY` (`on`) raises a thread of `kind`: the
/// layer's frame threads as each starts, and a title thread the title places
/// strictly on the console's recording processors (`mask`, 8 to 12).
fn raised(kind: Kind, mask: Option<u64>, on: bool) -> bool {
    on && match kind {
        Kind::Frame => true,
        Kind::Title => mask.is_some_and(|mask| mask != 0 && mask & !RECORDING_PROCESSORS == 0),
        Kind::Worker => false,
    }
}

/// The title threads [`recording_priority`] raised, which
/// [`SetThreadPriority`] holds there: each one's id, with a handle of ours
/// to it that keeps the id from going to another thread while it is listed.
static HELD: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());

/// Lists `thread` in [`HELD`] (`on`) or takes it off; threads that ended
/// are let go.
fn hold(thread: *mut c_void, on: bool) {
    /// `DUPLICATE_SAME_ACCESS`.
    const SAME_ACCESS: u32 = 2;
    /// `STILL_ACTIVE`.
    const RUNNING: u32 = 259;
    let close = host!("kernel32.dll", "CloseHandle": extern "system" fn(*mut c_void) -> i32);
    let exit_code = host!("kernel32.dll", "GetExitCodeThread": extern "system" fn(*mut c_void, *mut u32) -> i32);
    let id = thread_id(thread);
    if id == 0 {
        return;
    }
    let mut own: *mut c_void = std::ptr::null_mut();
    if on {
        let duplicate = host!("kernel32.dll", "DuplicateHandle": extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void, u32, i32, u32) -> i32);
        let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
        if duplicate(process, thread, process, &mut own, 0, 0, SAME_ACCESS) == 0 {
            // (Without a handle its id could go to another thread: not held.)
            return;
        }
    }
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    held.retain(|&(listed, handle)| {
        let mut code = 0u32;
        let keep = listed != id && exit_code(handle as *mut c_void, &mut code) != 0 && code == RUNNING;
        if !keep {
            close(handle as *mut c_void);
        }
        keep
    });
    if on {
        held.push((id, own as usize));
    }
}

fn thread_id(thread: *mut c_void) -> u32 {
    host!("kernel32.dll", "GetThreadId": extern "system" fn(*mut c_void) -> u32)(thread)
}

/// The level a thread gets when the title asks `asked` for it, `held` when
/// [`recording_priority`] raised it: at least highest. A higher level
/// (time critical) and the background mode's begin and end (0x10000,
/// 0x20000, no level) go as asked.
fn held_priority(asked: i32, held: bool) -> i32 {
    if held && asked < PRIORITY_HIGHEST { PRIORITY_HIGHEST } else { asked }
}

/// Lower levels the title asked for a held thread, given highest instead.
static HELD_CALLS: AtomicU64 = AtomicU64::new(0);

/// A title image's priority for a thread: the host's call as it is, but for
/// a recording thread `VICITY_RECORD_PRIORITY` raised, which stays at least at
/// highest ([`held_priority`]). The source project holds its raised threads
/// the same way against the title's later calls (`recordside.rs`
/// `title_priority`), so that they do not depend on whether the title sets a
/// thread's priority before or after placing it.
pub extern "system" fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32 {
    let set = host!("kernel32.dll", "SetThreadPriority": extern "system" fn(*mut c_void, i32) -> i32);
    let held = recording_on() && {
        let id = thread_id(thread);
        id != 0 && HELD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(listed, _)| listed == id)
    };
    let given = held_priority(priority, held);
    if given != priority && HELD_CALLS.fetch_add(1, Relaxed) == 0 {
        tracing::info!(
            asked = priority,
            "recording threads: the title asks a lower priority for a raised one; held at highest (VICITY_RECORD_PRIORITY)"
        );
    }
    set(thread, given)
}

/// The title's placement of a thread: not passed on, or translated from the
/// console's processors to the host's, by the mode (the module's text).
pub extern "system" fn SetThreadGroupAffinity(
    thread: *mut c_void,
    affinity: *const GroupAffinity,
    previous: *mut GroupAffinity,
) -> i32 {
    let set = host!("kernel32.dll", "SetThreadGroupAffinity": extern "system" fn(*mut c_void, *const GroupAffinity, *mut GroupAffinity) -> i32);
    if affinity.is_null() {
        return set(thread, affinity, previous);
    }
    // SAFETY: the title passes a `GROUP_AFFINITY`.
    let asked = unsafe { affinity.read_unaligned() };
    recording_priority(thread, asked.mask as u64);
    let placed = if mode() == Mode::Title { placed(asked.mask as u64) } else { Placed::Dropped };
    match placed {
        Placed::AsItIs => set(thread, affinity, previous),
        Placed::Host(mask) => {
            // (The group as the title has it: it reads the thread's own
            // first, and the cores are all of group 0.)
            let host = GroupAffinity { mask: mask as usize, ..asked };
            let done = set(thread, &host, previous);
            said(asked.mask as u64, Some(mask), done != 0);
            done
        }
        Placed::Dropped => {
            said(asked.mask as u64, None, true);
            if previous.is_null() {
                return 1;
            }
            // What the thread has, as the call would have told it.
            let get = host!("kernel32.dll", "GetThreadGroupAffinity": extern "system" fn(*mut c_void, *mut GroupAffinity) -> i32);
            get(thread, previous)
        }
    }
}

/// What `VICITY_PRIORITY_BOOST` asks for about the title's
/// `SetProcessPriorityBoost`. The title turns the host's wake-up boost off
/// for the whole process at its start (title+0x21b5cf7, the source
/// project's reading), so the layer's threads lose it too: a thread woken
/// from a wait (a frame thread its event wakes) then waits its turn behind
/// the title's busy ones at the same level.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Boost {
    /// A call asking the boost off is answered done and not passed on, so it
    /// stays on as for any Windows process; a call asking it on is passed on.
    Keep,
    /// Every call passed on as asked, and said.
    Report,
    /// Every call passed on as asked (as before the switch).
    Off,
}

/// `VICITY_PRIORITY_BOOST` unset: keep. The source projects keep the boost by
/// default (DropItLikeItsHot since larp-dilih 1.2.3, vodka); measured
/// together with the denormals flushed, [`DENORMALS_FLUSH_DEFAULT`].
const PRIORITY_BOOST_DEFAULT: Boost = Boost::Keep;

/// What `VICITY_PRIORITY_BOOST` asks for; `Err` none of its values.
fn boost_from(value: Option<&str>) -> Result<Boost, &str> {
    match value.map(str::trim) {
        None | Some("") => Ok(PRIORITY_BOOST_DEFAULT),
        Some(v) if ["keep", "1", "on"].iter().any(|w| v.eq_ignore_ascii_case(w)) => Ok(Boost::Keep),
        Some(v) if v.eq_ignore_ascii_case("report") => Ok(Boost::Report),
        Some(v) if ["off", "0", "pass"].iter().any(|w| v.eq_ignore_ascii_case(w)) => Ok(Boost::Off),
        Some(other) => Err(other),
    }
}

/// `VICITY_PRIORITY_BOOST`, read once.
fn boost_mode() -> Boost {
    static MODE: OnceLock<Boost> = OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var("VICITY_PRIORITY_BOOST").ok();
        boost_from(value.as_deref()).unwrap_or_else(|other| {
            tracing::warn!(
                "thread settings: VICITY_PRIORITY_BOOST={other} is none of keep, report and off; {} is used",
                boost_text(PRIORITY_BOOST_DEFAULT)
            );
            PRIORITY_BOOST_DEFAULT
        })
    })
}

fn boost_text(boost: Boost) -> &'static str {
    match boost {
        Boost::Keep => "keep",
        Boost::Report => "report",
        Boost::Off => "off",
    }
}

/// Whether a call asking `disable` is passed on to the host under `boost`.
fn boost_passed_on(boost: Boost, disable: bool) -> bool {
    !(boost == Boost::Keep && disable)
}

/// Whether this process's wake boost is on now (`None`: not told).
fn boost_on_now() -> Option<bool> {
    let process = host!("kernel32.dll", "GetCurrentProcess": extern "system" fn() -> *mut c_void)();
    let get = host!("kernel32.dll", "GetProcessPriorityBoost": extern "system" fn(*mut c_void, *mut i32) -> i32);
    let mut disabled = 0i32;
    (get(process, &mut disabled) != 0).then_some(disabled == 0)
}

fn boost_now_text() -> &'static str {
    match boost_on_now() {
        Some(true) => "on",
        Some(false) => "off",
        None => "not told",
    }
}

/// The title's `SetProcessPriorityBoost`, by `VICITY_PRIORITY_BOOST` ([`Boost`]).
pub extern "system" fn SetProcessPriorityBoost(process: *mut c_void, disable: i32) -> i32 {
    let set = host!("kernel32.dll", "SetProcessPriorityBoost": extern "system" fn(*mut c_void, i32) -> i32);
    let boost = boost_mode();
    if boost == Boost::Off {
        return set(process, disable);
    }
    if !boost_passed_on(boost, disable != 0) {
        tracing::info!(
            "thread settings: the title asks the process's wake-up boost off; answered done, not passed on \
             (VICITY_PRIORITY_BOOST=keep); the boost is {} now",
            boost_now_text()
        );
        return 1;
    }
    let done = set(process, disable);
    tracing::info!(
        disable,
        done,
        "thread settings: the title's SetProcessPriorityBoost, passed on as asked (VICITY_PRIORITY_BOOST={}); the boost \
         is {} now",
        boost_text(boost),
        boost_now_text()
    );
    done
}

/// Says once which thread settings are in effect (the module's text).
fn said_thread_settings() {
    let flush = flush_denormals();
    let boost = boost_mode();
    tracing::info!(
        denormals = if flush { "flush" } else { "keep" },
        priority_boost = boost_text(boost),
        record_priority = recording_on(),
        "thread settings: the title's threads {} (VICITY_DENORMALS); the title's call turning the wake-up boost off \
         {} (VICITY_PRIORITY_BOOST), the boost is {} now; recording and frame threads {} (VICITY_RECORD_PRIORITY)",
        if flush { "flush denormal floats to zero, the layer's own keep the host's mode" } else { "keep the host's float mode" },
        match boost {
            Boost::Keep => "is answered done and not passed on",
            Boost::Report => "is passed on and said",
            Boost::Off => "is passed on",
        },
        boost_now_text(),
        if recording_on() { "raised to highest, recording threads held there" } else { "as the title and the layer set them" }
    );
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "placement",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-processtopology-*",
            "api-ms-win-core-processthreads-*",
        ],
        exports: vec![
            hle_export!(SetThreadGroupAffinity),
            hle_export!(SetThreadAffinityMask),
            hle_export!(CreateThread),
            hle_export!(SetThreadPriority),
            hle_export!(SetProcessPriorityBoost),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::{CONSOLE_PROCESSORS, largest_cache_mask};

    #[test]
    fn symmetric_l3_domains_choose_one_when_enabled() {
        let first = 0xffff;
        let second = 0xffff_0000;
        assert_eq!(largest_cache_mask(&[(32, second), (32, first)], first | second, true), first);
        assert_eq!(largest_cache_mask(&[(32, second), (32, first)], first | second, false), first | second);
    }

    #[test]
    fn symmetric_l3_domains_smaller_than_console_keep_union() {
        let first = 0x0fff;
        let second = 0x0fff_0000;
        assert_eq!(largest_cache_mask(&[(32, first), (32, second)], first | second, true), first | second);
    }

    #[test]
    fn symmetric_l3_tie_uses_console_processor_threshold() {
        let fourteen = (1u64 << CONSOLE_PROCESSORS) - 1;
        let second_fourteen = fourteen << 16;
        assert_eq!(
            largest_cache_mask(&[(32, second_fourteen), (32, fourteen)], fourteen | second_fourteen, true),
            fourteen
        );
        let thirteen = (1u64 << (CONSOLE_PROCESSORS - 1)) - 1;
        let second_thirteen = thirteen << 16;
        assert_eq!(
            largest_cache_mask(&[(32, second_thirteen), (32, thirteen)], thirteen | second_thirteen, true),
            thirteen | second_thirteen
        );
    }
}

#[cfg(test)]
mod thread_settings_tests {
    use super::*;

    #[test]
    fn denormals_switch_parses() {
        assert_eq!(denormals_from(None), Ok(DENORMALS_FLUSH_DEFAULT));
        assert_eq!(denormals_from(Some(" ")), Ok(DENORMALS_FLUSH_DEFAULT));
        for flush in ["flush", " FLUSH ", "1", "on"] {
            assert_eq!(denormals_from(Some(flush)), Ok(true), "{flush:?}");
        }
        for keep in ["keep", "Keep", "0", "off"] {
            assert_eq!(denormals_from(Some(keep)), Ok(false), "{keep:?}");
        }
        assert_eq!(denormals_from(Some("maybe")), Err("maybe"));
    }

    #[test]
    fn priority_boost_switch_parses() {
        assert_eq!(boost_from(None), Ok(PRIORITY_BOOST_DEFAULT));
        assert_eq!(boost_from(Some("")), Ok(PRIORITY_BOOST_DEFAULT));
        for keep in ["keep", "KEEP", "1", "on"] {
            assert_eq!(boost_from(Some(keep)), Ok(Boost::Keep), "{keep:?}");
        }
        assert_eq!(boost_from(Some(" report ")), Ok(Boost::Report));
        for off in ["off", "0", "pass"] {
            assert_eq!(boost_from(Some(off)), Ok(Boost::Off), "{off:?}");
        }
        assert_eq!(boost_from(Some("allow")), Err("allow"));
    }

    #[test]
    fn record_priority_switch_parses() {
        for on in ["1", " on ", "ON", "true", "TRUE", "True", "yes"] {
            assert_eq!(record_priority_from(Some(on)), Some(true), "{on:?}");
        }
        for off in ["0", " off", "OFF", "false", "FALSE", "no", "NO"] {
            assert_eq!(record_priority_from(Some(off)), Some(false), "{off:?}");
        }
        for default in [None, Some(""), Some(" "), Some("auto"), Some("AUTO"), Some("disable"), Some("2")] {
            assert_eq!(record_priority_from(default), None, "{default:?}");
        }
    }

    /// Unset: on with enough processors for the title's threads, off with
    /// fewer or when the host would not say (0).
    #[test]
    fn record_priority_default_by_processors() {
        for few in [0, 1, 4, 6, 8, RECORD_PRIORITY_MIN_PROCESSORS - 1] {
            assert!(!record_priority_default(few), "{few}");
        }
        for many in [RECORD_PRIORITY_MIN_PROCESSORS, 16, 24, 32, 64] {
            assert!(record_priority_default(many), "{many}");
        }
    }

    /// Denormals: the title's threads only, and only when asked.
    #[test]
    fn only_title_threads_flush() {
        assert!(flushes(Kind::Title, true));
        assert!(!flushes(Kind::Frame, true));
        assert!(!flushes(Kind::Worker, true));
        for kind in [Kind::Title, Kind::Frame, Kind::Worker] {
            assert!(!flushes(kind, false), "{kind:?}");
        }
    }

    /// Priority: the layer's frame threads and the title's threads placed on
    /// the recording processors alone, under the switch only.
    #[test]
    fn raised_threads() {
        assert!(raised(Kind::Frame, None, true));
        assert!(raised(Kind::Title, Some(RECORDING_PROCESSORS), true));
        assert!(raised(Kind::Title, Some(1 << 8), true));
        assert!(raised(Kind::Title, Some(1 << 12), true));
        // Also on a task worker's processor, none, or none given: not raised.
        assert!(!raised(Kind::Title, Some(RECORDING_PROCESSORS | 1), true));
        assert!(!raised(Kind::Title, Some(1 << 13), true));
        assert!(!raised(Kind::Title, Some(0), true));
        assert!(!raised(Kind::Title, None, true));
        assert!(!raised(Kind::Worker, Some(RECORDING_PROCESSORS), true));
        for kind in [Kind::Title, Kind::Frame, Kind::Worker] {
            assert!(!raised(kind, Some(RECORDING_PROCESSORS), false), "{kind:?}");
        }
    }

    /// A held thread stays at highest at least; others get what is asked.
    #[test]
    fn held_threads_keep_highest() {
        // idle, lowest, normal, above normal: highest.
        for asked in [-15, -2, 0, 1] {
            assert_eq!(held_priority(asked, true), PRIORITY_HIGHEST, "{asked}");
            assert_eq!(held_priority(asked, false), asked, "{asked}");
        }
        assert_eq!(held_priority(PRIORITY_HIGHEST, true), PRIORITY_HIGHEST);
        // Time critical, and the background mode's begin and end: as asked.
        for asked in [15, 0x10000, 0x20000] {
            assert_eq!(held_priority(asked, true), asked, "{asked:#x}");
        }
    }

    /// A held thread is listed by id while it runs, taken off when asked,
    /// and let go once it has ended.
    #[test]
    fn held_threads_listed_while_they_run() {
        use std::os::windows::io::AsRawHandle;
        let listed = |id: u32| HELD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&(held, _)| held == id);
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || wait.recv().ok());
        let handle = worker.as_raw_handle();
        let id = thread_id(handle);
        assert_ne!(id, 0);
        hold(handle, true);
        assert!(listed(id));
        hold(handle, false);
        assert!(!listed(id));
        hold(handle, true);
        go.send(()).unwrap();
        worker.join().unwrap();
        // (Any other thread's call lets the ended one go.)
        hold(current_thread(), false);
        assert!(!listed(id));
    }

    #[test]
    fn boost_kept_only_when_asked_off_under_keep() {
        assert!(!boost_passed_on(Boost::Keep, true));
        assert!(boost_passed_on(Boost::Keep, false));
        for boost in [Boost::Report, Boost::Off] {
            assert!(boost_passed_on(boost, true), "{boost:?}");
            assert!(boost_passed_on(boost, false), "{boost:?}");
        }
    }

    #[cfg(target_arch = "x86_64")]
    fn mxcsr() -> u32 {
        let mut csr = 0u32;
        // SAFETY: reads this thread's SSE control word.
        unsafe { std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut csr, options(nostack, preserves_flags)) };
        csr
    }

    /// The smallest denormal times one: itself with the bits off, zero with
    /// them on.
    #[cfg(target_arch = "x86_64")]
    fn denormal_kept() -> bool {
        let tiny = std::hint::black_box(f32::from_bits(1));
        (tiny * std::hint::black_box(1.0f32)).to_bits() != 0
    }

    /// Sets the bits on a scratch thread and reads them back: on, the other
    /// bits as they were, a denormal flushed; a new thread starts without.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn ftz_daz_set_and_read_back_on_a_scratch_thread() {
        let (before, kept_before, after, kept_after) = std::thread::spawn(|| {
            let (before, kept_before) = (mxcsr(), denormal_kept());
            set_ftz_daz();
            (before, kept_before, mxcsr(), denormal_kept())
        })
        .join()
        .unwrap();
        assert_eq!(before & FTZ_DAZ, 0, "a new thread's mxcsr {before:#x}");
        assert!(kept_before);
        // (Control bits: the low six are sticky status flags, the denormal
        // one set by the probe's multiply.)
        const STATUS: u32 = 0x3f;
        assert_eq!(after & !STATUS, (before | FTZ_DAZ) & !STATUS, "mxcsr {before:#x} -> {after:#x}");
        assert!(!kept_after, "the denormal was kept");
        // (This thread's own is untouched.)
        let fresh = std::thread::spawn(mxcsr).join().unwrap();
        assert_eq!(fresh & FTZ_DAZ, 0, "mxcsr {fresh:#x}");
    }

    #[cfg(target_arch = "x86_64")]
    extern "system" fn report(out: *mut c_void) -> u32 {
        // SAFETY: the test passes a `[u32; 2]` that outlives the thread.
        unsafe { out.cast::<[u32; 2]>().write([mxcsr(), u32::from(denormal_kept())]) };
        7
    }

    /// A title image's thread gets its parameter and gives its exit code,
    /// wrapped or not, and flushes as the switch says.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn title_threads_start_as_asked() {
        let mut seen = [0u32; 2];
        let thread = CreateThread(std::ptr::null(), 0, report as *const c_void, (&raw mut seen).cast(), 0, std::ptr::null_mut());
        assert!(!thread.is_null());
        let wait = host!("kernel32.dll", "WaitForSingleObject": extern "system" fn(*mut c_void, u32) -> u32);
        let code = host!("kernel32.dll", "GetExitCodeThread": extern "system" fn(*mut c_void, *mut u32) -> i32);
        assert_eq!(wait(thread, 10_000), 0);
        let mut exit = 0;
        assert!(code(thread, &mut exit) != 0);
        assert_eq!(exit, 7);
        let flush = flush_denormals();
        assert_eq!(seen[0] & FTZ_DAZ, if flush { FTZ_DAZ } else { 0 }, "mxcsr {:#x}", seen[0]);
        assert_eq!(seen[1], u32::from(!flush));
        host!("kernel32.dll", "CloseHandle": extern "system" fn(*mut c_void) -> i32)(thread);
    }
}
