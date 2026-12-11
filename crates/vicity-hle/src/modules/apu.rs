//! The console's audio decoder (`xapu.dll`): Opus packets in, float PCM out,
//! and its sample-rate converter (Opus decoded then converted, or float PCM
//! converted), driven by a pitch that ramps toward a target.
//!
//! A title connects once for one kind of processing, gets a block of memory
//! for its packets and output, and then queues per-stream commands
//! (activate, process, reset, deactivate) and dequeues one result per
//! command. The order of results is the order of commands, and every queued
//! command has its result ready to dequeue, as if decoded when queued.
//!
//! `VICITY_AUDIO_ASYNC` (on by default): a connection's commands run on 1 to 4
//! threads of its own (`THREAD_PRIORITY_HIGHEST`, a quarter of the CPUs),
//! each stream's on one of them in order, between the title queueing a
//! packet and dequeueing its result, not on the title's audio thread. A
//! result dequeued before its thread has run it is run at the dequeue (or,
//! when its thread is running it, waited for): the title never sees a result
//! pending, and gets the same samples, in the same order, as when each
//! command is run as it is queued (`VICITY_AUDIO_ASYNC=0`); each runs in the
//! floating-point mode of the thread that queued it. `1` to `4` set the
//! number of threads. Disconnecting finishes what they were given and joins
//! them. The reverb (`dsp.rs`) stays on the title's thread: the title reads
//! its status a block later and takes a late block as an overrun.
//!
//! Ported (GPL-3.0-or-later, the same layer's lineage): decoders of
//! deactivated streams reused and the decoded packet kept in a buffer of its
//! own, not allocated per packet, after DropItLikeItsHot (`apu.rs`); the
//! decoding threads after vodka 0.4.7 (`LARP_AUDIO_ASYNC`, `apu.rs`), whose
//! dequeue says "pending" for a packet its thread has not decoded yet; here
//! it is decoded then, and the threads are a connection's, joined with it.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::alloc::Layout;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, mpsc};

use opus_pure::OpusDecoder;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetEvent, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_NOTIMPL: HRESULT = 0x8000_4001_u32 as i32;
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
const QUEUE_FULL: HRESULT = 0x8AC8_1000_u32 as i32;
/// No result yet, which titles poll for.
pub(crate) const PENDING_RESULTS: HRESULT = 0x8AC8_1001_u32 as i32;
const INVALID_COMMAND: HRESULT = 0x8AC8_1002_u32 as i32;
const INVALID_STREAM: HRESULT = 0x8AC8_1003_u32 as i32;
const ALREADY_ACTIVE: HRESULT = 0x8AC8_1005_u32 as i32;
const BAD_PACKET: HRESULT = 0x8AC8_1008_u32 as i32;

/// Processing kinds (`XApuProcessType`).
const DECODE_OPUS: u32 = 1;
const DECODE_CONVERT_OPUS: u32 = 2;
const CONVERT_PCM: u32 = 3;

const ACTIVATE: u32 = 1;
const DEACTIVATE: u32 = 2;
const PROCESS: u32 = 3;
const NOTIFY: u32 = 4;
const RESET: u32 = 5;

/// Command options: signal the connection's event when the result is ready;
/// give out converted frames without waiting for a whole output; (with a
/// reset) reset the decoder only.
const SIGNAL: u32 = 1;
const FLUSH: u32 = 2;
const RESET_DECODER: u32 = 4;
/// Connect options.
const DEINTERLEAVED_INPUT: u32 = 2;
const DEINTERLEAVED_OUTPUT: u32 = 4;
const RESULT_EVENT: u32 = 8;

/// The longest Opus packet duration at 48 kHz (120 ms).
const MAX_FRAMES: usize = 5760;

#[repr(C)]
pub struct ConnectInput {
    process: u32,
    streams: u32,
    commands_per_stream: u32,
    memory: u32,
    frames_per_output: u32,
    options: u32,
}

#[repr(C)]
pub struct ConnectOutput {
    memory: *mut c_void,
    result_event: HANDLE,
}

/// What every command starts with, and what its result echoes.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct CommandId {
    kind: u32,
    stream: u32,
    sequence: u32,
    options: u32,
    context: u64,
}

#[repr(C, packed)]
struct Activate {
    id: CommandId,
    channels: u32,
    init_length: u32,
    init: *const c_void,
    start_pitch: f32,
    processing_length: u32,
    processing: *mut c_void,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Process {
    id: CommandId,
    pitch_ramp: f32,
    target_pitch: f32,
    first_frame: u32,
    frame_count: u32,
    input_length: u32,
    input: *const u8,
    output_length: u32,
    output: *mut u8,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ApuResult {
    id: CommandId,
    state: u32,
    state_data: u64,
    usec: u64,
    error: HRESULT,
    frames: u32,
    output_length: u32,
    output: *mut u8,
    pitch: f32,
    input_length: u32,
    input: *const u8,
}

// SAFETY: the raw pointers are title addresses carried through, never
// dereferenced after the result is made.
unsafe impl Send for ApuResult {}

pub struct Connection {
    memory: *mut u8,
    layout: Layout,
    event: HANDLE,
    per_stream: u32,
    shared: Arc<Shared>,
    state: Mutex<State>,
    /// The connection's decoding threads (`VICITY_AUDIO_ASYNC`); none: each
    /// command runs where it is queued.
    workers: Vec<Worker>,
}

/// What a command runs with, on whichever thread runs it.
struct Shared {
    options: u32,
    /// `XApuProcessType`, and the frames of each converted output.
    process: u32,
    chunk: usize,
    /// Each stream, locked while one of its commands runs.
    streams: Vec<Mutex<Option<Stream>>>,
    /// Decoders of deactivated streams, reset, for the next activations
    /// (a new one is a dozen allocations of up to 46 KB, and a crowd that
    /// starts to yell activates many streams at once). Taken under a
    /// stream's lock, never the other way round.
    spare: Mutex<Vec<OpusDecoder>>,
    #[cfg(test)]
    test: tests::Hooks,
}

struct State {
    /// Results not yet dequeued, per stream.
    queued: Vec<u32>,
    results: VecDeque<Entry>,
    commands: u32,
    dequeued: u32,
    /// The decoded frames of the packet at hand, for commands run on the
    /// title's thread, kept between commands: a 46 KB allocation a packet
    /// goes through the process heap's lock, shared with every thread.
    scratch: Vec<f32>,
}

/// A queued command's result: made, or its command handed to a decoding
/// thread.
enum Entry {
    Ready(ApuResult),
    Queued(Arc<Pending>),
}

/// A command handed to a decoding thread. It is run once, by its thread or
/// by the dequeue that comes first, under its stream's lock; its result is
/// set before that lock is given back.
struct Pending {
    id: CommandId,
    command: Command,
    /// The floating-point mode (flush to zero, rounding) of the thread that
    /// queued it, which it runs in, as where queued.
    mxcsr: u32,
    taken: AtomicBool,
    result: OnceLock<ApuResult>,
}

// SAFETY: the raw pointers are title addresses in the connection memory,
// which disconnecting frees only after joining the threads that run these.
unsafe impl Send for Pending {}
// SAFETY: as above; `taken` and `result` are the only state shared.
unsafe impl Sync for Pending {}

/// A command as queued, read out of the title's struct.
enum Command {
    Activate { channels: u32, start_pitch: f32 },
    Deactivate,
    Reset,
    Notify,
    Process(Process),
}

/// One decoding thread and its commands, in the order queued.
struct Worker {
    commands: mpsc::Sender<Arc<Pending>>,
    thread: std::thread::JoinHandle<()>,
}

fn lock(c: &Connection) -> std::sync::MutexGuard<'_, State> {
    c.state.lock().unwrap_or_else(|e| e.into_inner())
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `VICITY_AUDIO_ASYNC`: the decoding threads a connection gets. On (unset,
/// `on`): a quarter of the CPUs, 1 to 4; `1` to `4`: that many; `0` or
/// `off`: none, each command runs where it is queued.
fn workers_wanted() -> usize {
    static WANTED: OnceLock<usize> = OnceLock::new();
    *WANTED.get_or_init(|| {
        let default = (std::thread::available_parallelism().map_or(4, |n| n.get()) / 4).clamp(1, 4);
        let value = std::env::var("VICITY_AUDIO_ASYNC").ok();
        let wanted = match value.as_deref().map(str::trim) {
            None | Some("" | "on") => default,
            Some("0" | "off") => 0,
            Some(v) => match v.parse::<usize>() {
                Ok(n @ 1..=4) => n,
                _ => {
                    tracing::warn!(value = v, "VICITY_AUDIO_ASYNC: not 0, off, on or 1 to 4; taken as on");
                    default
                }
            },
        };
        tracing::info!(
            threads = wanted,
            "audio decoder: Opus packets decoded on threads of their own (VICITY_AUDIO_ASYNC; 0: where queued)"
        );
        wanted
    })
}

/// Starts up to `count` decoding threads for a connection; fewer if the
/// system gives fewer.
fn start_workers(shared: &Arc<Shared>, count: usize) -> Vec<Worker> {
    (0..count)
        .map_while(|i| {
            let (commands, queued) = mpsc::channel::<Arc<Pending>>();
            let shared = Arc::clone(shared);
            let thread = std::thread::Builder::new()
                .name(format!("vicity Opus decoder {i}"))
                .spawn(move || {
                    // SAFETY: this thread's own pseudo handle.
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
                    let mut scratch = Vec::new();
                    while let Ok(pending) = queued.recv() {
                        #[cfg(test)]
                        shared.test.before_taking();
                        settle(&shared, &pending, &mut scratch, || {
                            #[cfg(test)]
                            shared.test.while_running();
                        });
                    }
                    #[cfg(test)]
                    shared.test.ended();
                });
            match thread {
                Ok(thread) => Some(Worker { commands, thread }),
                Err(e) => {
                    tracing::warn!(error = %e, started = i, "audio decoder: a decoding thread did not start");
                    None
                }
            }
        })
        .collect()
}

/// Runs `pending` unless a thread has taken it already, in which case it
/// has run once its stream's lock is had here. `running` is called once it
/// is taken, under the lock.
fn settle(shared: &Shared, pending: &Pending, scratch: &mut Vec<f32>, running: impl FnOnce()) {
    let mut slot = locked(&shared.streams[pending.id.stream as usize]);
    if pending.taken.swap(true, Ordering::Relaxed) {
        return;
    }
    let mode = mxcsr();
    set_mxcsr(pending.mxcsr);
    running();
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(shared, &mut slot, pending.id, &pending.command, scratch)
    }));
    set_mxcsr(mode);
    let result = ran.unwrap_or_else(|_| {
        tracing::error!(stream = { pending.id.stream }, "audio decoder: a command panicked; its stream deactivated");
        *slot = None;
        ApuResult { error: E_FAIL, ..blank(pending.id) }
    });
    let _ = pending.result.set(result);
}

/// This thread's floating-point mode (SSE control and status).
fn mxcsr() -> u32 {
    let mut mode = 0u32;
    #[cfg(target_arch = "x86_64")]
    // SAFETY: stores this thread's MXCSR into a local.
    unsafe {
        std::arch::asm!("stmxcsr [{}]", in(reg) &raw mut mode, options(nostack, preserves_flags))
    };
    mode
}

fn set_mxcsr(mode: u32) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: loads an MXCSR read by `mxcsr`, so its reserved bits are clear.
    unsafe {
        std::arch::asm!("ldmxcsr [{}]", in(reg) &raw const mode, options(nostack, preserves_flags))
    };
    #[cfg(not(target_arch = "x86_64"))]
    let _ = mode;
}

/// A result before its command has run.
fn blank(id: CommandId) -> ApuResult {
    ApuResult {
        id,
        state: 0,
        state_data: 0,
        usec: 0,
        error: S_OK,
        frames: 0,
        output_length: 0,
        output: std::ptr::null_mut(),
        pitch: 1.0,
        input_length: 0,
        input: std::ptr::null(),
    }
}

pub extern "system" fn XApuConnect(
    input: *const ConnectInput,
    output: *mut ConnectOutput,
    handle: *mut *mut Connection,
) -> HRESULT {
    connect_with_workers(input, output, handle, workers_wanted())
}

fn connect_with_workers(
    input: *const ConnectInput,
    output: *mut ConnectOutput,
    handle: *mut *mut Connection,
    workers: usize,
) -> HRESULT {
    if input.is_null() || output.is_null() || handle.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    let input = unsafe { &*input };
    if !(1..=500).contains(&input.streams)
        || !(1..=16).contains(&input.commands_per_stream)
        || input.memory == 0
    {
        return E_INVALIDARG;
    }
    // Converted outputs come in one of these sizes; decoding alone has none.
    match (input.process, input.frames_per_output) {
        (DECODE_OPUS, 0) => {}
        (DECODE_CONVERT_OPUS | CONVERT_PCM, 256 | 480 | 512 | 960 | 1024) => {}
        (DECODE_OPUS | DECODE_CONVERT_OPUS | CONVERT_PCM, _) => return E_INVALIDARG,
        (process, _) => {
            tracing::warn!(process, "audio decoder: unknown processing kind");
            return E_NOTIMPL;
        }
    }
    let Ok(layout) = Layout::from_size_align(input.memory as usize, 16) else {
        return E_INVALIDARG;
    };
    // SAFETY: non-zero size.
    let memory = unsafe { std::alloc::alloc_zeroed(layout) };
    if memory.is_null() {
        return E_OUTOFMEMORY;
    }
    let event = if input.options & RESULT_EVENT != 0 {
        // SAFETY: plain auto-reset event, no name.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            // SAFETY: allocated above with `layout`.
            unsafe { std::alloc::dealloc(memory, layout) };
            return E_OUTOFMEMORY;
        }
        event
    } else {
        std::ptr::null_mut()
    };
    let streams = input.streams as usize;
    tracing::info!(
        streams,
        memory = input.memory,
        options = input.options,
        "audio decoder connected"
    );
    let shared = Arc::new(Shared {
        options: input.options,
        process: input.process,
        chunk: input.frames_per_output as usize,
        streams: (0..streams).map(|_| Mutex::new(None)).collect(),
        spare: Mutex::new(Vec::new()),
        #[cfg(test)]
        test: tests::Hooks::default(),
    });
    let connection = Box::new(Connection {
        memory,
        layout,
        event,
        per_stream: input.commands_per_stream,
        workers: start_workers(&shared, workers),
        shared,
        state: Mutex::new(State {
            queued: vec![0; streams],
            results: VecDeque::new(),
            commands: 0,
            dequeued: 0,
            scratch: Vec::new(),
        }),
    });
    // SAFETY: checked non-null.
    unsafe {
        output.write(ConnectOutput {
            memory: memory.cast(),
            result_event: event,
        });
        handle.write(Box::into_raw(connection));
    }
    S_OK
}

pub extern "system" fn XApuDisconnect(handle: *mut Connection) -> HRESULT {
    if handle.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XApuConnect`; disconnected once.
    let mut connection = unsafe { Box::from_raw(handle) };
    // The decoding threads run what they were given (into the memory freed
    // below) and end once their queues are closed.
    let (queues, threads): (Vec<_>, Vec<_>) =
        std::mem::take(&mut connection.workers).into_iter().map(|w| (w.commands, w.thread)).unzip();
    drop(queues);
    for thread in threads {
        if thread.join().is_err() {
            tracing::error!("audio decoder: a decoding thread panicked");
        }
    }
    if !connection.event.is_null() {
        // SAFETY: our event.
        unsafe { CloseHandle(connection.event) };
    }
    // SAFETY: allocated in `XApuConnect` with this layout.
    unsafe { std::alloc::dealloc(connection.memory, connection.layout) };
    S_OK
}

pub extern "system" fn XApuEnqueueCommand(
    handle: *mut Connection,
    command: *const CommandId,
    total: *mut u32,
) -> HRESULT {
    if handle.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a connection from `XApuConnect`; every command starts with an id.
    let (connection, id) = unsafe { (&*handle, command.read_unaligned()) };
    let mut state = lock(connection);
    let state = &mut *state;
    let stream = id.stream as usize;
    if stream >= connection.shared.streams.len() {
        return INVALID_STREAM;
    }
    if state.queued[stream] >= connection.per_stream {
        return QUEUE_FULL;
    }
    let command = match id.kind {
        ACTIVATE => {
            // SAFETY: an activate command is this struct.
            let activate = unsafe { command.cast::<Activate>().read_unaligned() };
            Command::Activate { channels: activate.channels, start_pitch: activate.start_pitch }
        }
        DEACTIVATE => Command::Deactivate,
        RESET => Command::Reset,
        NOTIFY => Command::Notify,
        // SAFETY: a process command is this struct.
        PROCESS => Command::Process(unsafe { command.cast::<Process>().read_unaligned() }),
        _ => return INVALID_COMMAND,
    };
    // A stream's commands go to one thread, in the order queued (this lock
    // held), and are run there in that order.
    let entry = match connection.workers.get(stream % connection.workers.len().max(1)) {
        Some(worker) => {
            let mxcsr = mxcsr();
            let pending = Arc::new(Pending { id, command, mxcsr, taken: AtomicBool::new(false), result: OnceLock::new() });
            // Its thread gone (it never is): the dequeue runs it, after the
            // stream's commands before it.
            let _ = worker.commands.send(Arc::clone(&pending));
            Entry::Queued(pending)
        }
        None => {
            let mut slot = locked(&connection.shared.streams[stream]);
            Entry::Ready(run(&connection.shared, &mut slot, id, &command, &mut state.scratch))
        }
    };
    state.queued[stream] += 1;
    state.commands = state.commands.wrapping_add(1);
    state.results.push_back(entry);
    if !total.is_null() {
        // SAFETY: optional out parameter.
        unsafe { total.write(state.commands) };
    }
    if id.options & SIGNAL != 0 && !connection.event.is_null() {
        // SAFETY: our event.
        unsafe { SetEvent(connection.event) };
    }
    S_OK
}

/// Runs one command on its stream (`slot`, locked) and makes its result.
fn run(shared: &Shared, slot: &mut Option<Stream>, id: CommandId, command: &Command, scratch: &mut Vec<f32>) -> ApuResult {
    let stream = id.stream as usize;
    let mut result = blank(id);
    match *command {
        Command::Activate { channels, start_pitch } => {
            tracing::debug!(stream, channels, process = shared.process, "audio stream activated");
            result.error = if slot.is_some() {
                ALREADY_ACTIVE
            } else {
                match Stream::new(shared.process, channels, start_pitch, &shared.spare) {
                    Some(s) => {
                        *slot = Some(s);
                        S_OK
                    }
                    None => {
                        tracing::warn!(stream, channels, process = shared.process, "audio decoder: a stream of these channels is not taken");
                        E_INVALIDARG
                    }
                }
            };
        }
        Command::Deactivate => {
            if let Some(Stream { decoder: Some(mut d), .. }) = slot.take()
                && d.reset_state().is_ok()
            {
                locked(&shared.spare).push(d);
            }
            #[cfg(feature = "diagnostics")]
            opus_log(std::ptr::from_ref(shared) as usize, stream, None);
        }
        Command::Reset => {
            if let Some(s) = slot {
                s.reset(id.options & RESET_DECODER != 0);
            }
        }
        Command::Notify => {}
        Command::Process(ref command) => {
            match slot {
                Some(Stream { decoder: Some(d), converter: None, .. }) => {
                    process(d, shared.options, command, scratch, &mut result);
                }
                Some(s) => s.convert(shared, command, scratch, &mut result),
                None => result.error = INVALID_STREAM,
            }
            #[cfg(feature = "diagnostics")]
            opus_log(std::ptr::from_ref(shared) as usize, stream, Some(result.frames));
        }
    }
    report(&id, shared.process, &result);
    result
}

/// The first commands of each outcome are logged (CodeFloe #243: music silent while voices and
/// effects play, with nothing in the log): the first packet decoded, and the first 16 refused
/// with what they were.
fn report(id: &CommandId, process: u32, result: &ApuResult) {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    static DECODED: AtomicBool = AtomicBool::new(false);
    static REFUSED: AtomicU32 = AtomicU32::new(0);
    let (kind, stream, error) = (id.kind, id.stream, result.error);
    let (frames, bytes, input) = (result.frames, result.input_length, result.input);
    if error == S_OK {
        if kind == PROCESS && frames > 0 && !DECODED.swap(true, Ordering::Relaxed) {
            tracing::info!(process, frames, bytes, "audio decoder: first packet decoded");
        }
        return;
    }
    if REFUSED.fetch_add(1, Ordering::Relaxed) >= 16 {
        return;
    }
    let head: Vec<u8> = if input.is_null() || bytes == 0 {
        Vec::new()
    } else {
        // SAFETY: the title's input in its connection memory, as decoded above.
        unsafe { std::slice::from_raw_parts(input, (bytes as usize).min(8)) }.to_vec()
    };
    tracing::warn!(
        kind,
        stream,
        process,
        error = format_args!("{error:#x}"),
        bytes,
        head = format_args!("{head:02x?}"),
        "audio decoder: command refused (the first 16 are logged)"
    );
}

/// An active stream: its Opus decoder (decoding kinds) and its converter
/// (converting kinds).
struct Stream {
    decoder: Option<OpusDecoder>,
    converter: Option<Converter>,
}

impl Stream {
    /// Its decoder is a spare one of these channels if there is one (reset
    /// when it was put there), else a new one.
    fn new(process: u32, channels: u32, start_pitch: f32, spare: &Mutex<Vec<OpusDecoder>>) -> Option<Stream> {
        if !(1..=2).contains(&channels) {
            return None;
        }
        let channels = channels as usize;
        let decoder = match process {
            CONVERT_PCM => None,
            _ => {
                let mut spare = locked(spare);
                match spare.iter().rposition(|d| d.channels() == channels) {
                    Some(at) => Some(spare.swap_remove(at)),
                    None => Some(OpusDecoder::new(48_000, channels).ok()?),
                }
            }
        };
        let converter = (process != DECODE_OPUS).then(|| Converter::new(channels, start_pitch));
        Some(Stream { decoder, converter })
    }

    /// Back to as activated: the decoder and the converter, or with
    /// `XApuCommandOptions::Decoder` the decoder only.
    fn reset(&mut self, decoder_only: bool) {
        if let Some(d) = &mut self.decoder {
            let _ = d.reset_state();
        }
        if let Some(c) = &mut self.converter
            && !decoder_only
        {
            c.reset();
        }
    }

    /// One command of a converting kind: its frames (an Opus packet decoded,
    /// from `first_frame` on and at most `frame_count`, or the title's float
    /// PCM) go into the converter, and a whole output of converted frames
    /// comes out once there is one (all there is, with `Flush`).
    fn convert(&mut self, shared: &Shared, command: &Process, scratch: &mut Vec<f32>, result: &mut ApuResult) {
        let Some(converter) = &mut self.converter else {
            result.error = INVALID_STREAM;
            return;
        };
        let channels = converter.channels;
        let (input, input_length) = (command.input, command.input_length);
        let (output, output_length) = (command.output, command.output_length);
        (result.input, result.input_length, result.output) = (input, input_length, output);
        if input.is_null() || output.is_null() {
            result.error = E_INVALIDARG;
            return;
        }
        // SAFETY: the title's input in its connection memory.
        let bytes = unsafe { std::slice::from_raw_parts(input, input_length as usize) };
        let pcm: Vec<f32>;
        let frames: &[f32] = match &mut self.decoder {
            Some(decoder) => {
                let pcm = room(scratch, channels);
                let Ok(decoded) = decoder.decode(bytes, MAX_FRAMES, pcm) else {
                    result.error = BAD_PACKET;
                    return;
                };
                let first = (command.first_frame as usize).min(decoded);
                let count = (decoded - first).min(command.frame_count as usize);
                &pcm[first * channels..(first + count) * channels]
            }
            None => {
                let samples: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
                let count = samples.len() / channels;
                pcm = if shared.options & DEINTERLEAVED_INPUT != 0 && channels == 2 {
                    (0..count).flat_map(|i| [samples[i], samples[count + i]]).collect()
                } else {
                    samples[..count * channels].to_vec()
                };
                &pcm
            }
        };
        let unconverted_before = converter.input.len() / channels;
        converter.input.extend_from_slice(frames);
        let used = converter.run(command.target_pitch, command.pitch_ramp);
        let used_here = used.min(unconverted_before + frames.len() / channels);

        let chunk = shared.chunk;
        let deinterleaved = shared.options & DEINTERLEAVED_OUTPUT != 0 && channels == 2;
        let ready = converter.output.len() / channels;
        let flush = command.id.options & FLUSH != 0;
        let mut give = if ready >= chunk { chunk } else if flush { ready } else { 0 };
        // Room: a deinterleaved output has its second channel at `chunk`.
        let room = output_length as usize / 4;
        give = give.min(if deinterleaved { room.saturating_sub(chunk).min(chunk) } else { room / channels });
        let out: Vec<f32> = converter.output.drain(..give * channels).collect();
        // SAFETY: inside the title's output buffer of `output_length` bytes
        // (checked against `room` above), written as bytes: it need not be
        // aligned.
        let write = |at: usize, v: f32| unsafe { output.add(at * 4).cast::<[u8; 4]>().write_unaligned(v.to_le_bytes()) };
        for i in 0..give {
            if deinterleaved {
                write(i, out[2 * i]);
                write(chunk + i, out[2 * i + 1]);
            } else {
                for c in 0..channels {
                    write(i * channels + c, out[i * channels + c]);
                }
            }
        }
        let left = converter.output.len() / channels;
        result.frames = give as u32;
        result.output_length = match (give, deinterleaved) {
            (0, _) => 0,
            (_, true) => ((chunk + give) * 4) as u32,
            _ => (give * channels * 4) as u32,
        };
        result.pitch = converter.pitch;
        result.state = (u32::from(give > 0) * OUTPUT_READY)
            | if left >= chunk { MORE_OUTPUT_AVAILABLE } else { NEED_MORE_INPUT };
        // As u16s: converted frames kept, input frames converted by this
        // command, an internal value, input frames kept unconverted.
        let kept = (converter.input.len() / channels) as u64;
        result.state_data = (left as u64).min(0xffff) | (used_here as u64).min(0xffff) << 16 | kept.min(0xffff) << 48;
    }
}

/// `XApuStateOptions`.
const OUTPUT_READY: u32 = 1;
const NEED_MORE_INPUT: u32 = 2;
const MORE_OUTPUT_AVAILABLE: u32 = 4;

/// The pitches the converter takes (1/8 to 8/1).
const PITCHES: std::ops::RangeInclusive<f32> = 0.125..=8.0;

/// A stream's sample-rate converter: `pitch` input frames per output frame,
/// read between neighbouring input frames (linear), the pitch moving toward
/// each command's target by its ramp rate per output frame.
struct Converter {
    channels: usize,
    start_pitch: f32,
    pitch: f32,
    /// Input frames not used up yet (interleaved), and where in them the
    /// next output frame is read.
    input: Vec<f32>,
    pos: f64,
    /// Converted frames not given out yet (interleaved).
    output: VecDeque<f32>,
}

impl Converter {
    fn new(channels: usize, start_pitch: f32) -> Converter {
        let start_pitch = if start_pitch.is_finite() { start_pitch.clamp(*PITCHES.start(), *PITCHES.end()) } else { 1.0 };
        Converter { channels, start_pitch, pitch: start_pitch, input: Vec::new(), pos: 0.0, output: VecDeque::new() }
    }

    fn reset(&mut self) {
        *self = Converter::new(self.channels, self.start_pitch);
    }

    /// Converts as far as the input reaches (an output frame needs the
    /// input frame after its position); the input frames used up.
    // shortcut: linear interpolation, not the hardware's filter.
    fn run(&mut self, target: f32, ramp: f32) -> usize {
        let channels = self.channels;
        let frames = self.input.len() / channels;
        let target = if target.is_finite() { target.clamp(*PITCHES.start(), *PITCHES.end()) } else { self.pitch };
        let ramp = ramp.abs();
        while (self.pos as usize) + 1 < frames {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for c in 0..channels {
                let (a, b) = (self.input[i * channels + c], self.input[(i + 1) * channels + c]);
                self.output.push_back(a + (b - a) * t);
            }
            self.pos += f64::from(self.pitch);
            // No ramp: straight to the target.
            self.pitch = if ramp == 0.0 {
                target
            } else if self.pitch < target {
                (self.pitch + ramp).min(target)
            } else {
                (self.pitch - ramp).max(target)
            };
        }
        let used = (self.pos as usize).min(frames);
        self.input.drain(..used * channels);
        self.pos -= used as f64;
        used
    }
}

/// `VICITY_VOICE_LOG=<ms>`: every `ms`, a line per active stream with the
/// frames decoded for it since it was activated (`None`: deactivated).
#[cfg(feature = "diagnostics")]
fn opus_log(connection: usize, stream: usize, frames: Option<u32>) {
    use std::collections::BTreeMap;
    use std::time::Instant;
    type Log = (Option<Instant>, BTreeMap<(usize, usize), u64>);
    static LOG: Mutex<Log> = Mutex::new((None, BTreeMap::new()));
    let Some(ms) = std::env::var("VICITY_VOICE_LOG").ok().and_then(|v| v.trim().parse::<u128>().ok()) else {
        return;
    };
    let mut log = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let key = (connection, stream);
    let Some(frames) = frames else {
        log.1.remove(&key);
        return;
    };
    *log.1.entry(key).or_default() += u64::from(frames);
    if log.0.is_some_and(|t| t.elapsed().as_millis() < ms) {
        return;
    }
    log.0 = Some(Instant::now());
    for (&(connection, stream), &frames) in &log.1 {
        tracing::info!(
            connection = format_args!("{connection:#x}"),
            stream,
            frames,
            "Opus stream position"
        );
    }
}

/// Room in `scratch` for the longest packet of `channels`, kept for the next.
fn room(scratch: &mut Vec<f32>, channels: usize) -> &mut [f32] {
    let needed = MAX_FRAMES * channels;
    if scratch.len() < needed {
        scratch.resize(needed, 0.0);
    }
    &mut scratch[..needed]
}

/// Decodes one packet into the command's output buffer, keeping the frames
/// from `first_frame` on, at most `frame_count` of them.
fn process(decoder: &mut OpusDecoder, options: u32, command: &Process, scratch: &mut Vec<f32>, result: &mut ApuResult) {
    let channels = decoder.channels();
    let (input, input_length) = (command.input, command.input_length);
    let (output, output_length) = (command.output, command.output_length);
    result.input = input;
    result.input_length = input_length;
    result.output = output;
    if input.is_null() || output.is_null() || input_length == 0 {
        result.error = E_INVALIDARG;
        return;
    }
    // SAFETY: the title's packet in its connection memory.
    let packet = unsafe { std::slice::from_raw_parts(input, input_length as usize) };
    let pcm = room(scratch, channels);
    let decoded = match decoder.decode(packet, MAX_FRAMES, pcm) {
        Ok(n) => n,
        Err(_) => {
            result.error = BAD_PACKET;
            return;
        }
    };
    let first = (command.first_frame as usize).min(decoded);
    let frames = (decoded - first)
        .min(command.frame_count as usize)
        .min(output_length as usize / (4 * channels));
    let kept = &pcm[first * channels..(first + frames) * channels];
    let bytes = frames * channels * 4;
    if bytes > 0 {
        // SAFETY: `output` is non-null and holds at least `bytes <= output_length` bytes;
        // writing raw bytes avoids requiring 4-byte alignment on the title's `*mut u8`.
        let out = unsafe { std::slice::from_raw_parts_mut(output, bytes) };
        if options & DEINTERLEAVED_OUTPUT != 0 && channels == 2 {
            let (left, right) = out.split_at_mut(frames * 4);
            let (left, _) = left.as_chunks_mut::<4>();
            let (right, _) = right.as_chunks_mut::<4>();
            for (i, frame) in kept.as_chunks::<2>().0.iter().enumerate() {
                left[i] = frame[0].to_le_bytes();
                right[i] = frame[1].to_le_bytes();
            }
        } else {
            for (dst, &sample) in out.as_chunks_mut::<4>().0.iter_mut().zip(kept) {
                *dst = sample.to_le_bytes();
            }
        }
    }
    result.frames = frames as u32;
    result.output_length = bytes as u32;
}

pub extern "system" fn XApuDequeueResult(handle: *mut Connection, out: *mut ApuResult) -> HRESULT {
    if handle.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a connection from `XApuConnect`.
    let connection = unsafe { &*handle };
    let mut state = lock(connection);
    let state = &mut *state;
    let result = match state.results.pop_front() {
        None => return PENDING_RESULTS,
        Some(Entry::Ready(result)) => result,
        // Not run by its thread yet: run here; being run: wait for it. Never
        // pending, as when it is run where queued. (This lock, then the
        // stream's: the decoding threads take only the stream's.)
        Some(Entry::Queued(pending)) => {
            settle(&connection.shared, &pending, &mut state.scratch, || {});
            *pending.result.get().expect("run under its stream's lock")
        }
    };
    let stream = result.id.stream as usize;
    state.queued[stream] -= 1;
    state.dequeued = state.dequeued.wrapping_add(1);
    // SAFETY: the title passes room for one result.
    unsafe { out.write_unaligned(result) };
    S_OK
}

pub extern "system" fn XApuGetResultCount(handle: *mut Connection, total: *mut u32) -> u32 {
    if handle.is_null() {
        return 0;
    }
    // SAFETY: a connection from `XApuConnect`.
    let state = lock(unsafe { &*handle });
    if !total.is_null() {
        // SAFETY: optional out parameter.
        unsafe { total.write(state.dequeued) };
    }
    state.results.len() as u32
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "apu",
        dlls: &["xapu.dll"],
        exports: vec![
            hle_export!(XApuConnect),
            hle_export!(XApuDisconnect),
            hle_export!(XApuEnqueueCommand),
            hle_export!(XApuDequeueResult),
            hle_export!(XApuGetResultCount),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_pure::{Application, OpusEncoder};
    use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize};

    fn id(kind: u32, stream: u32) -> CommandId {
        CommandId {
            kind,
            stream,
            sequence: 7,
            options: 0,
            context: 0x1234,
        }
    }

    #[test]
    fn the_converter_follows_its_pitch() {
        // Pitch 1: the input as it is (behind by the one frame it needs).
        let mut c = Converter::new(1, 1.0);
        c.input.extend((0..100).map(|i| i as f32));
        assert_eq!(c.run(1.0, 0.0), 99);
        assert_eq!(c.output.iter().copied().collect::<Vec<_>>(), (0..99).map(|i| i as f32).collect::<Vec<_>>());
        // Pitch 2: every other frame; half as many.
        let mut c = Converter::new(2, 2.0);
        c.input.extend((0..200).flat_map(|i| [i as f32, -(i as f32)]));
        c.run(2.0, 0.0);
        assert_eq!(c.output.len() / 2, 100);
        assert_eq!((c.output[2], c.output[3]), (2.0, -2.0));
        // Pitch 0.5: between frames, twice as many.
        let mut c = Converter::new(1, 0.5);
        c.input.extend([0.0, 1.0, 2.0]);
        c.run(0.5, 0.0);
        assert_eq!(c.output.iter().copied().collect::<Vec<_>>(), [0.0, 0.5, 1.0, 1.5]);
        // A ramp moves the pitch by its rate per output frame, up to the target.
        let mut c = Converter::new(1, 1.0);
        c.input.extend(std::iter::repeat_n(0.0, 50));
        c.run(1.5, 0.01);
        assert!((c.pitch - 1.4).abs() < 0.02 || c.pitch == 1.5, "{}", c.pitch);
        c.input.extend(std::iter::repeat_n(0.0, 500));
        c.run(1.5, 0.01);
        assert_eq!(c.pitch, 1.5);
        // Pitches outside 1/8 to 8 are taken to the nearest.
        assert_eq!(Converter::new(1, 20.0).pitch, 8.0);
    }

    fn connect(process: u32, chunk: u32, options: u32) -> (*mut Connection, *mut u8) {
        let input = ConnectInput { process, streams: 2, commands_per_stream: 4, memory: 0x4_0000, frames_per_output: chunk, options };
        let mut output = ConnectOutput { memory: std::ptr::null_mut(), result_event: std::ptr::null_mut() };
        let mut handle = std::ptr::null_mut();
        assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
        (handle, output.memory.cast())
    }

    fn run(handle: *mut Connection, command: *const CommandId) -> ApuResult {
        assert_eq!(XApuEnqueueCommand(handle, command, std::ptr::null_mut()), S_OK);
        let mut result = std::mem::MaybeUninit::<ApuResult>::zeroed();
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        unsafe { result.assume_init() }
    }

    fn activate(stream: u32, channels: u32, pitch: f32) -> Activate {
        Activate {
            id: id(ACTIVATE, stream),
            channels,
            init_length: 0,
            init: std::ptr::null(),
            start_pitch: pitch,
            processing_length: 0,
            processing: std::ptr::null_mut(),
        }
    }

    /// Float PCM converted at pitch 1 comes out in whole outputs of the
    /// connection's size, the rest kept; `Flush` gives out what there is.
    #[test]
    fn pcm_converts_in_whole_outputs() {
        // A converting kind needs an output size; decoding alone has none.
        let bad = ConnectInput { process: CONVERT_PCM, streams: 1, commands_per_stream: 1, memory: 0x1000, frames_per_output: 300, options: 0 };
        let mut out = ConnectOutput { memory: std::ptr::null_mut(), result_event: std::ptr::null_mut() };
        let mut h = std::ptr::null_mut();
        assert_eq!(XApuConnect(&bad, &mut out, &mut h), E_INVALIDARG);

        for deinterleaved in [false, true] {
            let options = if deinterleaved { DEINTERLEAVED_OUTPUT } else { 0 };
            let (handle, base) = connect(CONVERT_PCM, 256, options);
            let start = activate(0, 2, 1.0);
            let error = run(handle, (&raw const start).cast()).error;
            assert_eq!(error, S_OK);
            // 200 stereo frames: left counts up, right down.
            let frames = 200usize;
            let samples: Vec<f32> = (0..frames).flat_map(|i| [i as f32, -(i as f32)]).collect();
            // SAFETY: inside the connection memory.
            unsafe { std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), base, samples.len() * 4) };
            let mut command = Process {
                id: id(PROCESS, 0),
                pitch_ramp: 0.0,
                target_pitch: 1.0,
                first_frame: 0,
                frame_count: frames as u32,
                input_length: (samples.len() * 4) as u32,
                input: base,
                output_length: 256 * 2 * 4,
                output: base.wrapping_add(0x1_0000),
            };
            // 199 converted: less than an output, kept.
            let first = run(handle, (&raw const command).cast());
            let (error, given, state, data) = (first.error, first.frames, first.state, first.state_data);
            assert_eq!((error, given, state & NEED_MORE_INPUT), (S_OK, 0, NEED_MORE_INPUT));
            assert_eq!(data & 0xffff, 199, "converted and kept");
            // 399 converted: one output of 256 frames, 143 kept.
            let second = run(handle, (&raw const command).cast());
            let (given, state, data) = (second.frames, second.state, second.state_data);
            assert_eq!((given, state & OUTPUT_READY), (256, OUTPUT_READY));
            assert_eq!(data & 0xffff, 143);
            // SAFETY: the output just written.
            let pcm = unsafe { std::slice::from_raw_parts(base.wrapping_add(0x1_0000).cast::<f32>(), 512) };
            let frame = |i: usize| if deinterleaved { (pcm[i], pcm[256 + i]) } else { (pcm[2 * i], pcm[2 * i + 1]) };
            for i in [0, 1, 199, 200, 255] {
                assert_eq!(frame(i), ((i % 200) as f32, -((i % 200) as f32)), "frame {i}");
            }
            // Flush: the 143 kept (and what this command adds) at once.
            command.id.options = FLUSH;
            command.input_length = 0;
            let flushed = run(handle, (&raw const command).cast());
            let given = flushed.frames;
            assert_eq!(given, 143);
            assert_eq!(XApuDisconnect(handle), S_OK);
        }
    }

    /// Opus decoded and converted at pitch 2: half the frames, in outputs.
    #[test]
    fn decoded_opus_converts_at_its_pitch() {
        let tone: Vec<f32> = (0..960).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5).collect();
        let mut encoder = OpusEncoder::new(48_000, 1, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();
        let (handle, base) = connect(DECODE_CONVERT_OPUS, 480, 0);
        let start = activate(1, 1, 2.0);
        let error = run(handle, (&raw const start).cast()).error;
        assert_eq!(error, S_OK);
        // SAFETY: inside the connection memory.
        unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
        let command = Process {
            id: id(PROCESS, 1),
            pitch_ramp: 0.0,
            target_pitch: 2.0,
            first_frame: 0,
            frame_count: u32::MAX,
            input_length: n as u32,
            input: base,
            output_length: 480 * 4,
            output: base.wrapping_add(0x1_0000),
        };
        // 960 frames at pitch 2: 480 out, one whole output.
        let result = run(handle, (&raw const command).cast());
        let (error, frames, pitch) = (result.error, result.frames, result.pitch);
        assert_eq!((error, frames, pitch), (S_OK, 480, 2.0));
        assert_eq!(XApuDisconnect(handle), S_OK);
    }

    #[test]
    fn decodes_opus_as_the_title_drives_it() {
        assert_eq!(size_of::<ApuResult>(), 0x50);
        // 256 mono/stereo streams, two commands each, as the title connects.
        let input = ConnectInput {
            process: DECODE_OPUS,
            streams: 256,
            commands_per_stream: 2,
            memory: 0x10_4000,
            frames_per_output: 0,
            options: 1,
        };
        let mut output = ConnectOutput {
            memory: std::ptr::null_mut(),
            result_event: std::ptr::null_mut(),
        };
        let mut handle = std::ptr::null_mut();
        assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
        let base = output.memory.cast::<u8>();

        let activate = Activate {
            id: id(ACTIVATE, 3),
            channels: 2,
            init_length: 0,
            init: std::ptr::null(),
            start_pitch: 1.0,
            processing_length: 0,
            processing: std::ptr::null_mut(),
        };
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const activate).cast(), std::ptr::null_mut()),
            S_OK
        );

        // A 20 ms stereo packet of a 440 Hz tone.
        let tone: Vec<f32> = (0..960 * 2)
            .map(|i| ((i / 2) as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
            .collect();
        let mut encoder = OpusEncoder::new(48_000, 2, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();
        // SAFETY: inside the connection memory.
        unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
        let process = Process {
            id: id(PROCESS, 3),
            pitch_ramp: 0.0,
            target_pitch: 1.0,
            first_frame: 0,
            frame_count: 960,
            input_length: n as u32,
            input: base,
            output_length: 0xf00 * 2,
            output: base.wrapping_add(0x14000),
        };
        let mut total = 0;
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const process).cast(), &mut total),
            S_OK
        );
        assert_eq!(total, 2);
        // Two results queued for stream 3: its queue is full.
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const process).cast(), &mut total),
            QUEUE_FULL
        );
        assert_eq!(XApuGetResultCount(handle, std::ptr::null_mut()), 2);

        let mut result = std::mem::MaybeUninit::<ApuResult>::zeroed();
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let first = unsafe { result.assume_init() };
        let (kind, error, context) = (first.id.kind, first.error, first.id.context);
        assert_eq!((kind, error, context), (ACTIVATE, S_OK, 0x1234));
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let decoded = unsafe { result.assume_init() };
        let (kind, error, frames, length) = (
            decoded.id.kind,
            decoded.error,
            decoded.frames,
            decoded.output_length,
        );
        assert_eq!((kind, error, frames, length), (PROCESS, S_OK, 960, 960 * 8));
        // SAFETY: the decoder wrote 960 stereo frames there.
        let pcm =
            unsafe { std::slice::from_raw_parts(base.wrapping_add(0x14000).cast::<f32>(), 1920) };
        let energy: f32 = pcm.iter().map(|s| s * s).sum::<f32>() / 1920.0;
        assert!(energy > 0.01, "decoded a tone, energy {energy}");
        assert_eq!(
            XApuDequeueResult(handle, result.as_mut_ptr()),
            PENDING_RESULTS
        );
        let mut dequeued = 0;
        assert_eq!(XApuGetResultCount(handle, &mut dequeued), 0);
        assert_eq!(dequeued, 2);

        // A process on a stream that was never activated fails in its result.
        let mut stray = process;
        stray.id.stream = 4;
        assert_eq!(
            XApuEnqueueCommand(handle, (&raw const stray).cast(), &mut total),
            S_OK
        );
        assert_eq!(XApuDequeueResult(handle, result.as_mut_ptr()), S_OK);
        // SAFETY: written above.
        let error = unsafe { result.assume_init() }.error;
        assert_eq!(error, INVALID_STREAM);
        assert_eq!(XApuDisconnect(handle), S_OK);
    }

    #[test]
    fn decodes_into_unaligned_output_interleaved_and_deinterleaved() {
        let tone: Vec<f32> = (0..960 * 2)
            .map(|i| {
                let phase = (i / 2) as f32 * std::f32::consts::TAU / 48_000.0;
                if i % 2 == 0 {
                    (phase * 440.0).sin() * 0.5
                } else {
                    (phase * 880.0).sin() * 0.25
                }
            })
            .collect();
        let mut encoder = OpusEncoder::new(48_000, 2, Application::Audio).unwrap();
        let mut packet = [0u8; 1500];
        let n = encoder.encode(&tone, 960, &mut packet).unwrap();

        for (options, deinterleaved) in [(0u32, false), (DEINTERLEAVED_OUTPUT, true)] {
            let input = ConnectInput {
                process: DECODE_OPUS,
                streams: 4,
                commands_per_stream: 4,
                memory: 0x4_0000,
                frames_per_output: 0,
                options,
            };
            let mut output = ConnectOutput {
                memory: std::ptr::null_mut(),
                result_event: std::ptr::null_mut(),
            };
            let mut handle = std::ptr::null_mut();
            assert_eq!(XApuConnect(&input, &mut output, &mut handle), S_OK);
            let base = output.memory.cast::<u8>();

            // Invalid channel counts fail cleanly without activating the stream.
            for bad_channels in [0u32, 3, u32::MAX] {
                let bad = Activate {
                    id: id(ACTIVATE, 0),
                    channels: bad_channels,
                    init_length: 0,
                    init: std::ptr::null(),
                    start_pitch: 1.0,
                    processing_length: 0,
                    processing: std::ptr::null_mut(),
                };
                assert_eq!(
                    XApuEnqueueCommand(handle, (&raw const bad).cast(), std::ptr::null_mut()),
                    S_OK
                );
                let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
                assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
                // SAFETY: written by `XApuDequeueResult`.
                let err = unsafe { res.assume_init() }.error;
                assert_eq!(err, E_INVALIDARG, "channels={bad_channels}");
            }

            // Activate two identical stereo decoders so aligned and unaligned outputs match bit-for-bit.
            for stream in [0u32, 1] {
                let activate = Activate {
                    id: id(ACTIVATE, stream),
                    channels: 2,
                    init_length: 0,
                    init: std::ptr::null(),
                    start_pitch: 1.0,
                    processing_length: 0,
                    processing: std::ptr::null_mut(),
                };
                assert_eq!(
                    XApuEnqueueCommand(handle, (&raw const activate).cast(), std::ptr::null_mut()),
                    S_OK
                );
                let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
                assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
                // SAFETY: written by `XApuDequeueResult`.
                let err = unsafe { res.assume_init() }.error;
                assert_eq!(err, S_OK);
            }

            // SAFETY: inside the connection memory.
            unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base, n) };
            let aligned_out = base.wrapping_add(0x10000);
            let unaligned_out = base.wrapping_add(0x20001); // 1 mod 4: misaligned for f32

            for (stream, out_ptr, frame_count) in [
                (0u32, aligned_out, 960u32),
                (1u32, unaligned_out, 960u32),
                (1u32, base.wrapping_add(0x30003), 0u32), // zero frames at misaligned ptr
            ] {
                let proc_cmd = Process {
                    id: id(PROCESS, stream),
                    pitch_ramp: 0.0,
                    target_pitch: 1.0,
                    first_frame: 0,
                    frame_count,
                    input_length: n as u32,
                    input: base,
                    output_length: 960 * 8,
                    output: out_ptr,
                };
                assert_eq!(
                    XApuEnqueueCommand(handle, (&raw const proc_cmd).cast(), std::ptr::null_mut()),
                    S_OK
                );
                let mut res = std::mem::MaybeUninit::<ApuResult>::zeroed();
                assert_eq!(XApuDequeueResult(handle, res.as_mut_ptr()), S_OK);
                // SAFETY: written by `XApuDequeueResult`.
                let decoded = unsafe { res.assume_init() };
                let (err, frames, len) = (decoded.error, decoded.frames, decoded.output_length);
                assert_eq!((err, frames, len), (S_OK, frame_count, frame_count * 8));
            }

            // SAFETY: both output regions are inside connection memory and hold 960 * 8 bytes.
            let (aligned_bytes, unaligned_bytes) = unsafe {
                (
                    std::slice::from_raw_parts(aligned_out, 960 * 8),
                    std::slice::from_raw_parts(unaligned_out, 960 * 8),
                )
            };
            assert_eq!(
                unaligned_bytes, aligned_bytes,
                "unaligned output must match aligned output (deinterleaved={deinterleaved})"
            );
            let samples: Vec<f32> = unaligned_bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect();
            let energy: f32 = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
            assert!(
                energy > 0.01,
                "expected decoded tone (deinterleaved={deinterleaved}), energy={energy}"
            );
            assert_eq!(XApuDisconnect(handle), S_OK);
        }
    }

    /// Test-only pauses and counts of a connection's decoding threads.
    #[derive(Default)]
    pub(super) struct Hooks {
        /// Up to this many microseconds, varied per command, a decoding
        /// thread waits before taking a command, and once it has taken it.
        before: AtomicU64,
        during: AtomicU64,
        turn: AtomicU64,
        /// Commands the decoding threads took, and the threads that ended.
        ran: AtomicUsize,
        ended: AtomicUsize,
        /// The floating-point mode the last command taken ran in.
        mode: AtomicU32,
    }

    impl Hooks {
        fn pause(&self, most: &AtomicU64) {
            let most = most.load(Ordering::Relaxed);
            if most > 0 {
                let turn = self.turn.fetch_add(1, Ordering::Relaxed);
                let us = (turn.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) % (most + 1);
                std::thread::sleep(std::time::Duration::from_micros(us));
            }
        }

        pub(super) fn before_taking(&self) {
            self.pause(&self.before);
        }

        pub(super) fn while_running(&self) {
            self.ran.fetch_add(1, Ordering::Relaxed);
            self.mode.store(mxcsr(), Ordering::Relaxed);
            self.pause(&self.during);
        }

        pub(super) fn ended(&self) {
            self.ended.fetch_add(1, Ordering::Relaxed);
        }
    }

    const ROUNDS: usize = 12;
    /// The stream voice 1 moves to: on another decoding thread than 1's with
    /// 2, 3 or 4 of them.
    const MOVED: u32 = 6;

    /// The voice a stream plays.
    fn voice_of(stream: u32) -> usize {
        if stream == MOVED { 1 } else { stream as usize }
    }
    const MEMORY: u32 = 0x40_0000;
    /// Where packets go (a slot each) and outputs (one per command).
    const INPUTS: usize = 0x800;
    const OUTPUTS: usize = 0x10_0000;
    const OUTPUT: usize = 0x4000;

    /// A voice's packets: a tone of its own, encoded in sequence, so each
    /// packet decodes to what it does only after the ones before it.
    struct Voice {
        channels: u32,
        packets: Vec<Vec<u8>>,
    }

    fn voices() -> Vec<Voice> {
        let shapes = [(2, 960, 440.0), (1, 480, 660.0), (2, 1920, 220.0), (1, 960, 1000.0), (2, 480, 330.0)];
        shapes
            .iter()
            .map(|&(channels, frames, hz): &(u32, usize, f32)| {
                let mut encoder = OpusEncoder::new(48_000, channels as usize, Application::Audio).unwrap();
                let packets = (0..ROUNDS)
                    .map(|round| {
                        let tone: Vec<f32> = (0..frames * channels as usize)
                            .map(|i| {
                                let t = (round * frames + i / channels as usize) as f32 / 48_000.0;
                                let hz = if i % 2 == 1 { hz * 1.5 } else { hz };
                                (t * hz * std::f32::consts::TAU).sin() * 0.4
                            })
                            .collect();
                        let mut packet = [0u8; 1500];
                        let n = encoder.encode(&tone, frames, &mut packet).unwrap();
                        packet[..n].to_vec()
                    })
                    .collect();
                Voice { channels, packets }
            })
            .collect()
    }

    /// What a title does on a connection: commands queued, results dequeued.
    #[derive(Clone, Copy)]
    enum Step {
        Activate(u32),
        Deactivate(u32),
        Reset(u32, u32),
        Notify(u32),
        /// A stream's packet (`None`: one that is not Opus), its frames from
        /// `first` on, at most `count`; the pitch and ramp; options.
        Process { stream: u32, packet: Option<usize>, first: u32, count: u32, pitch: f32, ramp: f32, options: u32 },
        Dequeue(usize),
        DequeueAll,
    }

    /// Every voice plays its packets in rounds, results dequeued every other
    /// round (one at a time at some); voice 2 stops in the middle with a
    /// packet still queued, gets one while stopped and starts again (on the
    /// decoder it gave up); voice 0 seeks back (its decoder reset) and voice
    /// 1 is reset whole, then moves to another stream (its decoder given up
    /// as the other's is made, on two threads); voice 3 gets a packet that is
    /// not Opus.
    fn script(voices: &[Voice]) -> Vec<Step> {
        let whole = |stream, packet| Step::Process { stream, packet, first: 0, count: u32::MAX, pitch: 1.0, ramp: 0.0, options: 0 };
        let mut steps: Vec<Step> = (0..voices.len() as u32).map(Step::Activate).collect();
        steps.push(Step::Dequeue(2));
        let mut played = vec![0usize; voices.len()];
        for round in 0..ROUNDS {
            for (stream, voice) in voices.iter().enumerate() {
                let s = if stream == 1 && round >= 9 { MOVED } else { stream as u32 };
                match (round, stream) {
                    (5, 2) => {
                        steps.push(whole(s, Some(played[2])));
                        steps.push(Step::Deactivate(2));
                        continue;
                    }
                    (6 | 7, 2) => {
                        steps.push(whole(s, Some(0)));
                        continue;
                    }
                    (8, 2) => steps.push(Step::Activate(2)),
                    (6, 0) => {
                        steps.push(Step::Reset(0, RESET_DECODER));
                        played[0] = 2;
                    }
                    (7, 1) => steps.push(Step::Reset(1, 0)),
                    (9, 1) => {
                        steps.push(Step::Deactivate(1));
                        steps.push(Step::Activate(MOVED));
                    }
                    (4, 3) => {
                        steps.push(whole(s, None));
                        continue;
                    }
                    (3, 4) => steps.push(Step::Notify(4)),
                    _ => {}
                }
                let packet = played[stream] % voice.packets.len();
                played[stream] += 1;
                let (first, count) = if (round + stream) % 4 == 1 { (100, 300) } else { (0, u32::MAX) };
                let pitch = [1.0, 1.5, 0.75, 2.0][(round + stream) % 4];
                let options = if round % 5 == 4 { FLUSH } else { 0 };
                steps.push(Step::Process { stream: s, packet: Some(packet), first, count, pitch, ramp: 0.002, options });
            }
            if round % 2 == 1 {
                steps.push(if round == 5 { Step::Dequeue(3) } else { Step::DequeueAll });
            }
        }
        steps.push(Step::DequeueAll);
        steps
    }

    /// What the title saw: each call's outcome and each result (addresses as
    /// offsets in the connection memory).
    #[derive(Debug, PartialEq)]
    enum Seen {
        Queued(HRESULT, u32),
        Count(u32, u32),
        Result {
            id: (u32, u32, u32, u32, u64),
            state: (u32, u64, u64),
            error: HRESULT,
            frames: u32,
            output: (u32, isize),
            pitch: u32,
            input: (u32, isize),
        },
        Pending,
    }

    /// Plays `steps` on a new connection of `process` with `workers`
    /// decoding threads (0: run where queued), the threads made slow by up
    /// to `slow` microseconds before and after taking each command; what
    /// the title saw, and its memory at the end.
    fn play(
        process: u32,
        chunk: u32,
        workers: usize,
        slow: (u64, u64),
        voices: &[Voice],
        steps: &[Step],
    ) -> (Vec<Seen>, Vec<u8>) {
        assert!(voices.len() < MOVED as usize);
        let streams = MOVED + 1;
        let options = DEINTERLEAVED_OUTPUT;
        let input = ConnectInput { process, streams, commands_per_stream: 8, memory: MEMORY, frames_per_output: chunk, options };
        let mut output = ConnectOutput { memory: std::ptr::null_mut(), result_event: std::ptr::null_mut() };
        let mut handle = std::ptr::null_mut();
        assert_eq!(connect_with_workers(&input, &mut output, &mut handle, workers), S_OK);
        let base = output.memory.cast::<u8>();
        // SAFETY: a connection made above.
        let connection = unsafe { &*handle };
        assert_eq!(connection.workers.len(), workers);
        connection.shared.test.before.store(slow.0, Ordering::Relaxed);
        connection.shared.test.during.store(slow.1, Ordering::Relaxed);
        let slot = |stream: usize, packet: usize| (stream * ROUNDS + packet) * INPUTS;
        let not_opus = slot(voices.len(), 0);
        for (stream, voice) in voices.iter().enumerate() {
            for (i, packet) in voice.packets.iter().enumerate() {
                // SAFETY: inside the connection memory.
                unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base.add(slot(stream, i)), packet.len()) };
            }
        }
        // SAFETY: inside the connection memory.
        unsafe { std::ptr::write_bytes(base.add(not_opus), 0xff, 64) };

        let offset = |p: *const u8| if p.is_null() { -1 } else { p as isize - base as isize };
        let mut seen = Vec::new();
        let mut outputs = 0;
        let dequeue = |seen: &mut Vec<Seen>| {
            let mut result = std::mem::MaybeUninit::<ApuResult>::zeroed();
            if XApuDequeueResult(handle, result.as_mut_ptr()) != S_OK {
                seen.push(Seen::Pending);
                return false;
            }
            // SAFETY: written above.
            let r = unsafe { result.assume_init() };
            seen.push(Seen::Result {
                id: (r.id.kind, r.id.stream, r.id.sequence, r.id.options, r.id.context),
                state: (r.state, r.state_data, r.usec),
                error: r.error,
                frames: r.frames,
                output: (r.output_length, offset(r.output)),
                pitch: r.pitch.to_bits(),
                input: (r.input_length, offset(r.input)),
            });
            true
        };
        for (n, &step) in steps.iter().enumerate() {
            let (sequence, context) = (n as u32, n as u64 * 3);
            let id = |kind: u32, stream: u32, options: u32| CommandId { kind, stream, sequence, options, context };
            let mut queue = |command: *const CommandId| {
                let mut total = 0;
                let hr = XApuEnqueueCommand(handle, command, &mut total);
                seen.push(Seen::Queued(hr, total));
            };
            match step {
                Step::Activate(stream) => {
                    let mut a = activate(stream, voices[voice_of(stream)].channels, 1.0);
                    a.id = id(ACTIVATE, stream, 0);
                    queue((&raw const a).cast());
                }
                Step::Deactivate(stream) => queue(&id(DEACTIVATE, stream, 0)),
                Step::Reset(stream, options) => queue(&id(RESET, stream, options)),
                Step::Notify(stream) => queue(&id(NOTIFY, stream, SIGNAL)),
                Step::Process { stream, packet, first, count, pitch, ramp, options } => {
                    let (at, length) = match packet {
                        Some(p) => (slot(voice_of(stream), p), voices[voice_of(stream)].packets[p].len()),
                        None => (not_opus, 64),
                    };
                    let command = Process {
                        id: id(PROCESS, stream, options),
                        pitch_ramp: ramp,
                        target_pitch: pitch,
                        first_frame: first,
                        frame_count: count,
                        input_length: length as u32,
                        input: base.wrapping_add(at),
                        output_length: OUTPUT as u32,
                        output: base.wrapping_add(OUTPUTS + outputs * OUTPUT),
                    };
                    outputs += 1;
                    queue((&raw const command).cast());
                }
                Step::Dequeue(count) => {
                    for _ in 0..count {
                        dequeue(&mut seen);
                    }
                }
                Step::DequeueAll => {
                    let mut done = 0;
                    let count = XApuGetResultCount(handle, &mut done);
                    seen.push(Seen::Count(count, done));
                    while dequeue(&mut seen) {}
                }
            }
        }
        assert!(OUTPUTS + outputs * OUTPUT <= MEMORY as usize);
        // SAFETY: the connection memory, every command dequeued.
        let memory = unsafe { std::slice::from_raw_parts(base, MEMORY as usize) }.to_vec();
        assert_eq!(XApuDisconnect(handle), S_OK);
        (seen, memory)
    }

    /// Decoding on 1 to 4 threads, fast or made late (a thread that has not
    /// taken a command by its dequeue, or is running it then), gives the
    /// title the same results in the same order and the same samples as
    /// decoding where each command is queued; nothing is ever pending.
    #[test]
    fn decoding_threads_give_what_decoding_where_queued_gives() {
        let voices = voices();
        let steps = script(&voices);
        for (process, chunk) in [(DECODE_OPUS, 0), (DECODE_CONVERT_OPUS, 480)] {
            let (seen, memory) = play(process, chunk, 0, (0, 0), &voices, &steps);
            let results = seen.iter().filter(|s| matches!(s, Seen::Result { .. })).count();
            assert!(results > 60, "{results} results");
            assert!(seen.iter().all(|s| !matches!(s, Seen::Queued(hr, _) if *hr != S_OK)), "{seen:?}");
            // Pending only once the queue is empty, past each "dequeue all".
            let all = steps.iter().filter(|s| matches!(s, Step::DequeueAll)).count();
            assert_eq!(seen.iter().filter(|s| matches!(s, Seen::Pending)).count(), all);
            // The script reaches what it is for: a refused packet, one on a stopped stream, outputs.
            let error = |e: HRESULT| seen.iter().any(|s| matches!(s, Seen::Result { error, .. } if *error == e));
            assert!(error(BAD_PACKET) && error(INVALID_STREAM), "{seen:?}");
            assert!(memory[OUTPUTS..].iter().any(|&b| b != 0));
            for workers in 1..=4 {
                for slow in [(0, 0), (3000, 0), (0, 3000), (1500, 1500)] {
                    let (seen_here, memory_here) = play(process, chunk, workers, slow, &voices, &steps);
                    assert_eq!(seen_here, seen, "process {process}, {workers} threads, slow {slow:?}");
                    assert!(memory_here == memory, "samples differ: process {process}, {workers} threads, slow {slow:?}");
                }
            }
        }
    }

    /// A command runs in the floating-point mode of the thread that queued it
    /// (a title's audio thread may flush denormals to zero or round
    /// otherwise), on whichever thread runs it: decoded so, the samples are
    /// those decoding where queued gives in that mode.
    #[test]
    fn commands_run_in_the_floating_point_mode_they_were_queued_in() {
        let voices = voices();
        let steps = script(&voices);
        let default = mxcsr();
        // Flush to zero, denormals as zero, rounding toward zero.
        let mode = default | 0x8000 | 0x0040 | 0x6000;
        let (_, plain) = play(DECODE_OPUS, 0, 0, (0, 0), &voices, &steps);
        set_mxcsr(mode);
        let (seen, memory) = play(DECODE_OPUS, 0, 0, (0, 0), &voices, &steps);
        let threads = [(1, (0, 0)), (2, (2000, 0)), (3, (0, 2000))].map(|(workers, slow)| play(DECODE_OPUS, 0, workers, slow, &voices, &steps));
        set_mxcsr(default);
        assert!(memory != plain, "the mode changes the samples");
        for (seen_here, memory_here) in threads {
            assert_eq!(seen_here, seen);
            assert!(memory_here == memory, "samples differ");
        }
        // A command its thread runs (none dequeued before the disconnect).
        let input =
            ConnectInput { process: DECODE_OPUS, streams: 1, commands_per_stream: 1, memory: 0x1000, frames_per_output: 0, options: 0 };
        let mut output = ConnectOutput { memory: std::ptr::null_mut(), result_event: std::ptr::null_mut() };
        let mut handle = std::ptr::null_mut();
        assert_eq!(connect_with_workers(&input, &mut output, &mut handle, 1), S_OK);
        // SAFETY: a connection made above.
        let shared = Arc::clone(&unsafe { &*handle }.shared);
        let start = activate(0, 2, 1.0);
        set_mxcsr(mode);
        assert_eq!(XApuEnqueueCommand(handle, (&raw const start).cast(), std::ptr::null_mut()), S_OK);
        set_mxcsr(default);
        assert_eq!(XApuDisconnect(handle), S_OK);
        assert_eq!(shared.test.ran.load(Ordering::Relaxed), 1);
        assert_eq!(shared.test.mode.load(Ordering::Relaxed), mode, "run in the queueing thread's mode");
    }

    /// A stream activated after another was deactivated takes its decoder,
    /// reset: the same packets decode to the same samples as on a new one.
    #[test]
    fn a_reused_decoder_starts_as_a_new_one() {
        let voices = voices();
        let voice = &voices[0];
        let (handle, base) = connect(DECODE_OPUS, 0, DEINTERLEAVED_OUTPUT);
        let mut at = 0;
        let mut decode = |stream: u32| -> Vec<u8> {
            let mut pcm = Vec::new();
            for packet in &voice.packets[..4] {
                // SAFETY: inside the connection memory.
                unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base.add(at), packet.len()) };
                let command = Process {
                    id: id(PROCESS, stream),
                    pitch_ramp: 0.0,
                    target_pitch: 1.0,
                    first_frame: 0,
                    frame_count: u32::MAX,
                    input_length: packet.len() as u32,
                    input: base.wrapping_add(at),
                    output_length: OUTPUT as u32,
                    output: base.wrapping_add(at + 0x800),
                };
                let result = run(handle, (&raw const command).cast());
                let (error, length) = (result.error, result.output_length);
                assert_eq!(error, S_OK);
                // SAFETY: the output just written.
                pcm.extend_from_slice(unsafe { std::slice::from_raw_parts(base.add(at + 0x800), length as usize) });
                at += 0x800 + OUTPUT;
            }
            pcm
        };
        let start = activate(0, voice.channels, 1.0);
        assert_eq!({ run(handle, (&raw const start).cast()).error }, S_OK);
        let fresh = decode(0);
        assert_eq!({ run(handle, &id(DEACTIVATE, 0)).error }, S_OK);
        // SAFETY: a connection from `connect` above.
        assert_eq!(locked(&unsafe { &*handle }.shared.spare).len(), 1, "kept");
        let again = activate(1, voice.channels, 1.0);
        assert_eq!({ run(handle, (&raw const again).cast()).error }, S_OK);
        // SAFETY: as above.
        assert!(locked(&unsafe { &*handle }.shared.spare).is_empty(), "taken");
        assert!(decode(1) == fresh, "a reused decoder decodes as a new one");
        assert_eq!(XApuDisconnect(handle), S_OK);
    }

    /// Disconnecting runs what the decoding threads were given, made slow,
    /// and joins them before the memory goes.
    #[test]
    fn disconnecting_joins_the_decoding_threads() {
        let voices = voices();
        let input =
            ConnectInput { process: DECODE_OPUS, streams: 4, commands_per_stream: 4, memory: MEMORY, frames_per_output: 0, options: 0 };
        let mut output = ConnectOutput { memory: std::ptr::null_mut(), result_event: std::ptr::null_mut() };
        let mut handle = std::ptr::null_mut();
        assert_eq!(connect_with_workers(&input, &mut output, &mut handle, 4), S_OK);
        let base = output.memory.cast::<u8>();
        // SAFETY: a connection made above.
        let shared = Arc::clone(&unsafe { &*handle }.shared);
        shared.test.during.store(4000, Ordering::Relaxed);
        let mut queued = 0;
        for stream in 0..4u32 {
            let voice = &voices[stream as usize];
            let start = activate(stream, voice.channels, 1.0);
            assert_eq!(XApuEnqueueCommand(handle, (&raw const start).cast(), std::ptr::null_mut()), S_OK);
            for (i, packet) in voice.packets[..3].iter().enumerate() {
                let at = (stream as usize * 4 + i) * INPUTS;
                // SAFETY: inside the connection memory.
                unsafe { std::ptr::copy_nonoverlapping(packet.as_ptr(), base.add(at), packet.len()) };
                let command = Process {
                    id: id(PROCESS, stream),
                    pitch_ramp: 0.0,
                    target_pitch: 1.0,
                    first_frame: 0,
                    frame_count: u32::MAX,
                    input_length: packet.len() as u32,
                    input: base.wrapping_add(at),
                    output_length: OUTPUT as u32,
                    output: base.wrapping_add(OUTPUTS + (stream as usize * 4 + i) * OUTPUT),
                };
                assert_eq!(XApuEnqueueCommand(handle, (&raw const command).cast(), std::ptr::null_mut()), S_OK);
            }
            queued += 4;
        }
        assert_eq!(XApuDisconnect(handle), S_OK);
        assert_eq!(shared.test.ended.load(Ordering::Relaxed), 4, "every thread ended");
        assert_eq!(shared.test.ran.load(Ordering::Relaxed), queued, "every command run first");
        assert_eq!(Arc::strong_count(&shared), 1, "no thread holds the connection");
    }
}

/// Sizes and offsets as the console lays them out.
#[cfg(test)]
mod abi {
    use super::*;

    #[test]
    fn layouts_match_the_console() {
        assert_layout!(ConnectInput, 24, {
            process: 0, streams: 4, commands_per_stream: 8, memory: 12, frames_per_output: 16, options: 20,
        });
        assert_layout!(ConnectOutput, 16, { memory: 0, result_event: 8 });
        assert_layout!(CommandId, 24, { kind: 0, stream: 4, sequence: 8, options: 12, context: 16 });
        assert_layout!(Activate, 56, {
            id: 0, channels: 24, init_length: 28, init: 32, start_pitch: 40, processing_length: 44,
            processing: 48,
        });
        assert_layout!(Process, 64, {
            id: 0, pitch_ramp: 24, target_pitch: 28, first_frame: 32, frame_count: 36,
            input_length: 40, input: 44, output_length: 52, output: 56,
        });
        assert_layout!(ApuResult, 80, {
            id: 0, state: 24, state_data: 28, usec: 36, error: 44, frames: 48, output_length: 52,
            output: 56, pitch: 64, input_length: 68, input: 72,
        });
    }
}
