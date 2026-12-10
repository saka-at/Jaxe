<p align="center">
  <img src="docs/assets/banner.png" alt="ViCity: an Xbox Series compatibility layer for Windows, tuned for AMD Radeon" width="100%">
</p>

<p align="center">
  <a href="https://github.com/saka-at/vicity/releases"><img alt="Download" src="https://img.shields.io/badge/download-releases-ff4d7e?style=for-the-badge"></a>
  <a href="https://fluxer.gg/C2pOGQfG"><img alt="Community on Fluxer" src="https://img.shields.io/badge/community-Fluxer-ff7a55?style=for-the-badge"></a>
  <a href="https://paypal.me/sakacom"><img alt="Support ViCity" src="https://img.shields.io/badge/support-PayPal-ff9a3c?style=for-the-badge"></a>
  <a href="LICENSE"><img alt="Licence: GPL-3.0-or-later" src="https://img.shields.io/badge/licence-GPL--3.0--or--later-2b2233?style=for-the-badge"></a>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#what-you-need">What you need</a> ·
  <a href="#profiles">Profiles</a> ·
  <a href="#the-launcher">The launcher</a> ·
  <a href="#when-something-goes-wrong">Help</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#credits-and-licence">Credits</a>
</p>

---

ViCity runs an Xbox Series game from your own copy on a Windows PC. It loads the console program as it is, answers
the console's system calls on Windows, and turns its graphics commands into Direct3D 12 for your card. It is a fork
of [Jaxe](https://github.com/JaxeMaster/Jaxe) with its own launcher, tuned first for AMD Radeon cards (RX 6000 and
newer). GeForce and other DirectX 12 cards run it too.

> [!IMPORTANT]
> **No game files are included.** You need your own copy of the game, in a folder on your PC.

## Highlights

| | |
|---|---|
| **Made for Radeon** | Crash workarounds chosen per card family (RX 6000, 7000, 9000), Anti-Lag 2, and FSR 4 where the card has it. |
| **Upscaling** | FSR 4.1, 4.0 and 3.1, Intel XeSS and NVIDIA DLSS, from Native down to Ultra Performance. |
| **Frame generation** | FSR 2x and XeSS 2x to 4x, plus an experimental 2x generator that needs no special card. |
| **One launcher** | Reads your PC, picks a profile, and holds every setting with a plain explanation. No command line. |
| **PC setup check** | Driver, pagefile, GPU scheduling, free disk space and more, each with what to do about it. |
| **Safe updates** | A new build is checked against its SHA-256 before it is installed, and the files it replaces are kept until the game has started once. |
| **Extras** | HDR10, ultrawide, DualSense haptics and adaptive triggers, a mod menu, a mods folder, save backups. |
| **Honest window title** | The game window names the console profile, ray tracing and upscaler, and shows the real frame rate with the generated one beside it. |

## Screenshots

<table>
  <tr>
    <td width="50%"><img src="docs/assets/launcher-home.png" alt="The launcher's Home page: profile cards and what is recommended for this PC"></td>
    <td width="50%"><img src="docs/assets/launcher-graphics.png" alt="The launcher's Graphics page: console profile, ray tracing, resolution, upscaler"></td>
  </tr>
  <tr>
    <td align="center"><sub><b>Home:</b> the profile for your PC, and Play</sub></td>
    <td align="center"><sub><b>Graphics:</b> every setting on top of the profile</sub></td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/assets/launcher-pc-setup.png" alt="The launcher's PC setup page: checks of the driver, GPU scheduling, Game Mode and the pagefile"></td>
  </tr>
  <tr>
    <td colspan="2" align="center"><sub><b>PC setup:</b> what Windows and your driver need, checked on your PC</sub></td>
  </tr>
</table>

<sub>The pictures show the launcher's preview with sample data, not a real PC.</sub>

## Quick start

1. **Download** the newest package from [Releases](https://github.com/saka-at/vicity/releases) and unpack it into a
   new, empty folder. If that page is empty, no package is out yet: [build from source](#build-from-source) or ask
   in the [community](https://fluxer.gg/C2pOGQfG).
2. **Start `vicity.exe`**, the launcher.
3. **Pick your game folder**: the one that holds `MicrosoftGame.Config` and the game's `.exe`.
4. **Leave the profile on Auto**, or choose one yourself (see [Profiles](#profiles)).
5. **Press Play.** The first start compiles the game's shaders once and shows a progress bar. That takes several
   minutes; later starts are quick.

Open **PC setup** in the launcher before your first long session. It says if the driver is too old or the pagefile
too small, which are common causes of crashes.

## What you need

| | For the Low end profile | For the High end profile |
|---|---|---|
| **Windows** | Windows 10 or 11, 64-bit | the same |
| **Graphics card** | A DirectX 12 card with 8 GB of video memory | 12 GB or more; 16 GB for full Series X detail |
| **Graphics driver** | AMD 24.1.1 or newer (RX 9000: 25.3.1), NVIDIA 572.16 or newer | the same |
| **Memory** | Under 24 GB of RAM works here | 24 GB of RAM or more |
| **Pagefile** | Managed by Windows, or at least 32 GB | the same |
| **Disk** | The game, plus at least 5 GB free for the shader cache | 20 GB or more free |

The launcher never refuses a PC. Below these figures it picks lower settings and says why.

## Profiles

A profile is the base for every setting. Anything you change on the other pages sits on top of it.

| Profile | Runs the game as | Meant for |
|---|---|---|
| **Auto** | Picked for your PC: Low end under 12 GB of video memory or 24 GB of RAM, otherwise High end | Everyone, to start with |
| **Low end** | Series S, 1080p, upscaler on Performance, lower detail | 8 GB cards |
| **High end** | Series X, the game's own detail with ray tracing, upscaler on Quality | 12 GB cards and up |
| **★ Ultra** | Series X, 1440p, upscaler on Ultra Quality, top detail | 16 GB cards and up |

On top of the profile, the **Detail preset** (Potato, Low, Medium, High, Ultra) moves textures, shadows, grass and
the rest in one step. The Home page also lists what it would **recommend for this PC**; nothing changes until you
take it.

## The launcher

| Page | What it is for |
|---|---|
| **Home** | Your PC, the profile cards, quick settings, the game folder, and Play. |
| **Graphics** | Console profile, ray tracing, resolution, ultrawide, HDR, upscaler and its quality, FSR version, frame rate cap, frame generation, Anti-Lag 2, streaming memory, the AMD crash fix. |
| **Detail** | The Detail preset and every single detail setting: textures, shadows, reflections, particles, motion blur, field of view, HDR brightness. |
| **Saves** | Your saves and their backups. |
| **System** | Window mode, controls and button icons, intro videos, the mod menu, mods, multiplayer, shader compiling, crash reports, and a field for advanced switches. |
| **PC setup** | Checks of the driver, GPU scheduling, Game Mode, pagefile, free space, GPU timeout, long paths and Controlled folder access. One button sets the pagefile to Windows-managed, after asking. |
| **Tools** | Updates, feedback, logs, the shader cache, and the install's folders. |

Point at a row to read what it does. A dot marks a setting you changed from its default, and changes save by
themselves. Keys: **F5** or **Ctrl+Enter** plays, **1** to **7** switch pages.

Above Play, on every page, are **Join Fluxer**, **Support ViCity**, and the build's version with **Check updates**.

More about the launcher, its command line and its tests: [launcher/README.md](launcher/README.md).

## In the game

| Key | What it does |
|---|---|
| **F3** | Performance overlay: frame rate, upscaler, frame generation, ray tracing, memory |
| **F4** | Mod menu (VISE), when turned on under System |
| **F7** | Multiplayer (sixm), when turned on under System |
| **F10** | The game's settings menu; what you change there is kept |

The window title says what is really running:

```
ViCity | Series X | High end | RT on | FSR 4.1 Quality | 30 fps (60 with frame generation, held to the 60 Hz display)
```

The first frame rate is what the game draws. The one in brackets is what you see with generated frames, and it
says so when your display holds it back.

### Mods

Put `.dll` or `.asi` mods into the `mods` folder of the install; they load at the next start. **System › Mods**
turns them all off without deleting anything, to find out whether a mod causes a problem. Only use mods from people
you trust: a mod is a program and can do anything on your PC.

## When something goes wrong

1. **Open PC setup** and fix what it marks. A fixed pagefile below 32 GB and an old driver are behind many crashes.
2. **A Radeon card "lost the device"** (the game closes and the log says `device removed`): set
   **Graphics › AMD crash fix** to **On**. The launcher offers this by itself after such a crash.
3. **Things pop in late:** that is **System › Shader compiles in play** on **Smooth**, the default: the game does
   not wait for a shader it meets for the first time. **Complete** waits instead, so nothing is missing, but the
   game stutters until every shader is compiled.
4. **Send it to us.** After a crash the launcher asks whether to send a report, and **Tools › Send feedback** works
   at any time. A report holds your PC's parts, the build's version, the crash line and, if you tick it, the newest
   logs and settings. Your Windows user name, PC name and IP addresses are removed first.
5. **Ask** in the [community on Fluxer](https://fluxer.gg/C2pOGQfG), or open an
   [issue](https://github.com/saka-at/vicity/issues).

<details>
<summary><b>Where things are stored</b></summary>

| What | Where |
|---|---|
| Settings | `jaxe.ini` in the install folder |
| Logs | `logs\` in the install folder (`run-*.log`, `settings-*.txt`) |
| Saves and the game's own settings | `data\<title id>\` in the install folder |
| Mods | `mods\` in the install folder |
| Shader cache | `%LOCALAPPDATA%\jaxe\cache`, or the folder you set in the launcher |
| Files an update replaced | `.vicity-update\previous` in the install folder |

An update keeps your settings, saves, mods, caches and logs.

</details>

<details>
<summary><b>Advanced switches</b></summary>

Almost everything is a setting in the launcher. For the rest, **System › Advanced switches** takes `NAME=value`
pairs separated by `;`. They are applied last, over every other setting. The ones asked for most:

| Switch | Values | What it does |
|---|---|---|
| `JAXE_FRAME_RATE` | `60`, `0` | Frame rate cap; `0` is uncapped |
| `JAXE_RESOLUTION` | `2560x1440` | Output size |
| `JAXE_UPSCALER` | `fsr`, `xess`, `dlss`, `off` | Upscaler |
| `JAXE_FSR_VERSION` | `4.1`, `4.0`, `3.1` | Forces an FSR version |
| `JAXE_FRAME_GENERATION` | `2x` | Frame generation, with `JAXE_FRAME_GENERATOR` = `fsr`, `dlss` or `mv` |
| `JAXE_XESS_FG` | `2`, `3`, `4` | XeSS frame generation |
| `JAXE_ANTILAG2` | `1` | Anti-Lag 2 on Radeon |
| `JAXE_HDR` | `1` | HDR10 output |
| `JAXE_DISPLAY_MODE` | `borderless`, `fullscreen`, `windowed` | Window mode |
| `JAXE_PERF_OVERLAY` | `1` | Shows the F3 overlay from the start |
| `JAXE_CAPTION` | `detail`, `short`, `off` | Window title: with frame time and draws, the old short form, or left alone |
| `JAXE_DS_HAPTICS` | `0`, `1` | DualSense haptics off, or forced on |
| `JAXE_NO_MODS` | `1` | Loads no mods |
| `JAXE_SESSION_WATCH` | `0` | Turns the once-a-minute log lines off |

</details>

<details>
<summary><b>Reading the log</b></summary>

- `memory:` (once a minute) ends with `process commit N MB; system commit N of N MB` (`system commit unknown`
  when Windows does not say it). Commit is memory the system has promised to back with RAM or the page file.
  Windows charges the graphics card's memory the game uses to it as well, so its commit is about its RAM in use plus
  its VRAM in use: a high figure alone is no leak. When the system commit reaches its limit (RAM plus page file),
  allocations fail: keep the page file system managed.
- `session watch: minute N` (once a minute): the frame rate and the wait for the GPU over the minute's seconds in
  the world, beside the best minute so far, and the memory by pool in MB with the change since the last line. A
  `session watch: frames wait for the GPU` warning says when that wait steps to 4 times the best minute's (and at
  least 20 ms), with what changed since the last good minute. `JAXE_SESSION_WATCH=0` turns both off (on by default).

</details>

## Build from source

You need Windows, the Visual Studio C++ build tools, and the Windows SDK (for `dxc`, the shader compiler). The Rust
toolchain is named in `rust-toolchain.toml`; rustup installs it by itself.

```powershell
# the engine  ->  target\release\jaxe.exe
cargo build --release -p jaxe

# the launcher  ->  launcher\src-tauri\target\release\vicity.exe   (needs Node.js and pnpm)
cd launcher
pnpm install
pnpm tauri build --no-bundle
```

A full install also holds files that are not built here, such as the Direct3D 12 runtime in `bin\D3D12` and the FSR
runtime in `bin\fsr`. The simplest way to try your own build is to put `jaxe.exe` into `bin\` of an existing
install, and `vicity.exe` beside its `jaxe.ps1`.

```powershell
cargo test --workspace --no-fail-fast      # the engine's tests
cd launcher\src-tauri; cargo test          # the launcher's tests
```

<details>
<summary><b>What is where in this repository</b></summary>

| Path | What it holds |
|---|---|
| `apps/jaxe` | The program itself: start-up, the Direct3D 12 runtime it brings, mods loading |
| `crates/jaxe-pe`, `jaxe-loader` | Reading the console program and running its code inside our process |
| `crates/jaxe-hle` | The console's system calls, answered on Windows (input, audio, storage) |
| `crates/jaxe-gpu` | The console's graphics on Direct3D 12: upscalers, frame generation, HDR, the window |
| `crates/jaxe-shader` | The console's shaders turned into shaders for your card |
| `crates/jaxe-formats`, `jaxe-pipeline` | The console's data formats, and converting game data on your PC |
| `crates/jaxe-game` | Everything that belongs to one game: its formats and the hooks in its code |
| `crates/jaxe-coop`, `jaxe-coop-shell`, `jaxe-abi` | Two-player co-op (see `crates/jaxe-coop/FRAMEWORK.md`) |
| `launcher` | The ViCity launcher (Tauri 2: Rust and TypeScript) |
| `release` | The classic PowerShell launcher and the bundled OptiScaler |
| `tools/gate`, `tools/jaxe-gate` | Unattended test runs that judge a build: PASS, FAIL or ERROR, with frame rates |
| `tools/jaxe-replay` | Plays one captured frame back outside the game, to study a graphics fault |
| `tools/report-relay` | The small web service that carries crash reports and feedback to the team |
| `shaders/replace` | Hand-written replacement shaders |
| `locales` | The engine's translations |

</details>

Changes are welcome as pull requests against `main`. Say what you tested and on which card, and say so plainly when
a change was not run in the game.

## Community and support

- **[Fluxer](https://fluxer.gg/C2pOGQfG):** questions, help, and news of new builds.
- **[Issues](https://github.com/saka-at/vicity/issues):** bugs and ideas, best together with a report sent from the
  launcher.
- **[PayPal](https://paypal.me/sakacom):** if you want to support the work. ViCity itself is free.

## Credits and licence

ViCity is a fork of [Jaxe](https://github.com/JaxeMaster/Jaxe) and stands on its authors' work. Several
improvements were ported from other projects of the same family, named in the code where they are used: larp and
larp-amd, Darner, DropItLikeItsHot, vodka and VIctory-xmem.

Licensed under the **GNU General Public License v3.0 or later** (see [LICENSE](LICENSE)); this is a modified version
of GPL-3.0 code. Parts from others keep their own licences:

| Part | From | How it gets to you |
|---|---|---|
| OptiScaler, MFG Unlocker | OptiScaler (GPL-3.0), dashdogy/MFG-Unlocker (MIT) | In this repository, under `release/optiscaler` |
| D3D12 Memory Allocator | AMD GPUOpen | Source in `crates/jaxe-gpu/d3d12ma` |
| AMD FidelityFX (FSR) | AMD | In the package (`bin\fsr`), loaded when the game runs |
| Direct3D 12 Agility SDK | Microsoft | In the package (`bin\D3D12`) |
| Intel XeSS, NVIDIA DLSS, Apex ANR | Intel, NVIDIA, apex-compute | Downloaded by the launcher when a setting needs them, at a fixed version and checked against a known hash |
| VISE mod menu, sixm multiplayer, VI-Ultrawide | letilav0 (MIT), traidy2222 (GPL-3.0), outcome | Downloaded by the launcher when you turn them on |

ViCity is not affiliated with Microsoft, Xbox, or any game publisher. All trademarks belong to their owners.
