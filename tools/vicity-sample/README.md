# vicity-sample

A sampling profiler for a running `vicity-engine.exe` that needs no admin
rights and no ETW (WPR/xperf need both). It suspends each thread that ran
since the last tick for a moment (and every thread on each `--wait-every`
tick, default 10, to see where waiting threads wait), copies its registers
and the top 16 KB of its stack, resumes it, and walks the copy with DbgHelp
(frames deeper than the copy are read from the live stack). Engine symbols come from
`vicity_engine.pdb` next to the exe: the release profile already writes line
tables (`debug = "line-tables-only"`), so a normal release build profiles at
its normal speed.

```text
cargo build --release
target\release\vicity-sample.exe --seconds 40 --hz 200 --out prof.txt
target\release\vicity-sample.exe --gate-out %LOCALAPPDATA%\vicity\vicity-gate --label <label> --delay 8 --seconds 40 --out prof.txt
```

With `--gate-out` and `--label` it waits until that gate run (see
`tools/gate`) logs its first segment's start, so the samples cover the same
stretch the gate measures; then it waits `--delay` seconds more, plus 2.

What it writes:

- `prof.txt`: the threads by CPU time (from their cycle counts), CPU by
  module, the hottest functions by self time with their callers, by
  inclusive time, the top functions per thread, and where waiting threads
  wait.
- `prof.txt.folded.tsv`: one line per distinct stack (thread id, thread name,
  sample count, frames root first joined by `;`), for flame graphs or your own
  grouping.
- `prof.txt.threads.tsv`: per thread, its CPU time as percent of one core and
  how often it was seen running.

What to know:

- At 200 Hz on the engine's ~150 threads it costs about one core, and a
  sampled gate run measured a few percent slower. Compare sampled runs with
  sampled runs, not with plain ones.
- A sample counts as on-CPU when the thread's cycle count moved and its
  instruction pointer is not in a wait stub (`Nt*Wait*`,
  `NtDelayExecution`, `NtUserGetMessage`, ...). A thread that spins, or wakes
  and sleeps thousands of times a second, shows CPU time by cycles but few
  on-CPU samples.
- Title code has no symbols; it shows as offsets into its prepared image
  (`jaxe-image-....dll+0x...`), and code outside any image as
  `[title code @base]+offset`.
