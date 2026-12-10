# jaxe

An Xbox Series compatibility layer for Windows, tuned for AMD Radeon cards (RX 6000 and newer).

**Download:** [latest release](https://git.gtahub.st/MrEikka/jaxe/releases/latest). Unpack into a new folder, run
`jaxe Launcher.cmd`, pick your own copy's folder, choose High end or Low end and press Play. The first start compiles
shaders once (a progress bar shows it).

**Community:** [ViCity on Fluxer](https://fluxer.gg/C2pOGQfG): questions, help and news of new builds.

No game files are included. Licensed under the GNU General Public License v3.0 or later (see LICENSE); a modified
version of GPL-3.0 code. Bundled third-party parts keep their own licences (Intel XeSS, AMD FidelityFX, OptiScaler, the mod menu).

## Reading the log

- `memory:` (once a minute) ends with `process commit N MB; system commit N of N MB` (`system commit unknown`
  when Windows does not say it). Commit is memory the system has promised to back with RAM or the page file.
  Windows charges the graphics card's memory jaxe uses to it as well, so jaxe's commit is about its RAM in use plus
  its VRAM in use: a high figure alone is no leak. When the system commit reaches its limit (RAM plus page file),
  allocations fail: keep the page file system managed.
- `session watch: minute N` (once a minute): the frame rate and the wait for the GPU over the minute's seconds in
  the world, beside the best minute so far, and the memory by pool in MB with the change since the last line. A
  `session watch: frames wait for the GPU` warning says when that wait steps to 4 times the best minute's (and at
  least 20 ms), with what changed since the last good minute. `JAXE_SESSION_WATCH=0` turns both off (on by default).
