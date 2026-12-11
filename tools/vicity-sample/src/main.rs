//! A user-mode sampling profiler for the running engine (no admin, no ETW).
//!
//! Every tick it reads each thread's cycle count. A thread whose count
//! moved since the last tick is suspended, its registers and the top of its
//! stack are copied, it is resumed, and the stack is walked from the copy
//! (DbgHelp, with the engine's PDB found beside the exe). A sample whose
//! instruction pointer is not in a wait stub (`Nt*Wait*`, `NtDelayExecution`,
//! `NtUserGetMessage`, ...) counts as one on-CPU sample; the shares in the
//! report are shares of those samples. Each thread's CPU time comes from its
//! cycles. A thread that did not run is counted as waiting, at the place it
//! waits (sampled every `--wait-every` ticks).
//!
//! Frames deeper than the copied 16 KB are read from the live stack after
//! the thread was resumed, so very deep stacks can end in wrong frames.
//!
//! Besides the report it writes `<out>.folded.tsv` (thread id, thread name,
//! count, stack root first) and `<out>.threads.tsv` (thread id, name, cycles
//! as percent of a core, ticks seen running, ticks).
//!
//! ```text
//! vicity-sample --name vicity-engine.exe --seconds 40 --hz 200 --out prof.txt
//!     [--gate-out <dir> --label <label>]   wait for that gate run's segment to start
//!     [--delay <s>]                         then wait this long more (plus 2 s)
//! ```

use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
use windows_sys::Win32::System::Diagnostics::Debug::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Memory::{MEM_IMAGE, MEMORY_BASIC_INFORMATION, VirtualQueryEx};
use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

const STACK_COPY: usize = 16 * 1024;

struct Args {
    name: String,
    seconds: f64,
    hz: f64,
    out: String,
    delay: f64,
    gate_out: Option<String>,
    label: Option<String>,
    depth: usize,
    wait_every: u32,
}

fn args() -> Args {
    let mut a = Args {
        name: "vicity-engine.exe".into(),
        seconds: 30.0,
        hz: 200.0,
        out: "vicity-sample.txt".into(),
        delay: 0.0,
        gate_out: None,
        label: None,
        depth: 48,
        wait_every: 10,
    };
    let v: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < v.len() {
        let next = v.get(i + 1).cloned().unwrap_or_default();
        match v[i].as_str() {
            "--name" => a.name = next,
            "--seconds" => a.seconds = next.parse().unwrap(),
            "--hz" => a.hz = next.parse().unwrap(),
            "--out" => a.out = next,
            "--delay" => a.delay = next.parse().unwrap(),
            "--gate-out" => a.gate_out = Some(next),
            "--label" => a.label = Some(next),
            "--depth" => a.depth = next.parse().unwrap(),
            "--wait-every" => a.wait_every = next.parse().unwrap(),
            other => panic!("unknown argument {other}"),
        }
        i += 2;
    }
    assert!(a.hz > 0.0 && a.hz.is_finite(), "--hz must be above 0");
    assert!(a.wait_every > 0, "--wait-every must be 1 or more");
    a
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    // SAFETY: a nul-terminated string from the system.
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

fn find_process(name: &str) -> Option<u32> {
    // SAFETY: plain snapshot walk.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let n = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]);
            if n.eq_ignore_ascii_case(name) {
                found = Some(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
        found
    }
}

fn thread_ids(pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    // SAFETY: plain snapshot walk.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: THREADENTRY32 = std::mem::zeroed();
        e.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut ok = Thread32First(snap, &mut e);
        while ok != 0 {
            if e.th32OwnerProcessID == pid {
                out.push(e.th32ThreadID);
            }
            ok = Thread32Next(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

struct Thread {
    handle: HANDLE,
    name: String,
    last: u64,
    cycles: u64,
    ran_ticks: u64,
    ticks: u64,
}

fn thread_name(h: HANDLE) -> String {
    let mut p: *mut u16 = std::ptr::null_mut();
    // SAFETY: the system allocates the string; freed below.
    unsafe {
        if GetThreadDescription(h, &mut p) >= 0 && !p.is_null() {
            let s = from_wide(p);
            LocalFree(p as *mut c_void);
            return s;
        }
    }
    String::new()
}

// The stack copy the walk reads from (one walking thread).
thread_local! {
    static SNAP: std::cell::RefCell<(u64, Vec<u8>, HANDLE)> = const { std::cell::RefCell::new((0, Vec::new(), std::ptr::null_mut())) };
}

unsafe extern "system" fn read_mem(
    process: HANDLE,
    addr: u64,
    buf: *mut c_void,
    size: u32,
    read: *mut u32,
) -> windows_sys::core::BOOL {
    let served = SNAP.with(|s| {
        let s = s.borrow();
        let (base, bytes) = (s.0, &s.1);
        let end = addr.checked_add(u64::from(size));
        if addr >= base && end.is_some_and(|end| end <= base + bytes.len() as u64) {
            let off = (addr - base) as usize;
            // SAFETY: the buffer is DbgHelp's of `size` bytes.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().add(off), buf as *mut u8, size as usize) };
            true
        } else {
            false
        }
    });
    if served {
        if !read.is_null() {
            // SAFETY: DbgHelp's out value.
            unsafe { *read = size };
        }
        return 1;
    }
    let mut got = 0usize;
    // SAFETY: a read of the target's memory.
    let ok = unsafe { windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory(process, addr as *const c_void, buf, size as usize, &mut got) };
    if !read.is_null() {
        // SAFETY: as above.
        unsafe { *read = got as u32 };
    }
    ok
}

#[repr(C, align(16))]
struct Ctx(CONTEXT);

/// Suspends, copies registers and stack top, resumes; then walks.
fn sample(process: HANDLE, t: HANDLE, depth: usize, want_wait: bool, waitc: &mut HashMap<u64, bool>) -> Option<(Vec<u64>, bool)> {
    let walk = true;
    // SAFETY: zeroed CONTEXT is valid; flags set below.
    let mut ctx: Box<Ctx> = Box::new(unsafe { std::mem::zeroed() });
    ctx.0.ContextFlags = CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64;
    let mut stack = vec![0u8; if walk { STACK_COPY } else { 0 }];
    // SAFETY: a thread of the target, suspended for the copy only.
    unsafe {
        if SuspendThread(t) == u32::MAX {
            return None;
        }
        let ok = GetThreadContext(t, &mut ctx.0) != 0;
        let mut got = 0usize;
        let rip = ctx.0.Rip;
        // Only an answer already cached here: a symbol lookup can load a
        // PDB, which must not happen while the thread is suspended.
        let waiting = ok && waitc.get(&rip).copied().unwrap_or(false);
        if ok && waiting && !want_wait {
            ResumeThread(t);
            return Some((vec![rip], false));
        }
        if ok && walk {
            ReadProcessMemory(process, ctx.0.Rsp as *const c_void, stack.as_mut_ptr() as *mut c_void, STACK_COPY, &mut got);
            if got == 0 {
                // The copy may cross the stack's end: try less.
                let left = 4096 - (ctx.0.Rsp as usize & 4095);
                ReadProcessMemory(process, ctx.0.Rsp as *const c_void, stack.as_mut_ptr() as *mut c_void, left, &mut got);
            }
        }
        ResumeThread(t);
        if !ok {
            return None;
        }
        stack.truncate(got);
    }
    let rip = ctx.0.Rip;
    let waiting = *waitc.entry(rip).or_insert_with(|| is_wait(process, rip));
    let mut frames = vec![ctx.0.Rip];
    SNAP.with(|s| *s.borrow_mut() = (ctx.0.Rsp, stack, process));
    // SAFETY: DbgHelp walk over the copy.
    unsafe {
        let mut f: STACKFRAME64 = std::mem::zeroed();
        f.AddrPC.Offset = ctx.0.Rip;
        f.AddrPC.Mode = AddrModeFlat;
        f.AddrStack.Offset = ctx.0.Rsp;
        f.AddrStack.Mode = AddrModeFlat;
        f.AddrFrame.Offset = ctx.0.Rbp;
        f.AddrFrame.Mode = AddrModeFlat;
        if SymGetModuleBase64(process, ctx.0.Rip) == 0 {
            return Some((frames, !waiting));
        }
        let mut first = true;
        while frames.len() < depth {
            let ok = StackWalk64(
                0x8664,
                process,
                t,
                &mut f,
                &mut ctx.0 as *mut CONTEXT as *mut c_void,
                Some(read_mem),
                Some(SymFunctionTableAccess64),
                Some(SymGetModuleBase64),
                None,
            );
            if ok == 0 || f.AddrPC.Offset == 0 {
                break;
            }
            if first {
                first = false;
                continue; // the first step gives the RIP again
            }
            frames.push(f.AddrPC.Offset);
            if SymGetModuleBase64(process, f.AddrPC.Offset) == 0 {
                break; // title code (no unwind data): stop here
            }
        }
    }
    Some((frames, !waiting))
}

/// Whether `rip` is where a thread blocked in the kernel resumes: a wait or sleep system call's stub.
fn is_wait(process: HANDLE, rip: u64) -> bool {
    let mut buf = vec![0u64; (size_of::<SYMBOL_INFOW>() + 512 * 2) / 8 + 1];
    let info = buf.as_mut_ptr() as *mut SYMBOL_INFOW;
    let mut disp = 0u64;
    // SAFETY: a sized buffer for DbgHelp.
    unsafe {
        (*info).SizeOfStruct = size_of::<SYMBOL_INFOW>() as u32;
        (*info).MaxNameLen = 500;
        if SymFromAddrW(process, rip, &mut disp, info) == 0 {
            return false;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts((*info).Name.as_ptr(), ((*info).NameLen.min((*info).MaxNameLen)) as usize));
        (name.starts_with("Nt") || name.starts_with("Zw"))
            && ["Wait", "DelayExecution", "RemoveIoCompletion", "ReplyWaitReceivePort", "GetMessage"].iter().any(|w| name.contains(w))
    }
}

fn symbolize(process: HANDLE, addr: u64, cache: &mut HashMap<u64, String>) -> String {
    if let Some(s) = cache.get(&addr) {
        return s.clone();
    }
    let s = (|| {
        let mut buf = vec![0u64; (size_of::<SYMBOL_INFOW>() + 2048 * 2) / 8 + 1];
        let info = buf.as_mut_ptr() as *mut SYMBOL_INFOW;
        let mut disp = 0u64;
        // SAFETY: a sized buffer for DbgHelp.
        unsafe {
            (*info).SizeOfStruct = size_of::<SYMBOL_INFOW>() as u32;
            (*info).MaxNameLen = 2000;
            let base = SymGetModuleBase64(process, addr);
            let module = if base != 0 {
                let mut name = [0u16; 512];
                let n = windows_sys::Win32::System::ProcessStatus::K32GetModuleBaseNameW(process, base as _, name.as_mut_ptr(), 512);
                String::from_utf16_lossy(&name[..n as usize])
            } else {
                String::new()
            };
            if SymFromAddrW(process, addr, &mut disp, info) != 0 {
                let name = String::from_utf16_lossy(std::slice::from_raw_parts((*info).Name.as_ptr(), ((*info).NameLen.min((*info).MaxNameLen)) as usize));
                return format!("{module}!{name}");
            }
            if base != 0 {
                return format!("{module}+0x{:x}", addr - base);
            }
            let mut mbi: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            if VirtualQueryEx(process, addr as *const c_void, &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>()) != 0 {
                let ab = mbi.AllocationBase as u64;
                if mbi.Type == MEM_IMAGE {
                    let mut name = [0u16; 512];
                    let n = K32GetMappedFileNameW(process, addr as *const c_void, name.as_mut_ptr(), 512);
                    let full = String::from_utf16_lossy(&name[..n as usize]);
                    let short = full.rsplit('\\').next().unwrap_or("").to_owned();
                    return format!("[image {short}]+0x{:x}", addr - ab);
                }
                return format!("[title code @0x{ab:x}]+0x{:x}", (addr - ab) & !0xff);
            }
            format!("0x{addr:x}")
        }
    })();
    cache.insert(addr, s.clone());
    s
}

/// The part of a symbol before its generic arguments, for grouping.
fn short(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn main() {
    let a = args();
    eprintln!("vicity-sample: waiting for {}", a.name);
    let pid = loop {
        if let Some(p) = find_process(&a.name) {
            break p;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    eprintln!("vicity-sample: pid {pid}");
    // SAFETY: plain open.
    let process = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid) };
    assert!(!process.is_null(), "OpenProcess failed");

    if let (Some(dir), Some(label)) = (&a.gate_out, &a.label) {
        // The run's folder: the newest `*-<label>`; then its segment's start.
        let started = std::time::SystemTime::now() - Duration::from_secs(600);
        let lines = loop {
            let found = std::fs::read_dir(dir).ok().and_then(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| e.file_name().to_string_lossy().ends_with(&format!("-{label}")))
                    .filter(|e| e.metadata().and_then(|m| m.created()).is_ok_and(|c| c > started))
                    .max_by_key(|e| e.metadata().and_then(|m| m.created()).ok())
                    .map(|e| e.path().join("gate-lines.txt"))
            });
            if let Some(p) = found {
                break p;
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        eprintln!("vicity-sample: watching {}", lines.display());
        loop {
            let text = std::fs::read_to_string(&lines).unwrap_or_default();
            if text.contains("segment ") && text.lines().any(|l| l.contains(" starts") && l.contains("segment ")) {
                break;
            }
            if find_process(&a.name).is_none() {
                eprintln!("vicity-sample: the process ended before a segment");
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    std::thread::sleep(Duration::from_secs_f64(a.delay + 2.0));

    // SAFETY: DbgHelp set-up for the target.
    unsafe {
        SymSetOptions(SYMOPT_UNDNAME | SYMOPT_FAIL_CRITICAL_ERRORS | SYMOPT_NO_PROMPTS | SYMOPT_IGNORE_NT_SYMPATH);
        let mut exe = [0u16; 1024];
        let n = windows_sys::Win32::System::ProcessStatus::K32GetModuleFileNameExW(process, std::ptr::null_mut(), exe.as_mut_ptr(), 1024);
        let exe = String::from_utf16_lossy(&exe[..n as usize]);
        let dir = exe.rsplit_once('\\').map(|(d, _)| d.to_owned()).unwrap_or_default();
        eprintln!("vicity-sample: symbols from {dir}");
        let path = wide(&format!("{dir};C:\\Windows\\System32"));
        // The engine's PDB is found by its own path (beside the exe or the build's).
        // Not deferred: every module's symbols load here, before any thread is
        // sampled, not while one is suspended.
        SymInitializeW(process, path.as_ptr(), 1);
        windows_sys::Win32::Media::timeBeginPeriod(1);
    }

    let mut threads: HashMap<u32, Thread> = HashMap::new();
    // (tid, stack) -> (samples, samples): on-CPU samples (the thread ran since the last tick, not in a wait stub)
    let mut stacks: HashMap<(u32, Vec<u64>), (u64, u64)> = HashMap::new();
    // waiting places: (tid, stack) -> ticks
    let mut waits: HashMap<(u32, Vec<u64>), u64> = HashMap::new();
    let period = Duration::from_secs_f64(1.0 / a.hz);
    let start = Instant::now();
    let tsc0 = unsafe { core::arch::x86_64::_rdtsc() };
    let mut tick: u64 = 0;
    let mut sampler_busy = Duration::ZERO;
    let mut next = Instant::now();
    let mut waitc: HashMap<u64, bool> = HashMap::new();
    let mut oncpu_total: u64 = 0;
    eprintln!("vicity-sample: sampling {} s at {} Hz", a.seconds, a.hz);
    while start.elapsed().as_secs_f64() < a.seconds {
        let t0 = Instant::now();
        if tick % 50 == 0 {
            for tid in thread_ids(pid) {
                threads.entry(tid).or_insert_with(|| {
                    // SAFETY: plain open.
                    let h = unsafe {
                        OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION | THREAD_QUERY_LIMITED_INFORMATION, 0, tid)
                    };
                    let mut c = 0;
                    if !h.is_null() {
                        unsafe { QueryThreadCycleTime(h, &mut c) };
                    }
                    Thread { handle: h, name: if h.is_null() { String::new() } else { thread_name(h) }, last: c, cycles: 0, ran_ticks: 0, ticks: 0 }
                });
            }
            if tick % 1000 == 0 {
                unsafe { SymRefreshModuleList(process) };
            }
            if find_process(&a.name) != Some(pid) {
                break;
            }
        }
        for (&tid, t) in threads.iter_mut() {
            if t.handle.is_null() {
                continue;
            }
            let mut c = 0;
            // SAFETY: plain query.
            if unsafe { QueryThreadCycleTime(t.handle, &mut c) } == 0 {
                continue;
            }
            let d = c.saturating_sub(t.last);
            t.last = c;
            t.cycles += d;
            t.ticks += 1;
            let want_wait = tick % u64::from(a.wait_every) == 0;
            if d == 0 && !want_wait {
                continue;
            }
            match sample(process, t.handle, a.depth, want_wait, &mut waitc) {
                Some((frames, true)) if d > 0 => {
                    t.ran_ticks += 1;
                    oncpu_total += 1;
                    let e = stacks.entry((tid, frames)).or_default();
                    e.0 += 1;
                    e.1 += 1;
                }
                Some((frames, _)) if want_wait && frames.len() > 1 => {
                    *waits.entry((tid, frames)).or_default() += 1;
                }
                _ => {}
            }
        }
        tick += 1;
        sampler_busy += t0.elapsed();
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let tsc1 = unsafe { core::arch::x86_64::_rdtsc() };
    let hz_tsc = (tsc1 - tsc0) as f64 / elapsed;
    for t in threads.values_mut() {
        if !t.handle.is_null() && t.name.is_empty() {
            t.name = thread_name(t.handle);
        }
    }
    eprintln!("vicity-sample: {tick} ticks in {elapsed:.1} s; sampler busy {:.1} s; symbolizing", sampler_busy.as_secs_f64());
    let _ = oncpu_total;

    let mut cache = HashMap::new();
    let total: u64 = stacks.values().map(|v| v.0).sum();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "vicity-sample: pid {pid}, {elapsed:.1} s, {tick} ticks ({:.0} Hz asked), TSC {:.3} GHz; sampler busy {:.1}% of a core\n\
         total CPU {:.2} cores on average (sum of every thread's cycles); on-CPU samples {} ({:.2} cores by the samples)\n",
        a.hz,
        hz_tsc / 1e9,
        100.0 * sampler_busy.as_secs_f64() / elapsed,
        threads.values().map(|t| t.cycles).sum::<u64>() as f64 / hz_tsc / elapsed,
        total,
        total as f64 / tick.max(1) as f64
    );
    let pct = |c: u64| 100.0 * c as f64 / total.max(1) as f64;
    let core = |c: u64| 100.0 * c as f64 / tick.max(1) as f64;
    let core_cycles = |c: u64| 100.0 * c as f64 / hz_tsc / elapsed;

    // Threads.
    let mut ts: Vec<(&u32, &Thread)> = threads.iter().filter(|(_, t)| t.cycles > 0).collect();
    ts.sort_by_key(|(_, t)| std::cmp::Reverse(t.cycles));
    let thread_samples: HashMap<u32, u64> = stacks.iter().fold(HashMap::new(), |mut m, ((tid, _), (c, _))| {
        *m.entry(*tid).or_default() += c;
        m
    });
    let _ = writeln!(out, "== threads by CPU (cycles, percent of one core; on-CPU = ran since the last tick, not in a wait stub)");
    for (tid, t) in ts.iter().take(40) {
        let _ = writeln!(out, "{:>7.1}%  on-CPU at {:>5.1}% of ticks  {:>6}  {}", core_cycles(t.cycles), 100.0 * t.ran_ticks as f64 / t.ticks.max(1) as f64, tid, t.name);
    }

    // Self time by symbol, all threads.
    let mut selfs: HashMap<String, u64> = HashMap::new();
    let mut incl: HashMap<String, u64> = HashMap::new();
    let mut per_thread: HashMap<u32, HashMap<String, u64>> = HashMap::new();
    let mut per_thread_incl: HashMap<u32, HashMap<String, u64>> = HashMap::new();
    let mut callers: HashMap<String, HashMap<String, u64>> = HashMap::new();
    let mut module_self: HashMap<String, u64> = HashMap::new();
    for ((tid, frames), (c, _)) in &stacks {
        let names: Vec<String> = frames.iter().map(|&f| short(&symbolize(process, f, &mut cache))).collect();
        let me = names[0].clone();
        *selfs.entry(me.clone()).or_default() += c;
        *per_thread.entry(*tid).or_default().entry(me.clone()).or_default() += c;
        let module = me.split(['!', '+']).next().unwrap_or("").to_owned();
        *module_self.entry(module).or_default() += c;
        let chain: Vec<&str> = names.iter().skip(1).take(4).map(|s| s.as_str()).collect();
        *callers.entry(me).or_default().entry(chain.join(" <- ")).or_default() += c;
        let mut seen = std::collections::HashSet::new();
        for n in &names {
            if seen.insert(n.clone()) {
                *incl.entry(n.clone()).or_default() += c;
                *per_thread_incl.entry(*tid).or_default().entry(n.clone()).or_default() += c;
            }
        }
    }
    let top = |m: &HashMap<String, u64>, n: usize| {
        let mut v: Vec<(&String, &u64)> = m.iter().collect();
        v.sort_by_key(|(_, c)| std::cmp::Reverse(**c));
        v.into_iter().take(n).map(|(s, c)| (s.clone(), *c)).collect::<Vec<_>>()
    };
    let _ = writeln!(out, "\n== CPU by module (self)");
    for (s, c) in top(&module_self, 25) {
        let _ = writeln!(out, "{:>6.2}%  {:>6.1}% core  {s}", pct(c), core(c));
    }
    let _ = writeln!(out, "\n== hottest symbols, self, all threads (percent of on-CPU samples; percent of one core)");
    for (s, c) in top(&selfs, 60) {
        let _ = writeln!(out, "{:>6.2}%  {:>6.1}% core  {s}", pct(c), core(c));
        let cs = top(&callers[&s], 3);
        for (ch, cc) in cs {
            let _ = writeln!(out, "            {:>5.1}% of it from: {}", 100.0 * cc as f64 / c as f64, ch);
        }
    }
    let _ = writeln!(out, "\n== inclusive (symbol anywhere on the stack), all threads");
    for (s, c) in top(&incl, 80) {
        let _ = writeln!(out, "{:>6.2}%  {:>6.1}% core  {s}", pct(c), core(c));
    }
    for (tid, t) in ts.iter().take(16) {
        let ts_n = thread_samples.get(tid).copied().unwrap_or(0);
        let _ = writeln!(out, "\n== thread {tid} {} ({:.1}% of a core by cycles, {ts_n} on-CPU samples): self", t.name, core_cycles(t.cycles));
        if let Some(m) = per_thread.get(tid) {
            for (s, c) in top(m, 15) {
                let _ = writeln!(out, "{:>6.1}% of thread  {s}", 100.0 * c as f64 / ts_n.max(1) as f64);
            }
        }
        let _ = writeln!(out, "  -- inclusive");
        if let Some(m) = per_thread_incl.get(tid) {
            for (s, c) in top(m, 25) {
                let _ = writeln!(out, "{:>6.1}% of thread  {s}", 100.0 * c as f64 / ts_n.max(1) as f64);
            }
        }
    }
    // Waits of the busiest threads.
    let _ = writeln!(out, "\n== where the busiest threads wait (ticks they did not run, sampled every {} ticks)", a.wait_every);
    for (tid, t) in ts.iter().take(16) {
        let mut w: HashMap<String, u64> = HashMap::new();
        let mut n = 0;
        for ((wt, frames), k) in &waits {
            if wt == *tid {
                let names: Vec<String> = frames.iter().take(6).map(|&f| short(&symbolize(process, f, &mut cache))).collect();
                *w.entry(names.join(" <- ")).or_default() += k;
                n += k;
            }
        }
        let _ = writeln!(out, "-- thread {tid} {}: {n} waiting samples", t.name);
        for (s, k) in top(&w, 4) {
            let _ = writeln!(out, "   {:>5.1}%  {s}", 100.0 * k as f64 / n.max(1) as f64);
        }
    }
    // Folded stacks (root first, `;` apart) with their counts, per thread: for flame graphs and own sums.
    let mut folded = String::new();
    for ((tid, frames), (c, _)) in &stacks {
        let name = threads.get(tid).map(|t| t.name.clone()).unwrap_or_default();
        let names: Vec<String> = frames.iter().rev().map(|&f| short(&symbolize(process, f, &mut cache)).replace(';', ",")).collect();
        let _ = writeln!(folded, "{tid}	{name}	{c}	{}", names.join(";"));
    }
    let mut cyc = String::new();
    for (tid, t) in &threads {
        let _ = writeln!(cyc, "{tid}	{}	{:.2}	{}	{}", t.name, core_cycles(t.cycles), t.ran_ticks, t.ticks);
    }
    let _ = std::fs::write(format!("{}.folded.tsv", a.out), folded);
    let _ = std::fs::write(format!("{}.threads.tsv", a.out), cyc);
    std::fs::write(&a.out, out).expect("write");
    eprintln!("vicity-sample: wrote {}", a.out);
}
