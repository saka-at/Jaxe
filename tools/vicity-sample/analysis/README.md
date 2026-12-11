# Analysis scripts

Quick Python scripts (standard library only) for gate runs and a running engine, used for the AMD
measurements of 2026-12-11. Each takes run folders (`%LOCALAPPDATA%\vicity\vicity-gate\<stamp>-<label>`)
or a process id as arguments. Rough tools, not part of the gate.

| Script | What it prints |
| --- | --- |
| `seg.py <run> [cols]` | per gate segment: median, mean, min and max of `perf.csv` columns (card clock, CPU, memory) |
| `zones.py <vicity.log> <from> <to>` | the `VICITY_CARD_TIMES` lines between two UTC times, averaged: the card's time a frame by kind |
| `hitch.py seg\|play <run>...` | frames from `presents_us`: average fps, 1% and 0.1% lows, frames over 25/33/50/100 ms, what the seconds with a frame over 50 ms had (pipelines being made, cache misses, memory) |
| `pwaits.py <run>...` | in the segments: the title threads' waits for a pipeline not made yet, and draws skipped for one |
| `memmap.py <pid>` | a running engine's committed memory by type (private, mapped, image), the largest private allocations, mapped files |
| `ctxsw.py <seconds>` | per thread of `vicity-engine.exe`: CPU, kernel and user time and context switches a second |
