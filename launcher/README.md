# ViCity launcher

A desktop launcher for the install (Tauri 2: Rust backend, HTML/TypeScript UI in Microsoft Edge WebView2, which
Windows 10 and 11 already have). It replaces the PowerShell window step by step; until it does everything,
`jaxe.ps1` stays in the install and both work on the same `jaxe.ini`.

## What it does now

- **Play:** your PC (card, video memory, RAM, processor) and what **Auto** picks on it and why; profile cards; quick
  settings; the game folder; the shader cache's size. **Play** (or F5) starts the game with the saved settings
  through `jaxe.ps1 -NoGui`, the same path the classic launcher's Play button takes (environment, game settings,
  DLSS/XeSS/mod menu downloads, OptiScaler).
- **Graphics, Detail, System:** every setting of the classic launcher's tabs of the same name, with its help text
  (point at a row). Rows that do nothing on this card are hidden (Anti-Lag 2, FSR version and the AMD crash fix on
  NVIDIA). A dot marks a setting changed from its default. Changes save by themselves.
- **Tools:** logs, mods, saves, shader cache and install folders, and the classic launcher for the tools not moved
  here yet (compile shaders, import saves, updates, feedback, Tune).
- `vicity.exe --info > info.json`: what the launcher detects (install, settings, PC, Auto), for bug reports.

Keys: F5 or Ctrl+Enter plays, 1-5 switch pages.

## Build

Needs Rust (the repository's toolchain), Node.js and pnpm.

```powershell
cd launcher
pnpm install
pnpm tauri build --no-bundle        # -> src-tauri\target\release\vicity.exe
```

Put `vicity.exe` in the install folder, beside `jaxe.ps1` and `bin\`. It finds the install by looking for
`jaxe.ps1` in its own folder and the folders above it; `VICITY_ROOT` names another one.

`pnpm dev` serves the UI alone at http://127.0.0.1:1420 with made-up data (no backend), for work on the look;
`pnpm tauri dev` runs the real window with hot reload.

## Next steps

1. Launch logic in Rust (Get-Launch, Set-GameSettings, Start-Game), so Play no longer goes through PowerShell.
2. Tools: compile shaders with progress, save import, update check, crash reports and feedback through the relay.
3. Languages (the classic launcher's ten translations) and the Tune benchmark.
4. Retire `jaxe.ps1` once nothing needs it.
