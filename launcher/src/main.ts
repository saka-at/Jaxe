import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { logo } from "./logo";
import guides from "./guides.json";
import { DEFAULTS, PAGES, PROFILES, QUICK, STAR, choiceLists, findSetting, helpOf, labelOf, unstar, type Ctx, type Setting } from "./schema";
import { setLanguage, t, th, tn } from "./i18n";

// ---- backend ----------------------------------------------------------------

interface Hardware { gpu: string; family: string; vendor: string; rtx: boolean; vramGb: number; ramGb: number; threads: number; cpu: string; monitorWidth: number; monitorHeight: number }
interface Auto { profile: string; upscaler: string; why: string[] }
/** Settings recommended for this PC (`hardware::recommend`): taken only when the player says so. */
interface Pick { key: string; value: string; why: string }
interface Recommendation { signature: string; picks: Pick[]; notes: string[] }
interface Title { exe: string; titleId: string }
interface Boot { root: string; rootOk: boolean; rootProblem: string | null; version: string; launcherVersion: string; settings: Record<string, string>; title: Title | null; hardware: Hardware; auto: Auto; recommend: Recommendation; support: boolean }
interface CacheInfo { path: string; bytes: number; files: number; hasPipelines: boolean }
/** The shader compile's progress (`compile-progress`): a step before it runs, then the count. */
interface Step { say: string; done: number; total: number; secs: number }
interface Compiled { total: number; left: number; secs: number; stopped: boolean; log: string }
/** A crash of the game the launcher has not asked about yet. */
interface Crash { deviceRemoved: boolean }
/** The newest release against this install (`update_check`). */
interface UpdateInfo { current: string; latest: string; newer: boolean; name: string; notes: string; page: string; published: string; size: number; checksum: boolean }
/** How far an update's install is (`update-progress`). */
interface UpdateStep { say: string; done: number; total: number }
/** The previous version an update keeps until the game has started once with the new one. */
interface Kept { from: string; to: string; state: string }
interface SetupLink { id: string; label: string }
interface SetupFix { label: string; changes: string[]; admin: boolean; restart: boolean; undo: string }
/** One check of the PC setup page. */
interface SetupCheck { id: string; title: string; status: "ok" | "warn" | "bad" | "info"; detail: string; advice: string | null; links: SetupLink[]; fix: SetupFix | null }
/** One file of the game folder against the known list (`verify`): unchecked is a big file of the right size not hashed yet. */
interface GameFile { path: string; state: "verified" | "missing" | "different" | "unchecked" | "unlisted"; size: number; expected: number }
/** The game folder's check. `build` is "" with no known list for this game; `signature` names the missing and differing files. */
interface GameCheck { build: string; version: string; files: GameFile[]; verified: number; missing: number; different: number; unchecked: number; unlisted: number; signature: string; acknowledged: boolean; cancelled: boolean }
/** How far the full check is (`verify-progress`), in bytes and files. */
interface VerifyProgress { done: number; total: number; filesDone: number; files: number; current: string }

// Outside Tauri (a plain browser on the dev server) the page runs on made-up data, to work on the look.
// ?demo=running, ?demo=preparing, ?demo=compiling, ?demo=crash and ?demo=nofolder show those states; ?demo=update a
// newer release, ?demo=kept an update's previous version kept and ?demo=nomods an empty mods folder; ?demo=files game files that
// differ, ?demo=fullcheck the full check running. ?support=0: no PayPal
// link set (no Support button).
const demo = !isTauri();
const demoState = demo ? (new URLSearchParams(location.search).get("demo") ?? "") : "";
const demoBoot: Boot = {
  root: "D:\\Games\\ViCity", rootOk: true, rootProblem: null, version: "2026.12.09.3", launcherVersion: "0.1.0",
  settings: { GameDir: demoState === "nofolder" ? "" : "D:\\Games\\Title" }, title: demoState === "nofolder" ? null : { exe: "game.exe", titleId: "1A2B3C4D" },
  hardware: { gpu: "NVIDIA GeForce RTX 5050", family: "Other", vendor: "NVIDIA", rtx: true, vramGb: 8, ramGb: 16, threads: 12, cpu: "AMD Ryzen 5 7600 6-Core Processor", monitorWidth: 2560, monitorHeight: 1440 },
  auto: { profile: "Low end", upscaler: "DLSS Performance", why: ["8 GB graphics memory: Low end (High end needs 12 GB+)", "16 GB RAM: Low end (High end needs 24 GB+)", "GeForce RTX: DLSS upscaling (in place of FSR 3.1)"] },
  recommend: {
    signature: "1|NVIDIA GeForce RTX 5050|8|16|12",
    picks: [
      { key: "DetailPreset", value: "Low", why: "Low: 8 GB graphics memory" },
      { key: "Console", value: "Series S", why: "Series S: 8 GB graphics memory (Series X needs 16 GB+; 12 GB cards ran at 10-25 fps on it)" },
      { key: "Upscaler", value: "DLSS", why: "GeForce RTX: DLSS" },
      { key: "UpscaleQuality", value: "Balanced", why: "Balanced: renders at 0.58 of the size, the mode most reported on 8 GB cards" },
      { key: "FrameGen", value: "Off", why: "Off: on cards under 12 GB it lowered the base rate" },
      { key: "StreamBudget", value: "Auto", why: "Auto: below it streaming starves (stuck menus, a crash under about 2500 MB), above it the card evicts" },
    ],
    notes: [],
  },
  support: new URLSearchParams(location.search).get("support") !== "0",
};
/** Made-up saves, dated from now. */
function demoSaves() {
  const now = Math.floor(Date.now() / 1000);
  const slot = (slot: string, index: number, title: string, percent: number, ago: number) =>
    ({ slot, index, autosave: index === 15, title, percent, saved: now - ago });
  const stamp = (ago: number) => {
    const d = new Date((now - ago) * 1000);
    const p = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
  };
  const slots = [
    slot("SARC0015", 15, "(Autosave) Laying Pipe", 7.92, 1260),
    slot("SARC0000", 0, "Gone Fishing", 2.97, 86400 + 7200),
    slot("SARC0001", 1, "Imported save", 70.29, 4 * 86400),
    slot("SARC0002", 2, "Night Shift", 41.5, 9 * 86400),
  ];
  return {
    slots,
    backups: [
      { id: `save-${stamp(1300)}`, kind: "play", note: "", stamp: stamp(1300), slots: slots.slice(1) },
      { id: stamp(3 * 3600), kind: "own", note: "Before restoring", stamp: stamp(3 * 3600), slots: slots.slice(0, 2) },
      { id: `save-${stamp(86400)}`, kind: "play", note: "", stamp: stamp(86400), slots: slots.slice(1) },
      { id: stamp(5 * 86400), kind: "own", note: "", stamp: stamp(5 * 86400), slots: slots.slice(2) },
    ],
  };
}
const demoUpdate: UpdateInfo = {
  current: "2026.12.09.3", latest: demoState === "update" ? "2026.12.11.1" : "2026.12.09.3", newer: demoState === "update",
  name: "ViCity 2026.12.11.1", published: "2026-12-11", size: 182_400_000, checksum: true, page: "https://github.com/saka-at/vicity/releases",
  notes: "Crash fixes\n- A crash after about 30 minutes while building descriptor tables\n- Blue sparks near water\nPicture\n- Smeared textures at native 4K",
};
const demoChecks: SetupCheck[] = [
  { id: "driver", title: "Graphics driver", status: "ok", detail: "NVIDIA GeForce RTX 5050: driver 581.57, dated 10-21-2025.", advice: null, links: [], fix: null },
  { id: "hags", title: "Hardware-accelerated GPU scheduling", status: "warn", detail: "Off. DLSS frame generation needs it.", advice: "Turn it on under Settings › System › Display › Graphics › Advanced graphics settings, then restart Windows.", links: [{ id: "graphics", label: "Open graphics settings" }], fix: null },
  { id: "gamemode", title: "Windows Game Mode", status: "ok", detail: "On.", advice: null, links: [{ id: "gamemode", label: "Open Game Mode settings" }], fix: null },
  { id: "pagefile", title: "Pagefile (virtual memory)", status: "warn", detail: "Fixed, up to 4.0 GB. Now 4.0 GB of pagefile with 16 GB of RAM: 20 GB in all. The game reserves (commits) far more memory than it uses. When RAM and pagefile together run out, it ends with an out-of-memory crash even with RAM free.", advice: "Let Windows manage the pagefile, or give it at least 32 GB (Initial and Maximum size), then restart Windows.", links: [{ id: "virtualmemory", label: "Open virtual memory settings" }],
    fix: { label: "Let Windows manage it", admin: true, restart: true, undo: "In the same Virtual memory window: turn the automatic option off and enter the sizes again.", changes: ["Turns on \"Automatically manage paging file size for all drives\" (System Properties › Advanced › Performance › Virtual memory).", "Replaces the setting now (C:\\pagefile.sys 1024 4096). It is written to logs\\pagefile-before-<time>.txt in the install first."] } },
  { id: "disk", title: "Free space for the shader cache", status: "ok", detail: "212 GB free on the drive of C:\\Users\\you\\AppData\\Local\\jaxe\\cache.", advice: null, links: [{ id: "open:cache", label: "Open the cache" }], fix: null },
  { id: "tdr", title: "GPU timeout (TDR)", status: "ok", detail: "Windows' defaults (a card that does not answer for 2 seconds is reset).", advice: null, links: [{ id: "tdr", label: "Microsoft: TDR registry keys" }], fix: null },
  { id: "longpaths", title: "Long paths", status: "ok", detail: "The longest path in the game and install folders is 168 characters (Windows' limit: 260).", advice: null, links: [], fix: null },
  { id: "cfa", title: "Controlled folder access", status: "ok", detail: "Off.", advice: null, links: [], fix: null },
];

/** Made-up mods: one on with its files, one off, one of multiplayer's (managed), one loaded in its place elsewhere. */
const demoMods = {
  folders: [{ place: "install", label: "mods", path: "D:\\Games\\ViCity\\mods" }, { place: "bin", label: "bin\\mods", path: "D:\\Games\\ViCity\\bin\\mods" }, { place: "user", label: "%LOCALAPPDATA%\\jaxe\\mods", path: "C:\\Users\\you\\AppData\\Local\\jaxe\\mods" }],
  mods: [
    { place: "install", folder: "mods", name: "FasterCars.asi", enabled: true, size: 412_672, modified: 1765300000, version: "1.2.0.0", product: "Faster Cars", description: "Faster Cars mod", sha256: "9F86D081884C7D659A2FEAA0C55AD015A3BF4F1B2B0B822CD15D6C15B0F00A08", companions: ["FasterCars.ini"], managed: null, shadowed: null },
    { place: "install", folder: "mods", name: "sixm_host.dll", enabled: true, size: 88_064, modified: 1765100000, version: "", product: "", description: "", sha256: "60303AE22B998861BCE3B28F33EEC1BE758A213C86C93C076DBE9F558C11C752", companions: [], managed: "Multiplayer (sixm): the launcher puts it here and takes it away. System › Multiplayer turns it on and off.", shadowed: null },
    { place: "install", folder: "mods\\disabled", name: "NoHud.dll", enabled: false, size: 51_200, modified: 1764900000, version: "0.9.3.0", product: "NoHud", description: "", sha256: "FD61A03AF4F77D870FC21E05E7E80678095C92D808CFB3B5C279EE04C74ACA13", companions: ["NoHud", "NoHud.log"], managed: null, shadowed: null },
    { place: "user", folder: "%LOCALAPPDATA%\\jaxe\\mods", name: "fastercars.asi", enabled: true, size: 409_600, modified: 1763000000, version: "1.1.0.0", product: "Faster Cars", description: "", sha256: "A665A45920422F9D417E4867EFDC4FB8A04A1F3FFF1FA07E998E86F7F7A27AE3", companions: [], managed: null, shadowed: "Not loaded: fastercars.asi in mods loads first." },
  ],
};
const demoAdd = {
  token: "1", source: "FasterCars-1.3.zip", conflictsOn: ["FasterCars.ini"], conflictsOff: [],
  items: [
    { name: "FasterCars", folder: true, size: 2_400_000, files: 12, isMod: false, sha256: "", version: "", product: "" },
    { name: "FasterCars.asi", folder: false, size: 418_816, files: 1, isMod: true, sha256: "2C26B46B68FFC68FF99B453C1D30413413422D706483BFA0F98A5E886266E7AE", version: "1.3.0.0", product: "Faster Cars" },
    { name: "FasterCars.ini", folder: false, size: 1_204, files: 1, isMod: false, sha256: "", version: "", product: "" },
  ],
};

/** A made-up check of the game folder: all verified, or (?demo=files) two files that differ. */
function demoCheck(): GameCheck {
  const bad = demoState === "files";
  const files: GameFile[] = [
    { path: "game.exe", state: "verified", size: 120_000_000, expected: 120_000_000 },
    { path: "data/world.pak", state: bad ? "different" : "verified", size: 812_000_000, expected: 812_000_000 },
    { path: "data/audio.pak", state: bad ? "missing" : "verified", size: 0, expected: 2_100_000_000 },
    { path: "readme-mine.txt", state: "unlisted", size: 1_204, expected: 0 },
  ];
  return {
    build: "1A2B3C4D 1.0.0.0", version: "1.0.0.0", files, verified: bad ? 104 : 106, missing: bad ? 1 : 0, different: bad ? 1 : 0, unchecked: 0, unlisted: 1,
    signature: bad ? "1A2B3C4D 1.0.0.0 0f" : "", acknowledged: false, cancelled: false,
  };
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!demo) return invoke<T>(cmd, args);
  const fake: Record<string, unknown> = {
    boot: demoBoot, status: ["running", "preparing", "compiling"].includes(demoState) ? demoState : "idle", save_settings: null, play: null, open_folder: null,
    compile_shaders: null, stop_compile: null,
    crash_check: demoState === "crash" ? { deviceRemoved: false } : null, send_report: "Sent. Thank you!",
    save_logs: "C:\\Users\\you\\Desktop\\jaxe-logs-20261210-101500.zip",
    cache_info: { path: "C:\\Users\\you\\AppData\\Local\\jaxe\\cache", bytes: 2.3e9, files: 41000, hasPipelines: true },
    check_game_dir: { exe: "game.exe", titleId: "1A2B3C4D" },
    list_saves: demoSaves(), backup_saves: "20261210-101500", restore_backup: null, delete_backup: null, import_saves: 3,
    export_saves: "C:\\Users\\you\\Desktop\\ViCity-saves-20261210-101500.zip",
    update_check: demoUpdate, update_kept: demoState === "kept" ? { from: "2026.12.09.2", to: "2026.12.09.3", state: "started" } : null,
    update_page: null, update_install: null, update_go_back: null,
    setup_checks: demoChecks, setup_open: null, setup_fix: "Windows manages the pagefile now. Restart Windows to apply it.",
    mods_list: demoState === "nomods" ? { mods: [], folders: demoMods.folders } : demoMods, mods_set: null, mods_remove: [], mods_inspect: demoAdd, mods_add: [], mods_forget: null,
    verify_quick: demoCheck(), verify_full: demoCheck(), verify_stop: null, verify_ack: null,
    slots_list: [{ num: 1, saved: "2026-12-09T21:40:12", profile: "High" }, null, { num: 3, saved: "2026-11-30T18:02:55", profile: "Auto" }, null],
    slot_save: null, slot_load: { values: { Upscaler: "FSR", UpscaleQuality: "Quality" }, profile: "High", extra: "" },
    export_settings: 40, read_settings_file: { Upscaler: "XeSS", UpscaleQuality: "Balanced", FrameRate: "120", Console: "PS5 Pro" },
    reset_all_settings: null, reset_game_settings: true,
    list_presets: [
      { file: "Prologue.zip", name: "Prologue", size: 1_850_000 }, { file: "Chapter 2.zip", name: "Chapter 2", size: 2_410_000 },
      { file: "70 Percent.zip", name: "70 Percent", size: 6_200_000 }, { file: "100 Percent.zip", name: "100 Percent", size: 7_900_000 },
    ],
    load_preset: 3,
    other_install: { from: "D:\\Games\\jaxe-old\\data\\1A2B3C4D", slots: demoSaves().slots, storage: true }, import_other: "D:\\Games\\jaxe-old\\data\\1A2B3C4D",
    cache_move_plan: { from: "C:\\Users\\you\\AppData\\Local\\jaxe\\cache", to: "D:\\Games\\jaxe-cache", bytes: 2.3e9, files: 41000, same: false, existing: 0 },
    cache_move: "D:\\Games\\jaxe-cache",
    downloads_state: { xess: true, anr: false, sixm: "p11.34" }, get_download: "Multiplayer (sixm) is up to date: p11.34.",
    launch_info: "", open_amd_software: null, open_bindings: null,
    tune_state: demoState.startsWith("tune-") ? {
      running: demoState === "tune-running",
      progress: demoState === "tune-running" ? { target: 60, step: 2, steps: 6, phase: "measuring", secs: 64, runs: [
        { step: 0, fps: 44.8, lines: 22, world: true, endedEarly: false, secs: 214 }, { step: 1, fps: 53.1, lines: 22, world: true, endedEarly: false, secs: 198 }] } : null,
      last: demoState === "tune-running" ? null : demoTune(demoState.slice(5)),
      recovered: null,
    } : { running: false, progress: null, last: null, recovered: null },
    tune_stop: null, tune_forget: null,
    switch_values: { stock: { JAXE_FRAME_RATE: "60", JAXE_UPSCALER: "fsr", JAXE_UPSCALER_SCALE: "0.5" }, active: { JAXE_FRAME_RATE: "120", JAXE_UPSCALER: "fsr", JAXE_UPSCALER_SCALE: "0.6667", JAXE_FRAME_GENERATION: "2" } },
  };
  return fake[cmd] as T;
}

// ---- state ------------------------------------------------------------------

let boot: Boot;
const values: Record<string, string> = { ...DEFAULTS };
let page = "play";
let running = false;
/** Play prepares the game (downloads, settings) and has not started jaxe.exe yet. */
let preparing = false;
/** The step Play is at, while it prepares. */
let progress = demoState === "preparing" ? "Downloading the mod menu (VISE)" : "";
/** Changes when Play starts and ends: a status poll begun before is stale and dropped. */
let playGen = 0;
/** Between the click and the backend's answer (a poll then must not re-enable Play). */
let launching = false;
/** The "end it and start again?" question is open: the page still shows the running game. */
let asking = false;
const starting = () => preparing || launching;
const ready = () => boot.rootOk && !!boot.title;
let cache: CacheInfo | null = null;
/** Shaders are being compiled (ahead of play): its progress so far. */
let compiling: (Step & { fresh: boolean }) | null = demoState === "compiling" ? { say: "", done: 1830, total: 4120, secs: 96, fresh: false } : null;
/** This window asked for the compile and waits for its answer (else the status poll ends it). */
let compileCall = false;
/** Changes when a compile starts and ends: a status poll begun before is stale and dropped. */
let compileGen = 0;
let toastTimer = 0;
const pending: Record<string, string> = {};
let saveTimer = 0;
/** The newest release, once checked. */
let upd: UpdateInfo | null = null;
let updErr = "";
let updChecking = false;
/** The check running is the quiet one at start (an offline PC says nothing). */
let updQuiet = false;
/** An update being installed: how far. */
let updStep: UpdateStep | null = null;
/** The previous version an update keeps. */
let kept: Kept | null = null;
/** The PC setup page's checks, once run. */
let checks: SetupCheck[] | null = null;
/** The game folder's check: undefined before the first answer, null with no folder (or no answer). */
let gcheck: GameCheck | null | undefined;
let gcheckGen = 0;
/** The full check's progress while it runs. */
let fullCheck: VerifyProgress | null = demoState === "fullcheck" ? { done: 61e9, total: 225e9, filesDone: 23, files: 108, current: "data/world.pak" } : null;
let fullStopping = false;
let checksBusy = false;
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

const ctx = (): Ctx => ({ vendor: boot.hardware.vendor, rtx: boot.hardware.rtx });
const $ = <T extends HTMLElement>(sel: string, root: ParentNode = document) => root.querySelector<T>(sel)!;
const esc = (s: string) => s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

function set(key: string, value: string) {
  const lang = key === "Language" && value !== values.Language;
  values[key] = value;
  pending[key] = value;
  if (lang) void changeLanguage(value);
  // The classic launcher drops an Ultra PC pick unless its "Show Ultra PC pill" is on.
  if (key === "Console" && unstar(value) === "Ultra PC") { values.ShowUltraPill = "On"; pending.ShowUltraPill = "On"; }
  clearTimeout(saveTimer);
  saveTimer = window.setTimeout(flush, 250);
}
async function flush() {
  const batch = { ...pending };
  for (const k of Object.keys(batch)) delete pending[k];
  if (!Object.keys(batch).length) return;
  try { await call("save_settings", { values: batch }); } catch (e) { toast(String(e), true); }
}

const ICON_OK = '<svg viewBox="0 0 24 24"><path d="M5 12l5 5 9-10"/></svg>';
const ICON_BAD = '<svg viewBox="0 0 24 24"><path d="M12 7v6M12 17h.01"/></svg>';

function toast(text: string, bad = false) {
  const t = $("#toast");
  // Long texts (Play's warnings) stay long enough to read.
  const ms = Math.max(bad ? 6000 : 2600, text.length * 45);
  t.innerHTML = `<span class="ti">${bad ? ICON_BAD : ICON_OK}</span><span>${esc(text)}</span><i class="tb"></i>`;
  t.style.setProperty("--d", `${ms}ms`);
  t.className = bad ? "toast bad" : "toast";
  void t.offsetWidth;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => t.classList.remove("show"), ms);
}

// ---- looks (this launcher's colours; the game's menus have their own Theme setting) ----

const LOOKS = [
  { id: "sunset", name: "Sunset", a1: "#ff4d7e", a2: "#ff9a3c" },
  { id: "midnight", name: "Midnight", a1: "#38bdf8", a2: "#818cf8" },
  { id: "neon", name: "Neon", a1: "#f0479b", a2: "#8b5cf6" },
  { id: "mint", name: "Mint", a1: "#34d399", a2: "#22d3ee" },
  { id: "gold", name: "Gold", a1: "#f59e0b", a2: "#fde047" },
  { id: "mono", name: "Mono", a1: "#fafafa", a2: "#a1a1aa" },
];
// Kept by the launcher's web view: jaxe.ini is shared with the classic launcher, which drops keys it does not know.
let look = (() => { try { return localStorage.getItem("vicity.look") ?? "sunset"; } catch { return "sunset"; } })();
if (demo) look = new URLSearchParams(location.search).get("look") ?? look;
if (!LOOKS.some((l) => l.id === look)) look = "sunset";

function paintLook() {
  document.documentElement.dataset.theme = look;
  document.querySelectorAll<HTMLElement>(".look").forEach((s) => s.classList.toggle("on", s.dataset.look === look));
}

function setLook(id: string, x: number, y: number) {
  if (id === look) return;
  const swap = () => {
    look = id;
    try { localStorage.setItem("vicity.look", id); } catch { /* not kept: the next start is Sunset */ }
    paintLook();
  };
  if (reduced || !("startViewTransition" in document)) return swap();
  // The new look spreads in a circle from the swatch.
  const t = document.startViewTransition(swap);
  t.ready.then(() => {
    const r = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
    document.documentElement.animate(
      { clipPath: [`circle(0px at ${x}px ${y}px)`, `circle(${r}px at ${x}px ${y}px)`] },
      { duration: 800, easing: "cubic-bezier(0.22, 1, 0.36, 1)", pseudoElement: "::view-transition-new(root)" },
    );
  }).catch(() => {});
}

// ---- what a pick means on this PC ---------------------------------------------

function profileNow(): string {
  return values.Profile === "Auto" ? boot.auto.profile : values.Profile;
}
function upscalerNow(): string {
  const u = values.Upscaler;
  if (u === "Profile") return boot.hardware.rtx ? "DLSS" : "FSR";
  if (u === "DLSS" && !boot.hardware.rtx) return "FSR";
  return u;
}
function qualityNow(): string {
  const q = values.UpscaleQuality;
  if (q !== "Profile") return q;
  const p = profileNow();
  return p === "Low end" ? "Performance" : p === "Ultra" ? "Ultra Quality" : "Quality";
}
function shown(key: string, v: string): string {
  if (v !== "Profile") return v;
  if (key === "Upscaler") return `Profile \u00b7 ${upscalerNow()}`;
  if (key === "UpscaleQuality") return `Profile \u00b7 ${qualityNow()}`;
  if (key === "FrameRate") return "Profile \u00b7 60";
  return v;
}


// ---- recommended for this PC ----------------------------------------------------

/** The recommendation card was asked for again after it was hidden (this session). */
let recOpen = false;
const same = (a: string, b: string) => unstar(a).toLowerCase() === b.toLowerCase();
/** The recommended picks that differ from what is set now. */
function recDiff(): Pick[] {
  return boot.recommend.picks.filter((p) => !same(values[p.key] ?? DEFAULTS[p.key] ?? "", p.value));
}
/** Hidden once taken or hidden for this PC (`RecommendSeen`), until asked for again. */
const recHidden = () => values.RecommendSeen === boot.recommend.signature && !recOpen;

function recCard(i: number): string {
  if (!recDiff().length || recHidden()) return "";
  const r = boot.recommend;
  const rows = r.picks.map((p) => {
    const cur = values[p.key] ?? DEFAULTS[p.key] ?? "";
    const label = labelOf(p.key);
    const now = same(cur, p.value) ? `<em>${esc(p.value)}, as set</em>` : `${esc(shown(p.key, unstar(cur)))} → <b>${esc(p.value)}</b>`;
    return `<div class="rec-row ${same(cur, p.value) ? "kept" : ""}"><span class="rk">${esc(label)}</span><span class="rv">${now}</span><small>${esc(p.why)}</small></div>`;
  }).join("");
  const notes = r.notes.map((n) => `<p class="rec-note">${esc(n)}</p>`).join("");
  return `<section class="card reveal" style="--i:${i}">
    <div class="ch"><div><h2>Recommended for this PC</h2><p class="desc">From its graphics memory, RAM, processor and card. Nothing changes unless you take it. Taken, these rows are set as shown and a profile card no longer changes them; each stays yours to change.</p></div></div>
    <div class="rec">${rows}</div>${notes}
    <div class="btns"><button class="btn acc" data-rec="apply">Use these</button><button class="btn" data-rec="hide">Hide</button></div>
  </section>`;
}

function recAct(what: string) {
  const r = boot.recommend;
  if (what === "apply") {
    const diff = recDiff();
    for (const p of diff) set(p.key, p.value);
    toast(`${diff.length} recommended setting${diff.length === 1 ? "" : "s"} taken`);
  }
  if (what === "show") {
    recOpen = true;
  } else {
    recOpen = false;
    set("RecommendSeen", r.signature);
  }
  render();
}

// ---- controls -----------------------------------------------------------------

const CHEVRON = '<svg viewBox="0 0 24 24"><path d="M6 9l6 6 6-6" stroke-linecap="round" stroke-linejoin="round"/></svg>';
const INFO = '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 7.6v.1"/></svg>';

function optLabel(s: Setting, c: string): string {
  const v = c === "Profile" ? shown(s.key, c) : s.show ? s.show(c) : c;
  return s.best === c ? STAR + v : v;
}

function control(s: Setting): string {
  const v = values[s.key] ?? "";
  const cur = unstar(v);
  if (s.text) return `<input class="text" data-key="${s.key}" value="${esc(v)}" placeholder="KEY=value; KEY=value" spellcheck="false">`;
  const choices = s.choices ?? [];
  if (s.slider) {
    const i = Math.max(0, choices.indexOf(cur));
    const p = (i / (choices.length - 1)) * 100;
    return `<div class="slider"><input type="range" data-key="${s.key}" min="0" max="${choices.length - 1}" value="${i}" style="--p:${p}%"><span class="sv">${esc(optLabel(s, choices[i]))}</span></div>`;
  }
  const short = choices.length <= 4 && choices.every((c) => c.length <= 12);
  if (short) {
    return `<div class="seg" data-key="${s.key}" style="--n:${choices.length};--i:${choices.indexOf(cur)}"><span class="thumb"></span>${choices
      .map((c) => `<button class="${c === cur ? "on" : ""}" data-v="${esc(c)}">${esc(s.best === c ? STAR + c : c)}</button>`)
      .join("")}</div>`;
  }
  const text = optLabel(s, cur);
  const dot = text.indexOf(" · ");
  const label = dot > 0 ? `${esc(text.slice(0, dot))} <em>${esc(text.slice(dot + 1))}</em>` : esc(text);
  const open = menu?.key === s.key;
  return `<button class="dd ${open ? "open" : ""}" data-dd="${s.key}" aria-haspopup="listbox" ${open ? 'aria-expanded="true"' : ""}><span class="v">${label}</span>${CHEVRON}</button>`;
}

/** A setting: its name (pointing at it explains it), whether it differs from the default, and its control. */
function row(s: Setting): string {
  const changed = (values[s.key] ?? "") !== (DEFAULTS[s.key] ?? "");
  return `<div class="row">
    <div class="rl" data-tip="${s.key}"><span class="lbl">${esc(labelOf(s.key))}</span><button class="info" aria-label="${esc(t("row.what", { name: labelOf(s.key) }))}">${INFO}</button><span class="ch-dot ${changed ? "on" : ""}"></span></div>
    <div class="rc">${control(s)}</div>
  </div>`;
}

// ---- dropdown menu ----------------------------------------------------------------

let menu: { key: string; btn: HTMLElement; el: HTMLElement; act: number } | null = null;

function openMenu(btn: HTMLElement) {
  const key = btn.dataset.dd!;
  if (menu?.key === key) return closeMenu();
  closeMenu();
  hideTip(true);
  const s = findSetting(key)!;
  const cur = unstar(values[key] ?? "");
  const choices = s.choices ?? [];
  const el = document.createElement("div");
  el.className = "menu";
  el.setAttribute("role", "listbox");
  el.innerHTML = choices
    .map((c, i) => `<button class="opt ${c === cur ? "on" : ""}" data-v="${esc(c)}" role="option" style="--i:${i}" tabindex="-1"><span>${esc(optLabel(s, c))}</span>${ICON_OK}</button>`)
    .join("");
  $("#layer").appendChild(el);
  // Below the button, or above it when there is more room there.
  const r = btn.getBoundingClientRect();
  el.style.minWidth = `${r.width}px`;
  const below = innerHeight - r.bottom - 14;
  const above = r.top - 14;
  const up = el.offsetHeight > below && above > below;
  el.style.maxHeight = `${Math.min(320, Math.max(140, up ? above : below))}px`;
  const left = Math.max(12, Math.min(r.right - el.offsetWidth, innerWidth - el.offsetWidth - 12));
  el.style.left = `${left}px`;
  el.style.setProperty("--ox", `${r.left + r.width / 2 - left}px`);
  if (up) { el.style.top = `${r.top - 6 - el.offsetHeight}px`; el.style.setProperty("--oy", "100%"); }
  else el.style.top = `${r.bottom + 6}px`;
  btn.classList.add("open");
  btn.setAttribute("aria-expanded", "true");
  menu = { key, btn, el, act: -1 };
  mark(Math.max(0, choices.indexOf(cur)), true);
  el.onclick = (e) => {
    const o = (e.target as Element).closest<HTMLElement>(".opt");
    if (o) pick(o.dataset.v!);
  };
  el.onpointermove = (e) => {
    const o = (e.target as Element).closest<HTMLElement>(".opt");
    if (o) mark([...el.children].indexOf(o));
  };
}

function mark(i: number, center = false) {
  if (!menu) return;
  const opts = menu.el.children;
  if (!opts.length) return;
  i = Math.max(0, Math.min(opts.length - 1, i));
  opts[menu.act]?.classList.remove("act");
  opts[i].classList.add("act");
  menu.act = i;
  const o = opts[i] as HTMLElement;
  if (center) menu.el.scrollTop = o.offsetTop - menu.el.clientHeight / 2 + o.offsetHeight / 2;
  else o.scrollIntoView({ block: "nearest" });
}

function pick(v: string) {
  if (!menu) return;
  const key = menu.key;
  closeMenu();
  set(key, v);
  render();
}

function closeMenu() {
  if (!menu) return;
  const { el, btn } = menu;
  menu = null;
  btn.classList.remove("open");
  btn.removeAttribute("aria-expanded");
  el.classList.add("closing");
  el.style.pointerEvents = "none";
  setTimeout(() => el.remove(), 170);
}

/** Keys while a menu is open; true when the menu took the key (others, like F5, go on as usual). */
function menuKey(e: KeyboardEvent): boolean {
  if (!menu) return false;
  const n = menu.el.children.length;
  const k = e.key;
  if (k === "Tab") { closeMenu(); return false; }
  if (k === "Escape") { const b = menu.btn; closeMenu(); b.focus(); }
  else if (k === "ArrowDown") mark(menu.act + 1);
  else if (k === "ArrowUp") mark(menu.act - 1);
  else if (k === "Home") mark(0);
  else if (k === "End") mark(n - 1);
  else if (k === "PageDown") mark(menu.act + 8);
  else if (k === "PageUp") mark(menu.act - 8);
  else if (k === "Enter" || k === " ") pick((menu.el.children[menu.act] as HTMLElement).dataset.v!);
  else return false;
  e.preventDefault();
  return true;
}


// ---- explanations: a tooltip next to the setting, so nothing on the page moves ------

let tip: { el: HTMLElement; for: Element } | null = null;
let tipTimer = 0;

const para = (text: string) => text.split("\n").filter((l) => l.trim()).map((l) => `<p>${esc(l)}</p>`).join("");

/** Title and HTML body of an explanation: a setting key, or one of the launcher's own (@...). */
function tipContent(id: string): [string, string] | null {
  if (id === "@auto") return ["Auto", `<p>Picks the profile for this PC:</p><ul>${boot.auto.why.map((w) => `<li>${esc(w)}</li>`).join("")}</ul>`];
  if (id === "@play") return ["Play", para("Prepares the game with these settings and starts it.\nF5 starts it from anywhere in the launcher.")];
  if (id === "@cache") return ["Shader cache", para("The game's shaders, compiled for your graphics card and shared by every install. The first start lists and compiles them; later starts are quick.\n\nCompile: builds every shader the game has met now, on every CPU core, so the game starts smooth after an update or a new driver.\nRebuild: sets the compiled shaders aside and builds them all again, for a broken picture or a crash while loading. Both need the game closed.")];
  if (id === "@fullcheck") return ["Full check", para(`Compares every file of the game folder with the known files of the game version ViCity is made for (${gcheck?.build ?? ""}), byte for byte: a few minutes for the whole game. Each start already checks that every file is there with the right size and checks the executable and the small files.

Files not changed since they were last checked are not read again. Nothing is uploaded and nothing in the game folder is changed.`)];
  const s = findSetting(id);
  return s ? [labelOf(s.key), para(helpOf(s.key))] : null;
}

function showTip(t: HTMLElement) {
  hideTip(true);
  const c = tipContent(t.dataset.tip!);
  if (!c) return;
  const el = document.createElement("div");
  el.className = "tip";
  el.setAttribute("role", "tooltip");
  el.innerHTML = `<div class="tt">${esc(c[0])}</div>${c[1]}`;
  // Long explanations get a wider box rather than a tall one.
  el.style.setProperty("--tw", (el.textContent ?? "").length > 380 ? "440px" : "340px");
  $("#layer").appendChild(el);
  const r = (t.querySelector(".info") ?? t).getBoundingClientRect();
  const w = el.offsetWidth;
  const h = el.offsetHeight;
  const left = Math.max(12, Math.min(r.left - 12, innerWidth - w - 12));
  const below = innerHeight - r.bottom - 16;
  const above = r.top - 16;
  let top: number;
  if (h <= below || below >= above) top = Math.min(r.bottom + 8, innerHeight - h - 12);
  else { top = Math.max(12, r.top - 8 - h); el.style.setProperty("--oy", "100%"); }
  el.style.left = `${left}px`;
  el.style.top = `${Math.max(12, top)}px`;
  el.style.setProperty("--ox", `${r.left + r.width / 2 - left}px`);
  tip = { el, for: t };
}

function hideTip(now = false) {
  clearTimeout(tipTimer);
  if (!tip) return;
  const { el } = tip;
  tip = null;
  if (now) return el.remove();
  el.classList.add("closing");
  setTimeout(() => el.remove(), 130);
}

function tipOver(e: PointerEvent) {
  const t = (e.target as Element).closest?.<HTMLElement>("[data-tip]") ?? null;
  if (tip && t === tip.for) return clearTimeout(tipTimer);
  clearTimeout(tipTimer);
  if (!t) {
    if (tip) tipTimer = window.setTimeout(() => hideTip(), 80);
    return;
  }
  if (menu) return;
  // A short rest first (passing over a row says nothing); moving on from one tip to the next is quick.
  tipTimer = window.setTimeout(() => showTip(t), tip ? 80 : 420);
}

// ---- pages ----------------------------------------------------------------------

function gb(bytes: number) {
  return bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.round(bytes / 1e6)} MB`;
}

/** A headline whose words rise into place; the last word carries the gradient. */
function words(text: string): string {
  const w = text.split(" ");
  return `<span data-k="${esc(text)}">${w
    .map((x, i) => `<span class="w"><span class="wi ${i === w.length - 1 ? "grad" : ""}" style="--i:${i}">${esc(x)}</span></span>`)
    .join(" ")}</span>`;
}

/** A small night city along the hero's foot: two rows of blocks, three palms and lit windows. */
const SKYLINE = (() => {
  let seed = 20261210;
  const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  const f = (n: number) => n.toFixed(1);
  let back = "";
  let front = "";
  const lit = ["", "", ""];
  for (let x = -10; x < 1210; ) {
    const w = 22 + rnd() * 40;
    const h = 30 + rnd() * 52;
    back += `<rect x="${f(x)}" y="${f(120 - h)}" width="${f(w)}" height="${f(h)}"/>`;
    if (rnd() < 0.2) back += `<rect x="${f(x + w / 2 - 1)}" y="${f(120 - h - 14)}" width="2" height="14"/>`;
    x += w + rnd() * 6;
  }
  for (let x = -6; x < 1210; ) {
    const w = 16 + rnd() * 34;
    const h = 12 + rnd() * 34;
    front += `<rect x="${f(x)}" y="${f(120 - h)}" width="${f(w)}" height="${f(h)}"/>`;
    for (let wy = 120 - h + 5; wy < 116; wy += 6)
      for (let wx = x + 4; wx < x + w - 4; wx += 5)
        if (rnd() < 0.16) lit[Math.floor(rnd() * 3)] += `<rect x="${f(wx)}" y="${f(wy)}" width="2" height="2.4"/>`;
    x += w + rnd() * 3;
  }
  const palm = (x: number, h: number) => {
    const tx = x + 7;
    const ty = 120 - h;
    const fronds = [[-24, 8], [-16, 15], [-6, -6], [10, -5], [18, 14], [26, 7]]
      .map(([dx, dy]) => `<path d="M${tx} ${ty} q${dx / 2} ${-8 + dy / 3} ${dx} ${dy}"/>`)
      .join("");
    return `<path d="M${x} 120 q4 ${-h / 2} ${tx - x} ${-h}" stroke-width="3.2"/>${fronds}`;
  };
  const svg = (cls: string, body: string) => `<svg class="${cls}" viewBox="0 0 1200 120" preserveAspectRatio="xMidYMax slice" aria-hidden="true">${body}</svg>`;
  // The lit windows are three layers of their own that fade as wholes (cheap to animate).
  return (
    svg("skyline", `<g class="b2">${back}</g><g class="b">${front}</g><g class="palms" fill="none" stroke-width="2.6" stroke-linecap="round">${palm(60, 84)}${palm(106, 66)}${palm(1080, 76)}</g>`) +
    lit.map((l, i) => svg(`lights l${i + 1}`, l)).join("")
  );
})();

const ICON_PLAY = '<svg viewBox="0 0 24 24"><path d="M7 4.5v15a1 1 0 0 0 1.5.86l12.4-7.5a1 1 0 0 0 0-1.72L8.5 3.64A1 1 0 0 0 7 4.5z"/></svg>';
const ICON_FOLDER = '<svg viewBox="0 0 24 24"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>';
const ICON_RESTART = '<svg viewBox="0 0 24 24"><path d="M3 12a9 9 0 1 0 3-6.7"/><path d="M3 3v5h5"/></svg>';
const ICON_CHAT = '<svg viewBox="0 0 24 24"><path d="M21 12a8 8 0 0 1-11.6 7.1L4 20.5l1.4-4.9A8 8 0 1 1 21 12z"/><path d="M8.5 11h.01M12 11h.01M15.5 11h.01"/></svg>';
const ICON_SAVE = '<svg viewBox="0 0 24 24"><path d="M12 4v11M7.5 10.5L12 15l4.5-4.5"/><path d="M4 16v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-2"/></svg>';
const ICON_KEY = '<svg viewBox="0 0 24 24"><circle cx="8" cy="15" r="4"/><path d="M11 12l8.5-8.5M16 7l2.5 2.5M18.5 4.5L21 7"/></svg>';
const ICON_CRASH = '<svg viewBox="0 0 24 24"><path d="M10.3 4.2L2.6 17.5A2 2 0 0 0 4.3 20.5h15.4a2 2 0 0 0 1.7-3L13.7 4.2a2 2 0 0 0-3.4 0z"/><path d="M12 9.5v4M12 17h.01"/></svg>';
const ICON_BOLT = '<svg viewBox="0 0 24 24"><path d="M13 3L5 13.5h6L10 21l8-10.5h-6z"/></svg>';
const ICON_STOP = '<svg viewBox="0 0 24 24"><rect x="6.5" y="6.5" width="11" height="11" rx="2"/></svg>';
const ICON_OPEN = '<svg viewBox="0 0 24 24"><path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>';
const ICON_PEOPLE = '<svg viewBox="0 0 24 24"><circle cx="9" cy="8" r="3.5"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0"/><path d="M16 4.6a3.5 3.5 0 0 1 0 6.8M18.5 14.2a6.5 6.5 0 0 1 3 5.8"/></svg>';
const ICON_HEART = '<svg viewBox="0 0 24 24"><path d="M12 20s-7.5-4.6-9.2-9.4C1.6 7.2 3.8 4 7.2 4c2 0 3.6 1.1 4.8 2.9C13.2 5.1 14.8 4 16.8 4c3.4 0 5.6 3.2 4.4 6.6C19.5 15.4 12 20 12 20z"/></svg>';

/** The upscaler as it will run, in a few words. */
function upscaleLine(): string {
  const up = shown("Upscaler", values.Upscaler).replace("Profile · ", "");
  return up === "Off" ? "No upscaling" : `${up} ${qualityNow()}`;
}

const num = (n: number) => n.toLocaleString("en-US");
/** The compile's share done, 0 to 100. */
const compPct = () => (compiling && compiling.total ? Math.min(100, Math.floor((compiling.done / compiling.total) * 100)) : 0);
/** How long the compile still takes, from its pace so far. */
function compLeft(): string {
  const c = compiling;
  if (!c || !c.total || c.done <= 0 || c.secs < 6) return "estimating";
  const left = ((c.total - c.done) * c.secs) / c.done;
  if (left < 60) return "< 1 min left";
  const m = Math.round(left / 60);
  return m < 60 ? `${m} min left` : `${Math.floor(m / 60)} h ${m % 60} min left`;
}
function minutes(secs: number): string {
  return secs < 60 ? `${secs} s` : `${Math.round(secs / 60)} min`;
}

/** Above Play: the community's buttons (each opens one fixed page in the browser, see `pcsetup::link_target`) and this
 * build's version with a way to the update check. A short window shows them in one row. */
function side(): string {
  const link = (id: string, icon: string, head: string, line: string, where: string) =>
    `<button class="clink ${id}" data-link="${id}" title="${where} in your browser" aria-label="${head}: ${line}"><span class="ico">${icon}</span><span class="t"><b>${head}</b><small>${line}</small></span></button>`;
  const v = boot.version || "unknown";
  return `<div class="side">
    <div class="clinks">${link("fluxer", ICON_PEOPLE, "Join Fluxer", "ViCity community", "Opens Fluxer")}${boot.support ? link("support", ICON_HEART, "Support ViCity", "Donate with PayPal", "Opens PayPal") : ""}</div>
    <div class="ver"><span title="Build ${esc(v)}">${esc(v)}</span><button data-rail-upd title="Check updates (Tools)" aria-label="Check updates" ${updChecking || updStep ? "disabled" : ""}>${ICON_RESTART}<span>Check updates</span></button></div>
  </div>`;
}

/** The rail's Check updates: the update check of Tools › Updates, shown there. */
function railCheck() {
  go("tools");
  $("#main").scrollTo({ top: 0, behavior: "smooth" });
  checkUpdates();
}

/** Play, at the foot of the rail on every page: one line on what happens, and the button. */
function launch(): string {
  const busy = preparing || (launching && !asking);
  const needDir = boot.rootOk && !boot.title;
  let tone: string;
  let line: string;
  let btn: string;
  if (!boot.rootOk) {
    [tone, line] = ["bad", "Install not found"];
    btn = `<button class="play quiet" id="play" disabled><span class="halo"></span><span class="fill"></span><span class="in">${ICON_PLAY}<span>PLAY</span></span></button>`;
  } else if (needDir) {
    [tone, line] = ["warn", "Pick your game folder first"];
    btn = `<button class="play icon-line" id="play" data-pick><span class="halo"></span><span class="fill"></span><span class="in">${ICON_FOLDER}<span>PICK FOLDER</span></span></button>`;
  } else if (compiling) {
    const pct = compPct();
    [tone, line] = ["busy", compiling.say ? `${compiling.say}…` : compiling.total ? `Shaders ${pct}% · ${compLeft()}` : "Compiling shaders…"];
    btn = `<button class="play quiet busy" id="play" disabled><span class="halo"></span><span class="fill"></span><span class="in"><span class="spinner"></span><span>COMPILING</span></span><span class="bar-prog${compiling.total ? " det" : ""}" style="--p:${(pct / 100).toFixed(3)}"></span></button>`;
  } else if (busy) {
    [tone, line] = ["busy", progress ? `${progress}…` : "Preparing…"];
    btn = `<button class="play quiet busy" id="play" disabled><span class="halo"></span><span class="fill"></span><span class="in"><span class="spinner"></span><span>PREPARING</span></span><span class="bar-prog"></span></button>`;
  } else if (running) {
    [tone, line] = ["", "Game running"];
    btn = `<button class="play quiet restart icon-line" id="play" title="End the game and start it again"><span class="halo"></span><span class="fill"></span><span class="in">${ICON_RESTART}<span>RESTART</span></span></button>`;
  } else {
    [tone, line] = ["calm", `${profileNow()} · ${upscaleLine()}`];
    btn = `<button class="play" id="play" data-tip="@play"><span class="halo"></span><span class="fill"></span><span class="in">${ICON_PLAY}<span>PLAY</span></span></button>`;
  }
  return `<div class="launch">${side()}<div class="cap" title="${esc(line)}"><span class="dot ${tone}"></span><span>${esc(line)}</span></div>${btn}</div>`;
}

function hero(): string {
  const busy = preparing || (launching && !asking);
  const [headline, lede] = !boot.rootOk
    ? ["Install not found", boot.rootProblem ?? ""]
    : !boot.title
      ? ["Find your game", "Pick the folder with the game's .exe; ViCity remembers it."]
      : compiling
        ? [compiling.fresh ? "Rebuilding shaders" : "Compiling shaders", "Built now, so play starts smooth. Stop any time; what is done is kept."]
        : busy
        ? ["Getting ready", "Settings, mods and downloads; then the game starts."]
        : running
          ? ["Game on", "Restart ends it and starts it again with these settings."]
          : ["Ready to play", [`${profileNow()} profile`, upscaleLine(), values.FrameGen !== "Off" ? `${values.FrameGen} frame generation` : ""].filter(Boolean).join(" · ")];
  return `
  <section class="hero reveal" style="--i:0">
    <div class="stars"></div><div class="sun-glow"></div><div class="floor"></div><div class="sun"></div>${SKYLINE}
    <h1 class="display">${words(headline)}</h1>
    <p class="lede" data-k="${esc(lede)}">${esc(lede)}</p>
  </section>`;
}

const LEVEL: Record<string, number> = { "Low end": 2, "High end": 3, Ultra: 4 };
/** A profile's name in the picked language (the value saved stays "Low end", "High end", "Ultra"). */
const profileName = (key: string) => {
  const p = PROFILES.find((x) => x.key === key);
  return p ? t(`profile.${p.id}.name`) : key;
};

function playPage(): string {
  const hw = boot.hardware;
  const pi = PROFILES.findIndex((p) => p.key === values.Profile);
  const profiles = PROFILES.map((p) => {
    const lv = LEVEL[p.key === "Auto" ? boot.auto.profile : p.key] ?? 2;
    const line = p.key === "Auto" ? t("profile.auto.line", { profile: profileName(boot.auto.profile) }) : t(`profile.${p.id}.line`);
    return `<button class="pcard ${values.Profile === p.key ? "on" : ""}" data-profile="${p.key}" ${p.key === "Auto" ? 'data-tip="@auto"' : ""}>
      <span class="bars">${[1, 2, 3, 4].map((n) => `<i class="${n <= lv ? "f" : ""}"></i>`).join("")}</span>
      <b>${esc((p.key === "Ultra" ? STAR : "") + profileName(p.key))}</b><small>${esc(line)}</small></button>`;
  }).join("");
  const quick = QUICK.map((k) => findSetting(k)).filter((s): s is Setting => !!s).map(row).join("");
  const pct = compiling ? compPct() : cache ? (cache.hasPipelines ? 100 : Math.min(95, Math.round((cache.bytes / 2.2e9) * 100))) : 0;
  const cacheLine = compiling
    ? compiling.say ? `${compiling.say}…` : compiling.total ? `${num(compiling.done)} of ${num(compiling.total)} · ${compLeft()}` : "Starting…"
    : cache ? `${gb(cache.bytes)} · ${cache.hasPipelines ? "ready to compile" : "builds at the first start"}` : "Looking…";
  // Only with the game closed, and once a run has listed the game's shaders.
  const canCompile = ready() && !running && !starting() && !!cache?.hasPipelines;
  const cacheBtns = compiling
    ? `<button class="btn" data-stop-compile ${compiling.say === "Stopping" ? "disabled" : ""}>${ICON_STOP}Stop</button>`
    : `<button class="btn" data-compile="0" ${canCompile ? "" : "disabled"}>${ICON_BOLT}Compile</button><button class="btn" data-compile="1" ${canCompile ? "" : "disabled"}>${ICON_RESTART}Rebuild</button>`;
  const dir = values.GameDir;
  const folder = dir ? (dir.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? dir) : "";
  const gpu = hw.gpu ? `your ${hw.gpu}` : "this PC";
  return `${hero()}
  <section class="card reveal" style="--i:1">
    <div class="ch"><div><h2>Profile</h2><p class="desc">The base for every setting. Auto picks <b>${esc(boot.auto.profile)}</b> for ${esc(gpu)}.</p></div>${recHidden() && recDiff().length ? `<button class="btn" data-rec="show">Recommended</button>` : ""}</div>
    <div class="pcards"><span class="hl" style="--i:${pi}"></span>${profiles}</div>
    ${slotsRow()}
  </section>
  ${recCard(1)}
  <section class="grid">
    <div class="card s7 reveal" style="--i:2">
      <div class="ch"><div><h2>Quick settings</h2><p class="desc">The rest is under Graphics, Detail and System.</p></div></div>
      <div class="rows">${quick}</div>
    </div>
    <div class="stack s5">
      <div class="card game reveal" style="--i:3">
        <div class="ch"><h2>Game</h2></div>
        ${dir
          ? `<div class="name" title="${esc(dir)}">${esc(folder)}</div><div class="path" title="${esc(dir)}">‎${esc(dir)}‎</div>`
          : `<div class="name">No folder yet</div><div class="path">The folder with the game's .exe</div>`}
        <div class="btns">
          <button class="btn ${boot.title ? "" : "acc"}" data-pick>${ICON_FOLDER}${boot.title ? "Change" : "Pick folder"}</button>
          ${dir ? `<button class="btn" data-open="game">${ICON_OPEN}Open</button>` : ""}
          ${fullCheck
            ? `<button class="btn" data-files="stop" ${fullStopping ? "disabled" : ""}>${ICON_STOP}Stop</button>`
            : dir && gcheck?.build ? `<button class="btn" data-files="full" ${running || starting() ? "disabled" : ""} data-tip="@fullcheck">${ICON_SHIELD}Full check</button>` : ""}
        </div>
        ${dir ? filesLine() : ""}
      </div>
      <div class="card reveal" style="--i:4">
        <div class="cache">
          <svg class="ring" viewBox="0 0 52 52"><defs><linearGradient id="ringgrad" x1="0" y1="0" x2="1" y2="1"><stop offset="0" style="stop-color:var(--a1)"/><stop offset="1" style="stop-color:var(--a2)"/></linearGradient></defs>
            <circle class="bg" cx="26" cy="26" r="22"/><circle class="fg" cx="26" cy="26" r="22" style="stroke-dashoffset:${(138.2 * (1 - pct / 100)).toFixed(1)}"/></svg>
          <div class="rl" data-tip="@cache"><div><div class="big">Shader cache</div><div class="desc">${esc(cacheLine)}</div></div></div>
        </div>
        <div class="btns">${cacheBtns}</div>
      </div>
    </div>
  </section>
  ${tuneCard(5)}`;
}

function settingsPage(id: string): string {
  const p = PAGES.find((x) => x.id === id)!;
  let i = 1;
  return `<section class="head reveal" style="--i:0"><h1>${words(t(`page.${p.id}.title`))}</h1><p>${esc(t(`page.${p.id}.sub`))}</p></section>
  ${p.groups
    .map((g) => {
      const rows = g.rows.filter((r) => !r.when || r.when(ctx()));
      return rows.length ? `<section class="card reveal" style="--i:${i++}"><div class="ch"><h2>${esc(t(`group.${g.id}`))}</h2></div><div class="rows">${rows.map(row).join("")}</div></section>` : "";
    })
    .join("")}
  <div class="pagefoot reveal" style="--i:${i}">${id === "system" ? `<button class="btn" data-act="switches">${svg(ICON_SLIDERS)}Switches guide</button><button class="btn" data-act="controls">${svg(ICON_PAD)}Controls guide</button>` : ""}<button class="btn" id="reset-page">${ICON_RESTART}Reset this page</button></div>`;
}

const TOOLS: { title: string; text: string; act: string; icon: string }[] = [
  { title: "Send feedback", text: "Write to the developers: a problem, a wish, what works well. Logs can go with it.", act: "feedback", icon: ICON_CHAT.replace(/^<svg[^>]*>|<\/svg>$/g, "") },
  { title: "Save logs", text: "The newest logs and settings in one zip on your desktop, for a bug report.", act: "savelogs", icon: ICON_SAVE.replace(/^<svg[^>]*>|<\/svg>$/g, "") },
  { title: "Tester key", text: "Only for testers who got a key from the developers: more reports, each in full.", act: "tester", icon: ICON_KEY.replace(/^<svg[^>]*>|<\/svg>$/g, "") },
  { title: "Logs", text: "Every run writes a log and the settings it used. Attach them to a bug report.", act: "open:logs", icon: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M9 13h6M9 17h4"/>' },
  { title: "Mods", text: "The mods the game loads: turn them on and off, add or remove them.", act: "go:mods", icon: '<path d="M10 3h4v3a2 2 0 1 0 4 0V3h3v7h-3a2 2 0 1 0 0 4h3v7h-7v-3a2 2 0 1 0-4 0v3H3v-7h3a2 2 0 1 0 0-4H3V3z"/>' },
  { title: "Saves", text: "Your saves, their backups, import and export.", act: "go:saves", icon: '<path d="M5 3h11l3 3v13a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M7 3v5h8V3M7 21v-7h10v7"/>' },
  { title: "Shader cache", text: "Compiled shaders, shared by every install.", act: "open:cache", icon: '<path d="M12 3l9 5-9 5-9-5z"/><path d="M3 13l9 5 9-5"/>' },
  { title: "Install folder", text: "Where ViCity, jaxe.ps1 and bin live.", act: "open:install", icon: ICON_FOLDER.replace(/^<svg[^>]*>|<\/svg>$/g, "") },
  { title: "Copy launch info", text: "Your PC and the settings Play passes to the game, on the clipboard: paste it into a bug report or a forum post.", act: "launchinfo", icon: '<path d="M9 9h10a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1V10a1 1 0 0 1 1-1z"/><path d="M5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1"/>' },
  { title: "Switches guide", text: "Every Advanced switch: what it does, its stock value and the one Play passes now. Adds one in a click.", act: "switches", icon: '<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>' },
  { title: "Controls guide", text: "The keyboard and mouse controls, the jaxe hotkeys and this launcher's keys.", act: "controls", icon: '<rect x="2.5" y="7" width="19" height="11" rx="5.5"/><path d="M7 10.5v4M5 12.5h4M15.5 11.5h.01M17.5 13.5h.01"/>' },
  { title: "Changelog", text: "What changed: the official release notes, and what this launcher does.", act: "changelog", icon: '<path d="M5 4h11a2 2 0 0 1 2 2v13a1 1 0 0 0 2 0V9"/><path d="M5 4a1 1 0 0 0-1 1v13a2 2 0 0 0 2 2h14"/><path d="M8 8h6M8 12h6M8 16h4"/>' },
  { title: "VISE scripts", text: "The mod menu's script folder (bin\\scripts): put .luau scripts here.", act: "open:scripts", icon: '<path d="M8 7l-5 5 5 5M16 7l5 5-5 5M13.5 5l-3 14"/>' },
];
/** AMD Fluid Motion Frames: only with an AMD card (the classic launcher's "Fluid Motion" note). */
const AMD_TOOL = { title: "AMD Fluid Motion Frames", text: "Optional extra frames from the driver, on top of the game's own. Turn on AFMF in AMD Software › Gaming › Graphics; it works with the game in exclusive full screen. Opens AMD Software.", act: "amd", icon: '<rect x="3" y="6" width="12" height="12" rx="2"/><path d="M18 8v8M21 9.5v5"/>' };
const ARROW = '<svg viewBox="0 0 24 24"><path d="M7 17L17 7M8 7h9v9"/></svg>';

const ICON_DOWN = '<svg viewBox="0 0 24 24"><path d="M12 4v11M7.5 10.5L12 15l4.5-4.5"/><path d="M5 20h14"/></svg>';

const mb = (bytes: number) => `${Math.max(1, Math.round(bytes / 1e6))} MB`;

function updatesCard(i: number): string {
  const have = boot.version || "unknown";
  const busy = !!updStep;
  const line = updStep
    ? `<span class="dot busy"></span>${esc(updStep.say)}${updStep.total && updStep.done && updStep.done < updStep.total ? ` · ${mb(updStep.done)} of ${mb(updStep.total)}` : ""}…`
    : updChecking
      ? `<span class="spinner"></span>Looking for a newer version…`
      : updErr
        ? `<span class="dot warn calm"></span>${esc(updErr)}`
        : upd?.newer
          ? `<span class="dot"></span>ViCity ${esc(upd.latest)} is out. You have ${esc(have)}.`
          : upd
            ? `<span class="dot calm"></span>You have the newest version (${esc(have)}).`
            : `Installed: ${esc(have)}.`;
  const pct = updStep && updStep.total ? Math.min(100, (updStep.done / updStep.total) * 100) : 0;
  const news = upd?.newer
    ? `<div class="bg-h"><b>${esc(upd.name || upd.latest)}</b><span>${esc([upd.published, mb(upd.size)].filter(Boolean).join(" · "))}</span></div>
      <div class="notes">${upd.notes.trim() ? para(upd.notes) : "<p>This release has no notes.</p>"}</div>
      ${upd.checksum ? "" : `<p class="desc warnline">This release publishes no checksum (SHA256SUMS.txt), so it is not installed from here: download it from its page.</p>`}
      <div class="btns">
        <button class="btn acc" data-upd="install" ${busy || !upd.checksum || running || starting() || !!compiling ? "disabled" : ""}>${ICON_DOWN}Install ${esc(upd.latest)}</button>
        <button class="btn" data-upd="page">${ICON_OPEN}Release page</button>
      </div>
      ${busy ? `<div class="track upd-track"><i style="--p:${pct.toFixed(1)}%"></i></div>` : ""}`
    : "";
  const retry = kept?.state === "rolling-back";
  const back = kept && (kept.state === "started" || retry)
    ? `<div class="kept"><p class="desc">${retry
        ? `Going back to ${esc(kept.from || "the previous version")} did not finish: close every program that uses the install's files and try again.`
        : `The previous version${kept.from ? ` (${esc(kept.from)})` : ""} is kept until the game is started with ${esc(kept.to || "the new one")}.`}</p>
      <button class="btn sm" data-upd="back" ${busy || running || starting() || !!compiling ? "disabled" : ""}>${ICON_BACK}${retry ? "Try again" : "Go back to it"}</button></div>`
    : "";
  return `<section class="card upd reveal" style="--i:${i}">
    <div class="ch"><div><h2>Updates</h2><p class="desc">New versions from the project's releases on GitHub. The launcher looks once when it starts; nothing is downloaded until you press Install, and only a download whose SHA-256 matches the one published with the release is installed.</p></div>
      <button class="btn sm" data-upd="check" ${updChecking || busy ? "disabled" : ""}>${ICON_RESTART}Check now</button></div>
    <div class="snote first">${line}</div>
    ${news}${back}
  </section>`;
}

function toolsPage(): string {
  const tiles = boot.hardware.vendor === "AMD" ? [...TOOLS, AMD_TOOL] : TOOLS;
  return `<section class="head reveal" style="--i:0"><h1>${words("Tools")}</h1><p>Updates, settings and downloads, feedback and logs, guides, this launcher's look and its folders.</p></section>
  ${updatesCard(1)}
  ${settingsCard(2)}
  ${cacheCard(2)}
  ${boot.rootOk ? downloadsCard(2) : ""}
  <section class="card reveal" style="--i:2">
    <div class="ch"><div><h2>Look</h2><p class="desc">This launcher's colours. The game's menus have their own theme under System.</p></div></div>
    <div class="looks">${LOOKS.map((l) => `<button class="look ${l.id === look ? "on" : ""}" data-look="${l.id}" style="--s1:${l.a1};--s2:${l.a2}"><i></i>${l.name}</button>`).join("")}</div>
  </section>
  <section class="tools">${tiles.map(
    (t, i) => `<button class="tool reveal" style="--i:${i + 3}" data-act="${t.act}"><span class="ico"><svg viewBox="0 0 24 24">${t.icon}</svg></span><b>${esc(t.title)}${ARROW}</b><small>${esc(t.text)}</small></button>`,
  ).join("")}</section>
  <section class="card about reveal" style="--i:${tiles.length + 3}">${logo("about")}<div style="min-width:0">
    <div class="name">ViCity</div>
    <div class="kv">
      <b>Launcher</b><span>${esc(boot.launcherVersion)}</span>
      <b>Build</b><span>${esc(boot.version || "unknown")}</span>
      <b>Install</b><span title="${esc(boot.root)}">${esc(boot.root)}</span>
      <b>Community</b><span><button class="kvlink" data-setup-link="fluxer" title="Opens Fluxer in your browser">ViCity on Fluxer</button></span>
    </div>
  </div></section>`;
}

// ---- the classic launcher's tools (see src-tauri/src/tools.rs) --------------------------------------------------

/** One filled profile slot (`profiles.json`, shared with the classic launcher). */
interface SlotInfo { num: number; saved: string; profile: string }
interface SlotLoad { values: Record<string, string>; profile: string | null; extra: string }
interface Preset { file: string; name: string; size: number }
interface OtherSaves { from: string; slots: Slot[]; storage: boolean }
interface CachePlan { from: string; to: string; bytes: number; files: number; same: boolean; existing: number }
interface Downloads { xess: boolean; anr: boolean; sixm: string }
interface SwitchValues { stock: Record<string, string>; active: Record<string, string> }

/** The four slots once read (null: not yet), and why they could not be. */
let pslots: (SlotInfo | null)[] | null = null;
let pslotsErr = "";
let downloads: Downloads | null = null;
/** The download Tools runs now ("xess", "anr" or "sixm"), "" for none. */
let fetchingWhat = "";
/** The shader cache being moved: how far, in bytes. */
let cacheMove: { done: number; total: number } | null = null;
/** A settings action running (export, import, a reset): its buttons wait. */
let settingsWork = false;

const ICON_SLIDERS = '<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>';
const ICON_PAD = '<rect x="2.5" y="7" width="19" height="11" rx="5.5"/><path d="M7 10.5v4M5 12.5h4M15.5 11.5h.01M17.5 13.5h.01"/>';
const ICON_NEWS = '<path d="M5 4h11a2 2 0 0 1 2 2v13a1 1 0 0 0 2 0V9"/><path d="M5 4a1 1 0 0 0-1 1v13a2 2 0 0 0 2 2h14"/><path d="M8 8h6M8 12h6M8 16h4"/>';
const ICON_FILE_OUT = '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M12 18v-6M9.5 14.5L12 12l2.5 2.5"/>';
const ICON_FILE_IN = '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M12 12v6M9.5 15.5L12 18l2.5-2.5"/>';
const svg = (paths: string) => `<svg viewBox="0 0 24 24">${paths}</svg>`;

/** `text` with `{0}`, `{1}`... replaced: whole sentences stay whole, for translation later. */
const fmt = (text: string, ...args: (string | number)[]) => text.replace(/\{(\d+)\}/g, (_, i) => String(args[+i] ?? ""));

/** The settings a settings file and a slot carry (every one with a list of choices). */
const choiceKeys = () => Object.keys(choiceLists());

async function loadSlots() {
  if (!boot.rootOk) return;
  try { pslots = await call<(SlotInfo | null)[]>("slots_list"); pslotsErr = ""; } catch (e) { pslots = [null, null, null, null]; pslotsErr = String(e); }
  if (page === "play") render();
}

/** `yyyy-MM-ddTHH:mm:ss` (local time) as "12 min ago" and the like. */
const slotAgo = (saved: string) => { const d = new Date(saved); return isNaN(+d) ? saved : ago(d); };

/** The profile slots under the profile cards on Home (the classic launcher's Load / Save Slot 1-4). */
function slotsRow(): string {
  if (!boot.rootOk) return "";
  const list = pslots ?? [null, null, null, null];
  const cell = (n: number) => {
    const s = list[n - 1];
    const line = s ? fmt("{0} · {1}", s.profile || "Auto", slotAgo(s.saved)) : "Empty";
    return `<div class="pslot ${s ? "on" : ""}"><span class="pl"><b>${esc(fmt("Slot {0}", n))}</b><small title="${esc(s?.saved ?? "")}">${esc(line)}</small></span>
      <span class="pb"><button class="btn sm" data-pslot="load:${n}" ${s && !settingsWork ? "" : "disabled"}>Load</button><button class="btn sm" data-pslot="save:${n}" ${settingsWork || pslotsErr ? "disabled" : ""}>Save</button></span></div>`;
  };
  return `<div class="pslots-h"><b>Profile slots</b><span>${esc(pslotsErr || "Keep a whole setup and bring it back in one click; the classic launcher shares them.")}</span></div>
    <div class="pslots">${[1, 2, 3, 4].map(cell).join("")}</div>`;
}

async function slotAct(what: string) {
  if (modalOpen || settingsWork) return;
  const [verb, n] = what.split(":");
  const num = +n;
  await flush();
  // Read again: the classic launcher may have saved a slot since the page showed them.
  await loadSlots();
  if (pslotsErr) { toast(pslotsErr, true); return; }
  const s = pslots?.[num - 1] ?? null;
  if (verb === "save") {
    if (s) {
      const r = await modal({
        icon: svg(ICON_SLIDERS),
        title: fmt("Save over Slot {0}?", num),
        body: `<p>${esc(fmt("Slot {0} keeps a setup with the {1} profile, saved {2}. Your current choices take its place.", num, s.profile || "Auto", slotAgo(s.saved)))}</p>`,
        buttons: [{ id: "cancel", label: "Cancel" }, { id: "save", label: "Save over it", kind: "acc" }],
      });
      if (r !== "save") return;
    }
    try {
      await call("slot_save", { num, keys: choiceKeys() });
      toast(fmt("Saved the current choices to Slot {0}.", num));
    } catch (e) { toast(String(e), true); }
    await loadSlots();
    return;
  }
  if (!s) return;
  const r = await modal({
    icon: svg(ICON_SLIDERS),
    title: fmt("Load Slot {0}?", num),
    body: `<p>${esc(fmt("Its choices (the {0} profile, saved {1}) replace your current ones on Home, Graphics, Detail and System, and its Advanced switches replace yours.", s.profile || "Auto", slotAgo(s.saved)))}</p>
      <p class="fine">To keep your setup now, save it to an empty slot first.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "load", label: "Load", kind: "acc" }],
    onAction: async (id, box) => {
      if (id !== "load") return;
      try {
        const l = await call<SlotLoad>("slot_load", { num, choices: choiceLists() });
        for (const [k, v] of Object.entries(l.values)) set(k, v);
        if (l.profile) set("Profile", l.profile);
        set("Extra", l.extra);
        await flush();
      } catch (e) { modalError(box, String(e)); return false; }
    },
  });
  if (r === "load") { render(); toast(fmt("Loaded Slot {0}.", num)); }
}

// -- settings: export, import, resets --

/** A setting's name as the pages show it. */

async function exportSettings() {
  if (settingsWork || modalOpen) return;
  const path = demo ? "C:\\Users\\you\\Documents\\my-settings.jaxe.ini" : await saveDialog({ title: "Export settings", defaultPath: "my-settings.jaxe.ini", filters: [{ name: "jaxe settings (*.jaxe.ini)", extensions: ["ini"] }] });
  if (typeof path !== "string") return;
  settingsWork = true;
  render();
  try {
    await flush();
    await call<number>("export_settings", { path, keys: choiceKeys() });
    toast(fmt("Settings saved to {0}.", path));
  } catch (e) { toast(String(e), true); } finally { settingsWork = false; render(); }
}

async function importSettings() {
  if (settingsWork || modalOpen) return;
  const path = demo ? "C:\\Users\\you\\Documents\\my-settings.jaxe.ini" : await openDialog({ title: "Import settings", filters: [{ name: "jaxe settings (*.jaxe.ini, *.ini)", extensions: ["ini"] }] });
  if (typeof path !== "string") return;
  let got: Record<string, string>;
  try { got = await call<Record<string, string>>("read_settings_file", { path, choices: choiceLists() }); } catch (e) { toast(String(e), true); return; }
  await flush();
  const all = Object.entries(got);
  const diff = all.filter(([k, v]) => unstar(values[k] ?? DEFAULTS[k] ?? "").toLowerCase() !== unstar(v).toLowerCase());
  if (!diff.length) { toast(fmt("{0} settings loaded. They are the ones you have already.", all.length)); return; }
  const shown = diff.slice(0, 12).map(([k, v]) => `<li><b>${esc(labelOf(k))}</b>: ${esc(unstar(values[k] ?? DEFAULTS[k] ?? "") || "–")} → ${esc(v)}</li>`).join("");
  const more = diff.length > 12 ? `<li>${esc(fmt("and {0} more", diff.length - 12))}</li>` : "";
  const r = await modal({
    icon: svg(ICON_FILE_IN),
    title: "Load these settings?",
    body: `<p>${esc(fmt("{0} of the {1} settings in {2} differ from yours:", diff.length, all.length, path.split(/[\\/]/).pop() ?? path))}</p>
      <ul class="changes">${shown}${more}</ul>
      <p class="fine">Your game folder, shader cache folder and Advanced switches stay as they are.</p>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "load", label: "Load them", kind: "acc" }],
  });
  if (r !== "load") return;
  for (const [k, v] of all) set(k, v);
  await flush();
  render();
  toast(fmt("{0} settings loaded.", all.length));
}

/** The settings file again, after the backend changed it. */
async function reloadSettings() {
  const fresh = await call<Boot>("boot");
  for (const k of Object.keys(values)) if (!(k in fresh.settings) && k in DEFAULTS) values[k] = DEFAULTS[k];
  for (const [k, v] of Object.entries(fresh.settings)) values[k] = v;
}

async function resetAllSettings() {
  if (settingsWork || modalOpen) return;
  const r = await modal({
    icon: svg(ICON_RESTART.replace(/^<svg[^>]*>|<\/svg>$/g, "")),
    title: "Reset all settings?",
    body: `<p>Put every launcher setting back to its default? (Game folder, cache folder and theme stay.)</p>
      <p class="fine">That is every choice on Home, Graphics, Detail and System, the Advanced switches, Crash reports and the tester key. In the game, F10 › Controls › Reset puts the game's own settings back too.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "reset", label: "Reset all", kind: "acc" }],
    onAction: async (id, box) => {
      if (id !== "reset") return;
      clearTimeout(saveTimer);
      await flush();
      try { await call("reset_all_settings"); await reloadSettings(); } catch (e) { modalError(box, String(e)); return false; }
    },
  });
  if (r !== "reset") return;
  render();
  toast("All launcher settings are back to their defaults.");
}

async function resetGameSettings() {
  if (settingsWork || modalOpen) return;
  if (!ready()) { toast("Pick the game folder first.", true); return; }
  if (running || starting()) { toast("Close the game first.", true); return; }
  const id = boot.title?.titleId ?? "";
  const r = await modal({
    icon: svg(ICON_RESTART.replace(/^<svg[^>]*>|<\/svg>$/g, "")),
    title: "Reset the game's settings?",
    body: `<p>${esc(fmt("Put the in-game (F10) settings back to defaults: the game's settings file, data\\{0}\\settings.ini, is renamed to settings.ini.old (replacing an older settings.ini.old).", id))}</p>
      <p class="fine">The launcher's choices stay; its profile applies at the next Play.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "reset", label: "Reset game settings", kind: "acc" }],
    onAction: async (a, box) => {
      if (a !== "reset") return;
      try {
        const had = await call<boolean>("reset_game_settings");
        toast(had ? "In-game settings reset (the old file is settings.ini.old). The launcher's profile applies at the next Play." : "The game has no settings file yet: it starts with its defaults already.");
      } catch (e) { modalError(box, String(e)); return false; }
    },
  });
  void r;
}

function settingsCard(i: number): string {
  const lock = settingsWork;
  return `<section class="card reveal" style="--i:${i}">
    <div class="ch"><div><h2>Settings</h2><p class="desc">Keep all launcher settings in a file, take them to another PC or share them (the game folder, the shader cache folder and Advanced switches stay out), or start again from the defaults. Profile slots are on Home.</p></div></div>
    <div class="btns wrap">
      <button class="btn" data-set="export" ${lock ? "disabled" : ""}>${svg(ICON_FILE_OUT)}Export…</button>
      <button class="btn" data-set="import" ${lock ? "disabled" : ""}>${svg(ICON_FILE_IN)}Import…</button>
      <button class="btn" data-set="resetall" ${lock ? "disabled" : ""}>${ICON_RESTART}Reset all settings…</button>
      <button class="btn" data-set="resetgame" ${lock || !ready() || running || starting() ? "disabled" : ""} title="The game's own (F10) settings">${ICON_RESTART}Reset game settings…</button>
    </div>
  </section>`;
}

// -- the shader cache's folder --

function cacheCard(i: number): string {
  const busy = !!cacheMove;
  const pct = cacheMove && cacheMove.total ? Math.min(100, (cacheMove.done / cacheMove.total) * 100) : 0;
  const lock = busy || running || starting() || !!compiling;
  const line = busy
    ? `<span class="dot busy"></span>${esc(cacheMove!.total ? fmt("Moving the shader cache · {0} of {1}", gb(cacheMove!.done), gb(cacheMove!.total)) : "Moving the shader cache")}…`
    : running || starting() || compiling
      ? `<span class="dot warn calm"></span>The game or a compile uses the cache: it moves once that is done.`
      : "";
  return `<section class="card reveal" style="--i:${i}">
    <div class="ch"><div><h2>Shader cache folder</h2><p class="desc">Where the compiled shaders are kept (several GB). Default: %LOCALAPPDATA%\\jaxe\\cache on C:. Pick a folder on another drive to move the cache there; it is moved, nothing is compiled again.</p></div></div>
    <div class="cpath" title="${esc(cache?.path ?? "")}"><b>${cache ? esc(gb(cache.bytes)) : "…"}</b><span>‎${esc(cache?.path ?? "")}‎</span></div>
    <div class="btns wrap">
      <button class="btn" data-cachedir="move" ${lock ? "disabled" : ""}>${ICON_FOLDER}Move…</button>
      <button class="btn" data-open="cache">${ICON_OPEN}Open</button>
      <span class="snote">${line}</span>
    </div>
    ${busy ? `<div class="track upd-track"><i style="--p:${pct.toFixed(1)}%"></i></div>` : ""}
  </section>`;
}

async function moveCache() {
  if (cacheMove || modalOpen || running || starting() || compiling) return;
  const picked = demo ? "D:\\Games" : await openDialog({ directory: true, title: "Folder for the shader cache" });
  if (typeof picked !== "string") return;
  let plan: CachePlan;
  try { plan = await call<CachePlan>("cache_move_plan", { picked }); } catch (e) { toast(String(e), true); return; }
  if (plan.same) { toast(fmt("The shader cache is in {0} already.", plan.to)); return; }
  const r = await modal({
    icon: ICON_FOLDER,
    title: "Move the shader cache?",
    body: `<p>${esc(fmt("{0} in {1} files move from {2} to {3}.", gb(plan.bytes), num(plan.files), plan.from, plan.to))}</p>
      ${plan.existing ? `<p class="warnbox">${esc(fmt("That folder already holds {0} files: the ones with the same name as the cache's are replaced by the cache's.", num(plan.existing)))}</p>` : ""}
      <p class="fine">Both launchers then use the new folder. Nothing is compiled again. On another drive the files are copied first and the old ones deleted only once all are in.</p>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "move", label: "Move", kind: "acc" }],
  });
  if (r !== "move") return;
  cacheMove = { done: 0, total: plan.bytes };
  render();
  try {
    await flush();
    const to = await call<string>("cache_move", { picked });
    values.CacheDir = demo ? plan.to : to;
    toast(fmt("The shader cache is now in {0}.", values.CacheDir));
  } catch (e) {
    toast(String(e), true);
  } finally {
    cacheMove = null;
    render();
    refreshCache();
  }
}

// -- downloads (Get XeSS, Get ANR FG, Update Multiplayer) --

async function loadDownloads() {
  if (!boot.rootOk) return;
  try { downloads = await call<Downloads>("downloads_state"); } catch { downloads = null; }
  if (page === "tools") render();
}

const DOWNLOADS: { id: string; title: string; text: string; get: string }[] = [
  { id: "xess", title: "Intel XeSS", text: "Download and set up Intel XeSS (upscaler and frame generation) from Intel's own release, about 60 MB. Also happens by itself the first time XeSS is picked.", get: "Get XeSS" },
  { id: "anr", title: "Apex ANR FG", text: "Download and set up Apex Neural Rendering FG (V.B20) from its GitHub release into bin\\OptiScaler\\custom. Also happens by itself the first time ANR is picked.", get: "Get ANR FG" },
  { id: "sixm", title: "Multiplayer (sixm)", text: "Get the newest sixm (online multiplayer, System › Multiplayer). It also updates by itself at every launch.", get: "Update multiplayer" },
];

function downloadsCard(i: number): string {
  const lock = !!fetchingWhat || running || starting();
  const state = (id: string) => {
    if (!downloads) return "…";
    if (id === "xess") return downloads.xess ? "In place" : "Not downloaded yet";
    if (id === "anr") return downloads.anr ? "In place" : "Not downloaded yet";
    return downloads.sixm ? fmt("Version {0}", downloads.sixm) : "Not downloaded yet";
  };
  const has = (id: string) => !!downloads && (id === "xess" ? downloads.xess : id === "anr" ? downloads.anr : false);
  const rows = DOWNLOADS.map((d) => `<div class="dl">
      <div class="si"><b>${esc(d.title)} <em class="${has(d.id) || (d.id === "sixm" && downloads?.sixm) ? "ok" : ""}">${esc(state(d.id))}</em></b><small>${esc(d.text)}</small></div>
      <button class="btn sm" data-dl="${d.id}" ${lock ? "disabled" : ""}>${fetchingWhat === d.id ? '<span class="spinner"></span>' : ICON_DOWN}${esc(d.get)}</button>
    </div>`).join("");
  return `<section class="card reveal" style="--i:${i}">
    <div class="ch"><div><h2>Downloads</h2><p class="desc">What Play fetches when a pick needs it, fetched now. ${running || starting() ? "Close the game first: it holds these files while it runs." : ""}</p></div></div>
    <div class="dls">${rows}</div>
  </section>`;
}

async function getDownload(id: string) {
  if (fetchingWhat || running || starting() || modalOpen) return;
  if (id === "sixm") {
    const r = await modal({
      icon: ICON_DOWN,
      title: "Update multiplayer?",
      body: `<p>The newest sixm is downloaded into the install's sixm folder, replacing the one there. When multiplayer has been on, mods\\sixm\\sixm.dll is replaced by the new one too (also a newer one the game's own update put there).</p>
        <p class="fine">Its settings and other files in mods\\sixm stay. A failed download changes nothing.</p>`,
      buttons: [{ id: "cancel", label: "Cancel" }, { id: "go", label: "Update", kind: "acc" }],
    });
    if (r !== "go") return;
  }
  fetchingWhat = id;
  render();
  try {
    toast(await call<string>("get_download", { what: id }));
  } catch (e) {
    toast(String(e), true);
  } finally {
    fetchingWhat = "";
    await loadDownloads();
    render();
  }
}

// -- Copy Launch Info, AMD Fluid Motion Frames --

async function copyLaunchInfo() {
  try {
    await flush();
    const text = demo ? "ViCity launch info (2026-12-10T10:15:00)\r\nGPU: AMD Radeon RX 9070 XT (RDNA4)" : await call<string>("launch_info");
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      // The web view without clipboard rights: the old way, through a selection.
      const t = document.createElement("textarea");
      t.value = text;
      document.body.append(t);
      t.select();
      const ok = document.execCommand("copy");
      t.remove();
      if (!ok) throw new Error("the clipboard could not be written");
    }
    toast("Launch info copied to clipboard!");
  } catch (e) {
    toast(fmt("Could not copy launch info: {0}", String(e)), true);
  }
}

async function openAmdSoftware() {
  try { await call("open_amd_software"); } catch (e) { toast(String(e), true); }
}

// -- saves: presets and another install --

async function loadPreset() {
  if (savesWork || modalOpen || savesLocked()) return;
  let list: Preset[];
  try { list = await call<Preset[]>("list_presets"); } catch (e) { toast(String(e), true); return; }
  if (!list.length) { toast("This install has no save presets (saves\\presets).", true); return; }
  let pick = "";
  const r = await modal({
    icon: ICON_IN,
    title: "Load a save preset",
    body: `<p>Start from one of the saves shipped with jaxe (saves\\presets): two early-story saves, a 70% save or a 100% save. Your save now is backed up first.</p>
      <div class="presets" role="radiogroup">${list.map((p) => `<button class="preset" role="radio" aria-checked="false" data-preset="${esc(p.file)}"><b>${esc(p.name)}</b><small>${esc(size(p.size))}</small></button>`).join("")}</div>
      <p class="fine">It replaces the saves you have now. Those are kept under Your backups first, so this can be undone.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "load", label: "Load", kind: "acc" }],
    onOpen: (box) => {
      const go = box.querySelector<HTMLButtonElement>('[data-m="load"]')!;
      go.disabled = true;
      box.querySelectorAll<HTMLButtonElement>("[data-preset]").forEach((b) => (b.onclick = () => {
        pick = b.dataset.preset!;
        box.querySelectorAll<HTMLButtonElement>("[data-preset]").forEach((x) => { x.classList.toggle("on", x === b); x.setAttribute("aria-checked", String(x === b)); });
        go.disabled = false;
        go.textContent = fmt("Load {0}", list.find((p) => p.file === pick)?.name ?? "");
      }));
    },
    onAction: async (id, box) => {
      if (id !== "load" || !pick) return;
      if (savesLocked()) { modalError(box, "The game is running. Close it, then load the preset."); return false; }
      try {
        await savesDo("Loading the preset", () => call<number>("load_preset", { file: pick }));
      } catch (e) { modalError(box, String(e)); return false; }
    },
  });
  if (r === "load") toast(fmt("The save '{0}' is in place. The saves you had are under Your backups.", list.find((p) => p.file === pick)?.name ?? pick));
}

async function importOtherInstall() {
  if (savesWork || modalOpen || savesLocked()) return;
  const path = demo ? "D:\\Games\\jaxe-old" : await openDialog({ directory: true, title: "Pick the other install's folder (the one with jaxe.ps1 and its data folder)" });
  if (typeof path !== "string") return;
  let o: OtherSaves;
  try { o = await call<OtherSaves>("other_install", { path }); } catch (e) { toast(String(e), true); return; }
  const top = newest(o.slots);
  const what = o.slots.length
    ? fmt(o.slots.length === 1 ? "{0} save, the newest {1} ({2})" : "{0} saves, the newest {1} ({2})", o.slots.length, mission(top!), pctText(top!.percent))
    : "no story save (another kind of save)";
  const r = await modal({
    icon: ICON_IN,
    title: "Import the saves of that install?",
    body: `<p>${esc(fmt(o.storage ? "From {0}: {1}, and the game's storage." : "From {0}: {1}.", o.from, what))}</p>
      <p class="fine">${o.storage ? "They replace the saves you have now and the game's storage." : "They replace the saves you have now."} Those are kept under Your backups first, so this can be undone. The other install is only read.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "import", label: "Import", kind: "acc" }],
    onAction: async (id, box) => {
      if (id !== "import") return;
      if (savesLocked()) { modalError(box, "The game is running. Close it, then import."); return false; }
      try {
        await savesDo("Importing", () => call<string>("import_other", { path, from: o.from }));
      } catch (e) { modalError(box, String(e)); return false; }
    },
  });
  if (r === "import") toast(fmt("Imported the save from {0}. The saves you had are under Your backups.", o.from));
}

// -- the Switches guide --

interface SwitchRow { name: string; example: string }
const SWITCHES: SwitchRow[] = guides.switches;
/** A switch's text in the picked language (switch.<NAME>). */
const switchText = (r: SwitchRow) => t(`switch.${r.name}`);
/** A switch the launcher never sets shows its stock default instead of "(not set)". */
const SW_FALLBACK: Record<string, string> = { JAXE_OWNED_SLAB: "0" };
const NOT_SET = "(not set)";

/** The engine's name of a switch typed as NAME, VICITY_NAME or JAXE_NAME (`Get-SwitchName`, `launch.rs` switch_name). */
function switchName(name: string): string | null {
  let n = name.toUpperCase();
  if (n.startsWith("JAXE_")) n = n.slice(5);
  else if (n.startsWith("VICITY_")) n = n.slice(7);
  return n ? `JAXE_${n}` : null;
}

/** The switches that matter on this card (in the accent colour). */
function hwSwitches(): Set<string> {
  const hw = boot.hardware;
  const s = new Set<string>();
  if (["RDNA2", "RDNA3", "RDNA4"].includes(hw.family)) ["JAXE_OWNED_SLAB", "JAXE_HEAP_FIRST_LANE", "JAXE_MESH_COUNTS"].forEach((n) => s.add(n));
  if (hw.vramGb < 12) s.add("JAXE_LOAD_RESET");
  return s;
}

async function switchesGuide() {
  if (modalOpen) return;
  await flush();
  let vals: SwitchValues = { stock: {}, active: {} };
  const read = async () => { try { vals = await call<SwitchValues>("switch_values"); } catch { /* shown as not set */ } };
  await read();
  const hw = hwSwitches();
  const shortOf = (n: string) => n.slice(5);
  const textOf = (r: SwitchRow) => switchText(r).replace(/\bJAXE_(?=[A-Z0-9])/g, "");
  const valOf = (env: Record<string, string>, n: string) => env[n] ?? SW_FALLBACK[n] ?? NOT_SET;
  let sel = -1;
  const rowHtml = (r: SwitchRow, i: number) => {
    const st = valOf(vals.stock, r.name);
    const ac = valOf(vals.active, r.name);
    return `<button class="swr ${hw.has(r.name) ? "hw" : ""} ${i === sel ? "on" : ""}" data-sw="${i}" role="option" aria-selected="${i === sel}">
      <b>${esc(shortOf(r.name))}</b><span class="v" title="Stock default">${esc(st)}</span><span class="v ${ac !== st ? "diff" : ""}" title="Current active value">${esc(ac)}</span><small>${esc(textOf(r))}</small></button>`;
  };
  const g = boot.hardware;
  const vram = g.vramGb ? fmt("{0} GB VRAM", g.vramGb) : "VRAM unknown";
  const gen = g.family || "unknown generation";
  const hwNote = hw.size
    ? fmt("Switches in the accent colour apply to your hardware: {0} ({1}, {2}).", g.gpu, gen, vram)
    : fmt("No GPU-specific switches apply to your hardware: {0} ({1}, {2}).", g.gpu, gen, vram);
  await modal({
    wide: true,
    icon: svg(ICON_SLIDERS),
    title: "Switches",
    body: `<p class="fine">${esc(t("switches.note"))}</p>
      <div class="sw-head" aria-hidden="true"><span>Switch name</span><span>Stock default</span><span>Current active value</span></div>
      <div class="sw-list" role="listbox" aria-label="Switches">${SWITCHES.map(rowHtml).join("")}</div>
      <div class="sw-ins"><label for="sw-val">Value</label><input class="text" id="sw-val" spellcheck="false" autocomplete="off"><button class="btn" data-sw-ins>Insert switch</button></div>
      <p class="fine sw-status" role="status">Double-click a row, or press Insert switch, to add it to Advanced switches.</p>
      <p class="fine">${esc(hwNote)}</p>`,
    buttons: [{ id: "close", label: "Close", kind: "acc" }],
    onOpen: (box) => {
      const list = box.querySelector<HTMLElement>(".sw-list")!;
      const val = box.querySelector<HTMLInputElement>("#sw-val")!;
      const status = box.querySelector<HTMLElement>(".sw-status")!;
      const paint = () => { list.innerHTML = SWITCHES.map(rowHtml).join(""); };
      const choose = (i: number) => {
        sel = i;
        const r = SWITCHES[i];
        const now = valOf(vals.active, r.name);
        val.value = now !== NOT_SET ? now : r.example;
        list.querySelectorAll<HTMLElement>(".swr").forEach((b) => { const on = +b.dataset.sw! === i; b.classList.toggle("on", on); b.setAttribute("aria-selected", String(on)); });
      };
      const insert = async () => {
        if (sel < 0) { status.textContent = "Pick a switch in the list first."; return; }
        const r = SWITCHES[sel];
        const v = val.value.trim();
        if (v.includes(";")) { status.textContent = "A value cannot contain a semicolon."; return; }
        // An earlier entry of the same switch, in any of its spellings, is replaced; the others stay.
        const keep = (values.Extra ?? "").split(";").map((x) => x.trim()).filter((x) => {
          if (!x) return false;
          const m = /^([A-Za-z0-9_]+)=/.exec(x);
          return !(m && switchName(m[1]) === r.name);
        });
        set("Extra", [...keep, `${shortOf(r.name)}=${v}`].join(";"));
        await flush();
        await read();
        paint();
        choose(sel);
        status.textContent = fmt("Added {0}={1} to Advanced switches.", shortOf(r.name), v);
        if (page === "system") render();
      };
      list.addEventListener("click", (e) => { const b = (e.target as Element).closest<HTMLElement>("[data-sw]"); if (b) choose(+b.dataset.sw!); });
      list.addEventListener("dblclick", (e) => { const b = (e.target as Element).closest<HTMLElement>("[data-sw]"); if (b) { choose(+b.dataset.sw!); insert(); } });
      box.querySelector<HTMLButtonElement>("[data-sw-ins]")!.onclick = insert;
      val.onkeydown = (e) => { if (e.key === "Enter") { e.preventDefault(); insert(); } };
    },
  });
}

// -- the Controls guide --

async function controlsGuide() {
  if (modalOpen) return;
  // A card's texts are controls.<card>.title and controls.<card>.<row>.key / .does (guides.json has how many rows).
  const card = (c: { id: string; rows: number }) => {
    const rows = Array.from({ length: c.rows }, (_, i) => `<dt>${esc(t(`controls.${c.id}.${i + 1}.key`))}</dt><dd>${esc(t(`controls.${c.id}.${i + 1}.does`))}</dd>`);
    return `<div class="gcard"><h3>${esc(t(`controls.${c.id}.title`))}</h3><dl>${rows.join("")}</dl></div>`;
  };
  const [foot, veh, every, keys, hot] = guides.controls;
  await modal({
    wide: true,
    icon: svg(ICON_PAD),
    title: "Controls: keyboard, mouse and hotkeys",
    body: `<p class="fine">${esc(t("controls.note"))}</p>
      <div class="gcols"><div class="gcol">${card(foot)}${card(veh)}</div><div class="gcol">${card(every)}${card(keys)}${card(hot)}</div></div><div class="err" role="alert"></div>`,
    buttons: [{ id: "bindings", label: "Open bindings.ini", kind: "lead" }, { id: "close", label: "Close", kind: "acc" }],
    // The focus goes to Close, at the foot: the guide still opens at its top.
    onOpen: (box) => requestAnimationFrame(() => (box.scrollTop = 0)),
    onAction: async (id, box) => {
      if (id !== "bindings") return;
      try { await call("open_bindings"); modalError(box, ""); } catch (e) { modalError(box, String(e)); }
      return false;
    },
  });
}

// -- the Changelog --

/** The release notes shipped with this build (the classic launcher's stacked notes, in the picked language). */
const stacked = () => t("notes.release");
/** Versions the stacked notes cover: a newer release goes on top of them. */
const STACKED_VERSIONS = ["2026.12.09.1", "2026.12.09.2"];

/** Official Release (`Get-ReleaseDisplay`): the newest release of this build on top of the stacked notes when it is
 * newer than they are, else the stacked notes. */
function releaseText(): string {
  if (!upd || STACKED_VERSIONS.includes(upd.latest)) return stacked();
  const head = fmt("OFFICIAL RELEASE: {0}  (v{1})", upd.name || upd.latest, upd.latest) + (upd.published ? `\n${fmt("Published: {0}", upd.published)}` : "");
  const body = upd.notes.trim() || "This release has no notes.";
  return `${head}\n\n${body}\n\n------------------------------------------------------------\n\n${stacked()}`;
}

async function changelog() {
  if (modalOpen) return;
  let view: "release" | "launcher" = "release";
  const paint = (box: HTMLElement) => {
    box.querySelectorAll<HTMLButtonElement>("[data-log]").forEach((b) => b.classList.toggle("on", b.dataset.log === view));
    const thumb = box.querySelector<HTMLElement>(".seg");
    if (thumb) thumb.style.setProperty("--i", view === "release" ? "0" : "1");
    const text = box.querySelector<HTMLElement>(".logtext")!;
    text.textContent = view === "launcher" ? t("notes.launcher") : updChecking && !upd ? "Loading the official release notes..." : releaseText();
    text.scrollTop = 0;
  };
  await modal({
    wide: true,
    icon: svg(ICON_NEWS),
    title: "Changelog",
    body: `<div class="logbar"><div class="seg" style="--i:0;--n:2"><span class="thumb"></span><button data-log="release" class="on">Official release</button><button data-log="launcher">This launcher</button></div></div>
      <div class="logtext" tabindex="0"></div>`,
    buttons: [{ id: "close", label: "Close", kind: "acc" }],
    onOpen: (box) => {
      box.querySelectorAll<HTMLButtonElement>("[data-log]").forEach((b) => (b.onclick = () => { view = b.dataset.log as typeof view; paint(box); }));
      paint(box);
      // The newest release, once (offline: the notes shipped with this build).
      if (!upd && !updChecking && boot.rootOk) checkUpdates(true).finally(() => { if (box.isConnected) paint(box); });
    },
  });
}

// ---- PC setup ---------------------------------------------------------------------

const SETUP_WORD: Record<SetupCheck["status"], string> = { ok: "Fine", warn: "Look at this", bad: "Fix this", info: "For your information" };

function checkRow(c: SetupCheck): string {
  const dot = c.status === "ok" ? "calm" : c.status === "info" ? "info calm" : c.status === "warn" ? "warn calm" : "bad";
  const links = c.links.map((l) => `<button class="btn sm" data-setup-link="${esc(l.id)}">${ICON_OPEN}${esc(l.label)}</button>`).join("");
  const fix = c.fix ? `<button class="btn sm acc" data-setup-fix="${esc(c.id)}" ${checksBusy ? "disabled" : ""}>${c.fix.admin ? ICON_SHIELD : ICON_BOLT}${esc(c.fix.label)}</button>` : "";
  return `<div class="chk" data-k="${esc(c.id)}">
    <span class="dot ${dot}" title="${esc(SETUP_WORD[c.status])}"></span>
    <div class="ct"><b>${esc(c.title)}</b><p>${esc(c.detail)}</p>${c.advice ? `<p class="adv">${esc(c.advice)}</p>` : ""}
      ${links || fix ? `<div class="cbtns">${fix}${links}</div>` : ""}</div>
  </div>`;
}

function setupPage(): string {
  const head = `<section class="head reveal" style="--i:0"><h1>${words("PC setup")}</h1><p>What the game needs from Windows and your graphics card, checked on this PC. Nothing is changed unless you press a fix and confirm it.</p></section>`;
  if (!checks)
    return `${head}<section class="card reveal" style="--i:1"><div class="snote first"><span class="spinner"></span>Checking this PC…</div></section>`;
  const n = (st: string) => checks!.filter((c) => c.status === st).length;
  const todo = n("warn") + n("bad");
  return `${head}<section class="card reveal" style="--i:1">
    <div class="ch"><div><h2>${todo ? `${todo} thing${todo > 1 ? "s" : ""} to look at` : "All set"}</h2>
      <p class="desc">${checks.length} checks: ${n("ok")} fine${todo ? `, ${todo} to look at` : ""}${n("info") ? `, ${n("info")} for your information` : ""}. Fixes that need administrator rights say exactly what they change first, and Windows asks before anything changes.</p></div>
      <button class="btn sm" data-setup-run ${checksBusy ? "disabled" : ""}>${ICON_RESTART}Check again</button></div>
    <div class="chks">${checks.map(checkRow).join("")}</div>
  </section>`;
}

async function loadChecks() {
  if (checksBusy) return;
  checksBusy = true;
  if (page === "setup") render();
  try { checks = await call<SetupCheck[]>("setup_checks"); } catch (e) { toast(String(e), true); } finally { checksBusy = false; if (page === "setup") render(); }
}

async function setupLink(id: string) {
  if (id.startsWith("open:")) return openFolder(id.slice(5));
  try { await call("setup_open", { id }); } catch (e) { toast(String(e), true); }
}

/** A check's fix: what it changes, shown and confirmed first (Windows' administrator prompt comes after). */
async function setupFix(id: string) {
  const c = checks?.find((x) => x.id === id);
  if (!c?.fix || modalOpen) return;
  const f = c.fix;
  const a = await modal({
    icon: f.admin ? ICON_SHIELD : ICON_BOLT,
    title: `${f.label}?`,
    body: `<p>${esc(c.title)}: this changes</p><ul class="changes">${f.changes.map((l) => `<li>${esc(l)}</li>`).join("")}</ul>
      ${f.admin ? `<p class="fine">Windows asks for administrator rights next, in its own prompt. Nothing changes if you say no there.</p>` : ""}
      ${f.restart ? `<p class="fine">It takes effect after Windows restarts.</p>` : ""}
      <p class="fine">To undo: ${esc(f.undo)}</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "go", label: f.admin ? "Continue as administrator" : "Change it", kind: "acc" }],
    onAction: async (b, box) => {
      if (b !== "go") return;
      try { toast(await call<string>("setup_fix", { id })); } catch (e) { modalError(box, String(e)); return false; }
    },
  });
  if (a === "go") loadChecks();
}

// ---- updates ------------------------------------------------------------------------

/** Looks for a newer release (`quiet`: at start, where an offline PC says nothing). */
async function checkUpdates(quiet = false) {
  // A check asked for while the quiet one at start runs: that one says how it went.
  if (updChecking || updStep) { if (!quiet) updQuiet = false; return; }
  updChecking = true;
  updQuiet = quiet;
  updErr = "";
  // The rail's Check updates shows on every page: drawn as busy now.
  render();
  try {
    upd = await call<UpdateInfo>("update_check");
    if (updQuiet && upd.newer) toast(`ViCity ${upd.latest} is out: Tools › Updates.`);
  } catch (e) {
    if (!updQuiet) updErr = `Could not check: ${String(e)}`;
  } finally {
    updChecking = false;
    render();
  }
}

async function installUpdate() {
  if (!upd?.newer || updStep || modalOpen) return;
  if (!upd.checksum) { toast("This release publishes no checksum, so it is not installed from here. Its page has the download.", true); return; }
  if (running || starting() || compiling) { toast("Close the game first, then update.", true); return; }
  const a = await modal({
    icon: ICON_DOWN,
    title: `Install ViCity ${upd.latest}?`,
    body: `<p>Downloads ${esc(mb(upd.size))} from the project's releases on GitHub, checks its SHA-256 against the one published with the release, and only then puts it in place. The launcher then starts again.</p>
      <p class="fine">Kept: your settings (jaxe.ini), saves, mods, shader cache and logs. The files it replaces are kept, too, until the game has started once with the new version; until then Tools › Updates can go back. If the new launcher does not start, the previous version comes back by itself.</p>`,
    buttons: [{ id: "cancel", label: "Not now" }, { id: "go", label: "Download and install", kind: "acc" }],
  });
  if (a !== "go" || updStep || running || starting() || compiling) return;
  await flush();
  updStep = { say: "Preparing", done: 0, total: upd.size };
  render();
  try {
    // On success this launcher closes once the new one is up.
    await call<string>("update_install");
  } catch (e) {
    toast(String(e), true);
  } finally {
    updStep = null;
    kept = await call<Kept | null>("update_kept").catch(() => null);
    render();
  }
}

async function goBack() {
  if (!kept || updStep || modalOpen) return;
  const a = await modal({
    icon: ICON_BACK,
    title: `Go back to ${kept.from || "the previous version"}?`,
    body: `<p>The files the update replaced come back, the files it added go, and the launcher starts again. Your settings, saves, mods and shader cache stay as they are.</p>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "go", label: "Go back", kind: "acc" }],
  });
  if (a !== "go") return;
  await flush();
  updStep = { say: "Putting the previous version back", done: 0, total: 0 };
  render();
  try { await call("update_go_back"); } catch (e) { toast(String(e), true); } finally { updStep = null; render(); }
}

// ---- saves ------------------------------------------------------------------------

/** One story slot as the game's load menu shows it (the files' unencrypted header). */
interface Slot { slot: string; index: number; autosave: boolean; title: string; percent: number; saved: number }
interface Backup { id: string; kind: "play" | "own"; note: string; stamp: string; slots: Slot[] }
interface Saves { slots: Slot[]; backups: Backup[] }

let saves: Saves | null = null;
let savesErr = "";
/** What a save action is doing ("" for none): the page's buttons wait meanwhile. */
let savesWork = "";
let savesGen = 0;

const ICON_SHIELD = '<svg viewBox="0 0 24 24"><path d="M12 3l8 3v6c0 4.5-3.4 8.2-8 9-4.6-.8-8-4.5-8-9V6z"/><path d="M8.5 12l2.5 2.5 4.5-5"/></svg>';
const ICON_IN = '<svg viewBox="0 0 24 24"><path d="M12 15V3M7.5 10.5L12 15l4.5-4.5"/><path d="M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4"/></svg>';
const ICON_OUT = '<svg viewBox="0 0 24 24"><path d="M12 15V3M7.5 7.5L12 3l4.5 4.5"/><path d="M4 15v4a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-4"/></svg>';
const ICON_TRASH = '<svg viewBox="0 0 24 24"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12M9 7V4h6v3"/></svg>';
const ICON_BACK = '<svg viewBox="0 0 24 24"><path d="M9 14L4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11"/></svg>';

/** The mission, without the "(Autosave) " the game puts before an autosave's (in the game's language). */
const mission = (s: Slot) => (s.autosave ? s.title.replace(/^\s*\([^)]*\)\s*/, "") : s.title).trim() || "Untitled";
const pctText = (p: number) => `${(Math.round(p * 100) / 100).toLocaleString("en-US", { maximumFractionDigits: 2 })} %`;
const slotName = (s: Slot) => (s.autosave ? "Autosave" : `Slot ${s.index + 1}`);
const newest = (list: Slot[]) => list.reduce<Slot | null>((a, s) => (!a || s.saved > a.saved ? s : a), null);

/** `when` (a Date) as "just now", "12 min ago", "today, 11:43", "yesterday, 11:43" or "8 Dec 2026, 11:43". */
function ago(when: Date): string {
  const secs = (Date.now() - when.getTime()) / 1000;
  if (secs < 60 && secs > -60) return "just now";
  if (secs > 0 && secs < 3600) return `${Math.floor(secs / 60)} min ago`;
  const time = when.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  const day = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((day(new Date()) - day(when)) / 86400000);
  if (days === 0) return `today, ${time}`;
  if (days === 1) return `yesterday, ${time}`;
  return `${when.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" })}, ${time}`;
}
const savedAt = (s: Slot) => new Date(s.saved * 1000);
/** A backup's `yyyyMMdd-HHmmss` (local time) as a date. */
const stampAt = (st: string) => new Date(+st.slice(0, 4), +st.slice(4, 6) - 1, +st.slice(6, 8), +st.slice(9, 11), +st.slice(11, 13), +st.slice(13, 15));
const fullDate = (d: Date) => d.toLocaleString("en-GB", { dateStyle: "full", timeStyle: "short" });

/** Saves change only with the game closed: it writes them while it runs, and Play backs them up as it starts. */
const savesLocked = () => running || starting();

/** Reads the slots and backups again (they change while the game runs, and by the buttons here). */
async function loadSaves() {
  if (!ready()) { saves = null; savesErr = ""; return; }
  const gen = ++savesGen;
  let next: Saves | null = null;
  let err = "";
  try { next = await call<Saves>("list_saves"); } catch (e) { err = String(e); }
  if (gen !== savesGen) return;
  if (JSON.stringify(next) === JSON.stringify(saves) && err === savesErr) return;
  saves = next;
  savesErr = err;
  if (page === "saves") render();
}

function slotRow(s: Slot, i: number): string {
  const at = savedAt(s);
  return `<div class="slot reveal" style="--i:${i}">
    <span class="tag ${s.autosave ? "auto" : ""}">${slotName(s)}</span>
    <div class="si"><b title="${esc(s.title)}">${esc(mission(s))}</b><small title="${esc(fullDate(at))}">${esc(ago(at))} · ${esc(s.slot)}</small></div>
    <div class="meter"><span class="track"><i style="--p:${Math.min(100, Math.max(0, s.percent)).toFixed(2)}%"></i></span><span class="pv">${pctText(s.percent)}</span></div>
  </div>`;
}

function backupRow(b: Backup): string {
  const at = stampAt(b.stamp);
  const top = newest(b.slots);
  const furthest = b.slots.reduce((m, s) => Math.max(m, s.percent), 0);
  const what = b.kind === "play" ? "Before Play" : b.note || "Your backup";
  const line = b.slots.length
    ? `${b.slots.length} save${b.slots.length === 1 ? "" : "s"} · newest: ${mission(top!)} · furthest ${pctText(furthest)}`
    : "No story saves in it (another kind of save)";
  const lock = savesLocked() || !!savesWork;
  return `<div class="bk">
    <span class="bi ${b.kind}">${b.kind === "play" ? ICON_PLAY : ICON_SHIELD}</span>
    <div class="si"><b>${esc(what)} <em title="${esc(fullDate(at))}">${esc(ago(at))}</em></b><small title="${esc(line)}">${esc(line)}</small></div>
    <div class="bb">
      <button class="btn sm" data-restore="${b.kind}:${esc(b.id)}" ${lock ? "disabled" : ""}>${ICON_BACK}Restore</button>
      ${b.kind === "own" ? `<button class="btn sm icon" data-delete="${esc(b.id)}" title="Delete this backup" aria-label="Delete this backup" ${savesWork ? "disabled" : ""}>${ICON_TRASH}</button>` : ""}
    </div>
  </div>`;
}

function savesPage(): string {
  const head = `<section class="head reveal" style="--i:0"><h1>${words("Saves")}</h1><p>Your story saves as the game's load menu shows them, with their backups. Restore one, or bring saves in from another PC.</p></section>`;
  if (!ready())
    return `${head}<section class="card reveal" style="--i:1"><div class="ch"><div><h2>No game folder yet</h2><p class="desc">The saves are kept per game: pick its folder first.</p></div></div>
      <div class="btns"><button class="btn acc" data-pick>${ICON_FOLDER}Pick folder</button></div></section>`;
  if (!saves)
    return `${head}<section class="card reveal" style="--i:1"><div class="ch"><div><h2>${savesErr ? "The saves could not be read" : "Reading the saves…"}</h2>
      <p class="desc">${esc(savesErr)}</p></div></div></section>`;
  const lock = savesLocked();
  const busy = !!savesWork;
  const top = newest(saves.slots);
  const furthest = saves.slots.reduce((m, s) => Math.max(m, s.percent), 0);
  const pct = top ? Math.min(100, Math.max(0, top.percent)) : 0;
  const note = savesWork
    ? `<span class="dot busy"></span>${esc(savesWork)}…`
    : lock
      ? `<span class="dot warn calm"></span>The game is running: backups, restore, import and export wait until it is closed.`
      : "";
  const overview = `<section class="card over reveal" style="--i:1">
    <div class="ov">
      <svg class="ring big" viewBox="0 0 52 52"><defs><linearGradient id="ringgrad" x1="0" y1="0" x2="1" y2="1"><stop offset="0" style="stop-color:var(--a1)"/><stop offset="1" style="stop-color:var(--a2)"/></linearGradient></defs>
        <circle class="bg" cx="26" cy="26" r="22"/><circle class="fg" cx="26" cy="26" r="22" style="stroke-dashoffset:${(138.2 * (1 - pct / 100)).toFixed(1)}"/></svg>
      <span class="rp">${top ? `${Math.floor(pct)}<small>%</small>` : "–"}</span>
      <div class="om">
        <span class="eyebrow">${top ? "Latest save" : "No saves yet"}</span>
        <div class="mname">${top ? esc(mission(top)) : "Start the story"}</div>
        <p class="desc">${top
          ? `${esc(slotName(top))} · ${esc(ago(savedAt(top)))} · ${pctText(top.percent)} of the story`
          : "The game saves here once you play. Or bring saves in from another PC with Import."}</p>
      </div>
      <div class="stats">
        <div><b>${saves.slots.length}</b><span>Saves</span></div>
        <div><b>${top ? pctText(furthest) : "–"}</b><span>Furthest</span></div>
        <div><b>${saves.backups.length}</b><span>Backups</span></div>
      </div>
    </div>
    <div class="btns">
      <button class="btn acc" data-saves="backup" ${lock || busy || !top ? "disabled" : ""}>${ICON_SHIELD}Back up now</button>
      <button class="btn" data-saves="import" ${lock || busy ? "disabled" : ""}>${ICON_IN}Import</button>
      <button class="btn" data-saves="preset" ${lock || busy ? "disabled" : ""}>${ICON_RESTART}Load preset</button>
      <button class="btn" data-saves="export" ${lock || busy || !top ? "disabled" : ""}>${ICON_OUT}Export</button>
      <button class="btn" data-open="saves">${ICON_OPEN}Open folder</button>
      <span class="snote">${note}</span>
    </div>
  </section>`;
  const slots = saves.slots.length
    ? `<section class="card reveal" style="--i:2"><div class="ch"><div><h2>Slots</h2><p class="desc">Read from the saves themselves: what the load menu shows, how far into the story, and when.</p></div></div>
      <div class="slots">${saves.slots.map((s, i) => slotRow(s, i)).join("")}</div></section>`
    : "";
  const own = saves.backups.filter((b) => b.kind === "own");
  const play = saves.backups.filter((b) => b.kind === "play");
  const group = (title: string, text: string, list: Backup[]) =>
    list.length ? `<div class="bg-h"><b>${esc(title)}</b><span>${esc(text)}</span></div><div class="bks">${list.map(backupRow).join("")}</div>` : "";
  const backups = `<section class="card reveal" style="--i:3"><div class="ch"><div><h2>Backups</h2><p class="desc">Restoring one keeps the saves you have now as a backup first, so it can be undone.</p></div></div>
    ${saves.backups.length
      ? group("Your backups", "Kept until you delete them. Restore and Import make one, too.", own) + group("Before Play", "Made each time Play starts the game; the newest 3 are kept.", play)
      : `<p class="desc">None yet. Play makes one each time it starts the game, and Back up now makes one that stays.</p>`}
  </section>`;
  return `${head}${overview}${slots}${backups}`;
}

/** Runs a save action: its buttons wait meanwhile, the page is read again after. */
async function savesDo<T>(say: string, f: () => Promise<T>): Promise<T> {
  if (savesWork) throw new Error("Another save action is still running.");
  savesWork = say;
  render();
  try {
    return await f();
  } finally {
    savesWork = "";
    await loadSaves();
    render();
  }
}

async function savesAct(a: string) {
  if (savesWork || modalOpen) return;
  if (a === "backup") {
    if (savesLocked()) return;
    await savesDo("Backing up", () => call<string>("backup_saves"))
      .then(() => toast("Backup made. It stays until you delete it."), (e) => toast(String(e), true));
  } else if (a === "export") {
    if (savesLocked()) return;
    await savesDo("Exporting", () => call<string>("export_saves"))
      .then((p) => toast(`Saved to your desktop: ${p.split(/[\\/]/).pop()}. Import it on the other PC.`), (e) => toast(String(e), true));
  } else if (a === "import") {
    if (savesLocked()) return;
    await importSaves();
  } else if (a === "preset") {
    if (savesLocked()) return;
    await loadPreset();
  }
}

async function importSaves() {
  const r = await modal({
    icon: ICON_IN,
    title: "Import saves",
    body: `<p>Saves from another PC, an Export from here, or a save someone shared: a .zip, or a folder with the save folders (<b>SARC…~</b> or <b>Player~…</b>) in it.</p>
      <p class="fine">They replace the saves you have now. Those are kept under Your backups first, so this can be undone.</p>
      <p class="fine">From another ViCity or jaxe install on this PC: pick that install's folder with Another install.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "folder", label: "A folder…", kind: "lead" }, { id: "other", label: "Another install…" }, { id: "cancel", label: "Cancel" }, { id: "zip", label: "A zip…", kind: "acc" }],
    onAction: async (id, box) => {
      if (id === "cancel" || id === "other") return;
      const path = demo
        ? "C:\\Users\\you\\Downloads\\saves.zip"
        : await openDialog(id === "zip" ? { title: "Pick the save zip", filters: [{ name: "Save zip", extensions: ["zip"] }] } : { directory: true, title: "Pick the folder with the saves" });
      if (typeof path !== "string") return false;
      if (savesLocked()) { modalError(box, "The game is running. Close it, then import."); return false; }
      modalError(box, "");
      try {
        const n = await savesDo("Importing", () => call<number>("import_saves", { path }));
        toast(`${n} save folder${n === 1 ? "" : "s"} imported. The saves you had are under Your backups.`);
      } catch (e) {
        modalError(box, String(e));
        return false;
      }
    },
  });
  if (r === "other") await importOtherInstall();
}

async function restoreBackup(kind: string, id: string) {
  const b = saves?.backups.find((x) => x.kind === kind && x.id === id);
  if (!b || savesLocked() || savesWork) return;
  const top = newest(b.slots);
  const at = ago(stampAt(b.stamp));
  await modal({
    icon: ICON_BACK,
    title: "Restore this backup?",
    body: `<p>The saves from <b>${esc(at)}</b>${top ? ` (newest: <b>${esc(mission(top))}</b>, ${pctText(top.percent)})` : ""} take the place of the saves you have now.</p>
      <p class="fine">The saves you have now are kept under Your backups first, so this can be undone.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "restore", label: "Restore", kind: "acc" }],
    onAction: async (a, box) => {
      if (a !== "restore") return;
      if (savesLocked()) { modalError(box, "The game is running. Close it, then restore."); return false; }
      try {
        await savesDo("Restoring", () => call<string | null>("restore_backup", { kind, id }));
        toast(`The backup from ${at} is back in place.`);
      } catch (e) {
        modalError(box, String(e));
        return false;
      }
    },
  });
}

async function deleteBackup(id: string) {
  const b = saves?.backups.find((x) => x.kind === "own" && x.id === id);
  if (!b || savesWork) return;
  await modal({
    icon: ICON_TRASH,
    title: "Delete this backup?",
    body: `<p>The backup from <b>${esc(ago(stampAt(b.stamp)))}</b>${b.note ? ` (${esc(b.note)})` : ""} is gone for good. The saves you play with stay as they are.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "delete", label: "Delete", kind: "acc" }],
    onAction: async (a, box) => {
      if (a !== "delete") return;
      try {
        await savesDo("Deleting", () => call("delete_backup", { id }));
        toast("Backup deleted.");
      } catch (e) {
        modalError(box, String(e));
        return false;
      }
    },
  });
}

// ---- mods -------------------------------------------------------------------------

/** A .dll or .asi the engine loads as it starts (see src-tauri/src/mods.rs). */
interface Mod {
  place: string; folder: string; name: string; enabled: boolean; size: number; modified: number;
  version: string; product: string; description: string; sha256: string; companions: string[];
  managed: string | null; shadowed: string | null;
}
interface ModFolder { place: string; label: string; path: string }
interface ModList { mods: Mod[]; folders: ModFolder[] }
interface AddItem { name: string; folder: boolean; size: number; files: number; isMod: boolean; sha256: string; version: string; product: string }
interface AddPlan { token: string; source: string; items: AddItem[]; conflictsOn: string[]; conflictsOff: string[] }

let modList: ModList | null = null;
let modsErr = "";
/** What a mod action is doing ("" for none): the page's buttons wait meanwhile. */
let modsWork = "";
let modsGen = 0;
/** Files are being dragged over the window (the Mods page shows where to drop them). */
let dragging = false;

const ICON_MOD = '<svg viewBox="0 0 24 24"><path d="M10 3h4v3a2 2 0 1 0 4 0V3h3v7h-3a2 2 0 1 0 0 4h3v7h-7v-3a2 2 0 1 0-4 0v3H3v-7h3a2 2 0 1 0 0-4H3V3z"/></svg>';
const ICON_PLUS = '<svg viewBox="0 0 24 24"><path d="M12 5v14M5 12h14"/></svg>';
const ICON_LOCK = '<svg viewBox="0 0 24 24"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V8a4 4 0 0 1 8 0v3"/></svg>';

/** Mods change only with the game closed (it loads them as it starts), and not while Play, a compile or an update runs. */
const modsLocked = () => running || starting() || !!compiling || !!updStep;
const size = (b: number) => (b >= 1e6 ? `${(b / 1e6).toFixed(1)} MB` : b >= 1e3 ? `${Math.round(b / 1e3)} KB` : `${b} bytes`);
const modKey = (m: Mod) => `${m.place}:${m.enabled ? 1 : 0}:${m.name}`;

/** Reads the mods folders again. */
async function loadMods() {
  if (!boot.rootOk) return;
  const gen = ++modsGen;
  let next: ModList | null = null;
  let err = "";
  try { next = await call<ModList>("mods_list"); } catch (e) { err = String(e); }
  if (gen !== modsGen) return;
  modList = next;
  modsErr = err;
  if (page === "mods") render();
}

function modRow(m: Mod): string {
  const lock = modsLocked() || !!modsWork;
  const when = new Date(m.modified * 1000);
  const meta = [m.product, size(m.size), m.modified ? when.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" }) : "", m.place !== "install" || !m.enabled ? m.folder : ""].filter(Boolean).join(" · ");
  const notes = [
    m.managed ? `<p class="mnote">${ICON_LOCK}${esc(m.managed)}</p>` : "",
    m.shadowed ? `<p class="mnote warn">${esc(m.shadowed)}</p>` : "",
    m.companions.length ? `<p class="mnote">Moves and goes with it: ${esc(m.companions.join(", "))}</p>` : "",
  ].join("");
  const state = m.managed
    ? `<span class="mtag">Managed</span>`
    : `<button class="sw ${m.enabled ? "on" : ""}" role="switch" aria-checked="${m.enabled}" aria-label="${m.enabled ? "Turn off" : "Turn on"} ${esc(m.name)}" title="${m.enabled ? "On: loads at the next start. Click to turn it off." : "Off: in the disabled folder. Click to turn it on."}" data-mod-sw="${esc(modKey(m))}" ${lock ? "disabled" : ""}><i></i></button>
       <button class="btn sm icon" data-mod-rm="${esc(modKey(m))}" title="Remove (to the recycle bin)" aria-label="Remove ${esc(m.name)}" ${lock ? "disabled" : ""}>${ICON_TRASH}</button>`;
  return `<div class="mod ${m.enabled ? "" : "off"}" data-k="${esc(modKey(m))}">
    <span class="bi ${m.enabled && !m.shadowed ? "own" : ""}">${ICON_MOD}</span>
    <div class="si">
      <b title="${esc(m.description || m.name)}">${esc(m.name)}${m.version ? ` <em>${esc(m.version)}</em>` : ""}</b>
      <small title="${esc(meta)}">${esc(meta)}</small>
      <code class="hash" title="SHA-256">${m.sha256 ? `SHA-256 ${esc(m.sha256)}` : "SHA-256 could not be read"}</code>
      ${notes}
    </div>
    <div class="bb">${state}</div>
  </div>`;
}

function modsPage(): string {
  const head = `<section class="head reveal" style="--i:0"><h1>${words("Mods")}</h1><p>The .dll and .asi mods the game loads as it starts. Turn them off and on, remove them, or add new ones.</p></section>`;
  if (!boot.rootOk) return `${head}<section class="card reveal" style="--i:1"><div class="ch"><div><h2>Install not found</h2><p class="desc">${esc(boot.rootProblem ?? "")}</p></div></div></section>`;
  const s = findSetting("Mods");
  const lock = modsLocked();
  const all = modList?.mods ?? [];
  const on = all.filter((m) => m.enabled && !m.shadowed).length;
  const master = values.Mods === "Off"
    ? `<span class="dot warn calm"></span>Mods are Off: none loads at the next start, whatever is turned on below.`
    : `<span class="dot calm"></span>${on ? `${on} mod${on === 1 ? "" : "s"} load${on === 1 ? "s" : ""} at the next start.` : "No mod is turned on."}`;
  const note = modsWork
    ? `<span class="dot busy"></span>${esc(modsWork)}…`
    : lock
      ? `<span class="dot warn calm"></span>${running ? "The game is running" : "The game is starting, or shaders compile, or an update runs"}: changes wait until that is done.`
      : "";
  const top = `<section class="card reveal ${dragging && !lock ? "drop" : ""}" style="--i:1">
    <div class="ch"><div><h2>Mods folder</h2><p class="desc">The master switch (the same as System › Mods). Turned off here, a mod waits in the folder <b>mods\\disabled</b>, which the game does not load from; the classic launcher sees it the same way.</p></div></div>
    <div class="rows">${s ? row(s) : ""}</div>
    <div class="snote first mline">${master}</div>
    <div class="btns">
      <button class="btn acc" data-mods="add" ${lock || modsWork ? "disabled" : ""}>${ICON_PLUS}Add a mod…</button>
      <button class="btn" data-open="mods">${ICON_OPEN}Open folder</button>
      <span class="snote">${note || "Or drop a .dll, .asi or .zip on this page."}</span>
    </div>
  </section>`;
  const list = !modList
    ? `<p class="desc">${modsErr ? esc(modsErr) : "Reading the mods folders…"}</p>`
    : all.length
      ? `<div class="mods">${all.map(modRow).join("")}</div>`
      : `<p class="desc">No mods yet. Add one with <b>Add a mod…</b>, or drop its .dll, .asi or .zip here.</p>`;
  const where = modList?.folders.length
    ? `<p class="fine-list">Read from ${modList.folders.map((f) => `<b title="${esc(f.path)}">${esc(f.label)}</b>`).join(", ")}, in that order: of two mods with the same name, the first loads.</p>`
    : "";
  const mods = `<section class="card reveal" style="--i:2"><div class="ch"><div><h2>Installed</h2><p class="desc">A mod is a program that runs inside the game with the game's rights. Its SHA-256 identifies the exact file.</p></div>
      <button class="btn sm" data-mods="reload" ${modsWork ? "disabled" : ""}>${ICON_RESTART}Read again</button></div>
    ${list}${where}</section>`;
  return `${head}${top}${mods}`;
}

/** Runs a mod action: its buttons wait meanwhile, the list is read again after. */
async function modsDo<T>(say: string, f: () => Promise<T>): Promise<T> {
  if (modsWork) throw new Error("Another mod action is still running.");
  modsWork = say;
  render();
  try {
    return await f();
  } finally {
    modsWork = "";
    await loadMods();
    render();
  }
}

const findMod = (key: string) => modList?.mods.find((m) => modKey(m) === key);

async function modToggle(key: string) {
  const m = findMod(key);
  if (!m || m.managed || modsWork || modsLocked()) return;
  const enable = !m.enabled;
  await modsDo(enable ? "Turning on" : "Turning off", () => call("mods_set", { place: m.place, name: m.name, enable, companions: m.companions }))
    .then(() => toast(enable ? `${m.name} is on: it loads at the next start.` : `${m.name} is off: it waits in ${m.place === "install" ? "mods" : m.folder}\\disabled.`),
      (e) => toast(String(e), true));
}

async function modRemove(key: string) {
  const m = findMod(key);
  if (!m || m.managed || modsWork || modsLocked()) return;
  const files = [m.name, ...m.companions];
  await modal({
    icon: ICON_TRASH,
    title: `Remove ${m.name}?`,
    body: `<p>These go to the recycle bin, from where they can be put back:</p>
      <ul class="changes">${files.map((f) => `<li>${esc(f)}</li>`).join("")}</ul>
      <p class="fine">From ${esc(m.folder)}. Anything else the mod made elsewhere (its own settings or logs) stays.</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "remove", label: "Remove", kind: "acc" }],
    onAction: async (a, box) => {
      if (a !== "remove") return;
      if (modsLocked()) { modalError(box, "Close the game first, then remove the mod."); return false; }
      try {
        await modsDo("Removing", () => call("mods_remove", { place: m.place, name: m.name, enabled: m.enabled, companions: m.companions }));
        toast(`${m.name} is in the recycle bin.`);
      } catch (e) {
        modalError(box, String(e));
        return false;
      }
    },
  });
}

/** Adds the .dll, .asi or .zip at `path`: what it holds, its SHA-256 and a warning first, then only on an explicit yes. */
async function modAdd(path: string) {
  if (modsWork || modalOpen) return;
  if (modsLocked()) { toast("Close the game first, then add the mod.", true); return; }
  let plan: AddPlan;
  try {
    plan = await modsDo("Reading the mod", () => call<AddPlan>("mods_inspect", { path }));
  } catch (e) {
    toast(String(e), true);
    return;
  }
  const item = (i: AddItem) => i.isMod
    ? `<li><b>${esc(i.name)}</b>${i.version ? ` ${esc(i.version)}` : ""}${i.product ? ` · ${esc(i.product)}` : ""} · ${size(i.size)}<code class="hash">SHA-256 ${esc(i.sha256)}</code></li>`
    : `<li>${esc(i.name)}${i.folder ? `\\ (a folder, ${i.files} file${i.files === 1 ? "" : "s"})` : ` · ${size(i.size)}`}</li>`;
  const clash = (list: string[], how: string, where: string) => list.length ? `<p class="fine">${how}, it replaces in <b>${where}</b>: ${esc(list.join(", "))}.</p>` : "";
  const clashes = plan.conflictsOn.length || plan.conflictsOff.length;
  const added = await modal({
    icon: ICON_MOD,
    title: `Add ${plan.source}?`,
    body: `<p>It puts these into the mods folder:</p>
      <ul class="changes">${plan.items.map(item).join("")}</ul>
      <p class="warnbox">A mod is a program: it runs inside the game with the same rights as the game, so it can read, change and delete your files and send them anywhere. ViCity does not check what it does. Add it only if you trust where it came from, and compare the SHA-256 above with the one its author publishes.</p>
      ${clashes ? `${clash(plan.conflictsOn, "Added turned on", "mods")}${clash(plan.conflictsOff, "Added turned off", "mods\\disabled")}
        <label class="check"><input type="checkbox" id="m-replace"><i></i><span>Replace them (the old ones go to the recycle bin)</span></label>` : ""}
      <label class="check"><input type="checkbox" id="m-trust"><i></i><span>I understand the risk and trust this mod</span></label>
      <div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "off", label: "Add turned off" }, { id: "on", label: "Add and turn on", kind: "acc" }],
    onAction: async (a, box) => {
      if (a === "cancel") return;
      if (!box.querySelector<HTMLInputElement>("#m-trust")!.checked) { modalError(box, "Tick that you understand the risk first."); return false; }
      if (modsLocked()) { modalError(box, "Close the game first, then add the mod."); return false; }
      const enable = a === "on";
      const replace = !!box.querySelector<HTMLInputElement>("#m-replace")?.checked;
      try {
        await modsDo("Adding", () => call<string[]>("mods_add", { token: plan.token, enable, replace }));
        toast(enable ? `${plan.source} added and on: it loads at the next start.` : `${plan.source} added, turned off: turn it on in the list when you want it.`);
      } catch (e) {
        modalError(box, String(e));
        return false;
      }
    },
  });
  if (added !== "on" && added !== "off") call("mods_forget").catch(() => {});
}

async function modsAct(a: string) {
  if (a === "reload") return loadMods();
  if (a !== "add" || modsWork || modsLocked()) return;
  const path = demo
    ? "C:\\Users\\you\\Downloads\\FasterCars-1.2.zip"
    : await openDialog({ title: "Pick a mod", filters: [{ name: "Mod (.dll, .asi, .zip)", extensions: ["dll", "asi", "zip"] }] });
  if (typeof path === "string") await modAdd(path);
}

/** Files dropped on the window: added on the Mods page, one at a time. */
function modsDrop(paths: string[]) {
  if (page !== "mods" || !paths.length) return;
  if (paths.length > 1) toast("One mod at a time: the first is added.", true);
  modAdd(paths[0]);
}

// ---- Tune (see src-tauri/src/tune.rs) --------------------------------------------------------------------------

interface TuneRun { step: number; fps: number | null; lines: number; world: boolean; endedEarly: boolean; secs: number }
interface TuneProgress { target: number; step: number; steps: number; phase: string; secs: number; runs: TuneRun[] }
interface TuneOutcome { kept: number | null; fps: number | null; reached: boolean }
interface TuneReport {
  target: number; steps: number; runs: TuneRun[]; outcome: TuneOutcome; picks: [string, string][];
  stopped: boolean; failed: string | null; restoreProblems: string[]; file: string;
}
interface TuneState { running: boolean; progress: TuneProgress | null; last: TuneReport | null; recovered: string[] | null }

/** Tune's English texts, whole sentences with {0}-style places (for the translations to come). The steps are
 *  tune.rs STEPS, in the same order. */
const TUNE = {
  title: "Tune for a frame rate",
  desc: "A benchmark: the game starts and closes by itself up to 6 times (up to 25 minutes) to find the most world detail that holds the frame rate you pick on this PC. Nothing changes until you take the result.",
  button: "Tune for {0} fps",
  lastReached: "Last result for {1} fps: {0}.",
  lastClosest: "Last result for {0} fps (none held it): {1}.",
  lastNone: "Last result: no reading.",
  show: "Show result",
  askTitle: "Tune for {0} fps?",
  askBody: "This runs the game as a test, not to play. It starts and closes by itself up to 6 times (about 3 to 4 minutes each, so up to 25 minutes). Each time it presses through the menus, loads your save and turns the camera around the busiest view, to find the most world detail that holds {0} fps on this PC.",
  askPicture: "Your profile stays. The runs use 1080p with {0} at native size (anti-aliasing only), no frame rate cap and no frame generation.",
  askKeep: "ViCity first keeps a copy of your settings, your saves and the files a start changes, and puts them back afterwards, also when you stop it or the game crashes. The result is a suggestion: nothing changes until you take it.",
  askHands: "Don't touch the mouse, keyboard or controller until the result shows.",
  askStart: "Start Tune",
  cancel: "Cancel",
  running: "Tuning for {0} fps",
  stepLine: "Step {0} of up to {1}: {2}",
  copying: "Keeping a copy of your settings, saves and files",
  preparing: "Preparing the game",
  loading: "Loading into the world · {0}",
  measuring: "Measuring · {0} of {1} s",
  closing: "Closing the game",
  stopping: "Stopping: closing the game",
  restoring: "Putting your settings and files back",
  hands: "Don't touch the mouse, keyboard or controller: the game is being played by a script. Stop closes the game and puts everything back.",
  stop: "Stop",
  stopAsk: "Stop Tune? The game closes and your settings and files are put back. The steps measured so far are shown.",
  closeAsk: "Tune is running.\n\nStop it and close? The game closes and your settings and files are put back first.",
  runFps: "{0} fps",
  runReached: "{0} fps · holds {1}",
  runEnded: "No reading: the game closed after {0}",
  runNoWorld: "No reading: it did not get into the world",
  runFew: "No reading: too few frames measured",
  headReached: "Recommended: {0}",
  headClosest: "No step held {0} fps",
  headNone: "Nothing to recommend",
  headStopped: "Tune stopped",
  headFailed: "Tune could not finish",
  whyReached: "The most detailed step that held {0} fps ({1} fps measured). Steps go from the most detail to the least, and Tune stops at the first that holds the frame rate.",
  whyClosest: "Suggested, as the step that came closest: {0} ({1} fps). A lower frame rate, or a lower profile, leaves more headroom.",
  whyNone: "No run stayed in the world long enough to measure: the game may have closed, crashed or not loaded the save. The run logs (Tools › Logs) show why.",
  stoppedNote: "Stopped after {0} of up to {1} steps: the steps after it were not tried.",
  failedNote: "Tune ended there because the game did not start: {0}",
  changes: "Taking it sets these:",
  same: "Your settings already match it.",
  notApplied: "Nothing has been changed. The classic launcher saved Tune's result by itself; here it is yours to take or leave.",
  putBack: "Everything Tune changed while it ran was put back: your settings, saves and files are as they were.",
  notPutBack: "These could not be put back (a program may hold them). Until they are, Play and changes to settings, saves and mods wait, since putting them back would undo those. ViCity tries again at the next of these and when it next starts:",
  report: "The report is in {0}.",
  take: "Use these settings",
  close: "Close",
  taken1: "1 setting taken from Tune",
  takenN: "{0} settings taken from Tune",
  recovered: "A Tune that was cut short (the launcher closed during it) has been undone: your settings, saves and files are as they were before it.",
  recoveredBad: "A Tune that was cut short could not be undone completely. These are still as Tune left them. Until they are put back, Play and changes to settings, saves and mods wait; ViCity tries again at the next of these and when it next starts:",
  busyPlay: "Tune is running. Stop it first, or wait for its result.",
};
const TUNE_STEPS = [
  "The profile's detail",
  "Draw distance 0.75, grass 0.5",
  "Draw distance 0.75, grass 0.25, small objects 2",
  "Draw distance 0.5, grass 0.25, small objects 4",
  "As above, shadows and reflections medium",
  "As above, upscaler Quality (renders at 2/3 size)",
];
const TUNE_TARGETS = ["30", "40", "45", "50", "60", "75", "90", "120"];
const ICON_GAUGE = '<svg viewBox="0 0 24 24"><path d="M4.5 18a9 9 0 1 1 15 0"/><path d="M12 13.5l4-5"/><circle cx="12" cy="14" r="1.6"/></svg>';

let tuneTarget = "60";
/** Tune runs: how far it is. */
let tuneProg: TuneProgress | null = null;
/** The last answer, and whether it is open. */
let tuneRep: TuneReport | null = null;
let tuneView = false;
/** This window started the Tune that runs (its answer comes to `tuneStart`). */
let tuneCall = false;
let tuneStopping = false;

const stepName = (i: number) => TUNE_STEPS[i] ?? `#${i + 1}`;
const fps1 = (f: number) => f.toFixed(1);
const mmss = (secs: number) => `${Math.floor(secs / 60)}:${String(Math.floor(secs % 60)).padStart(2, "0")}`;

function runLine(r: TuneRun, target: number): string {
  if (r.fps !== null) return r.fps >= target ? fmt(TUNE.runReached, fps1(r.fps), target) : fmt(TUNE.runFps, fps1(r.fps));
  if (r.endedEarly) return fmt(TUNE.runEnded, mmss(r.secs));
  return r.world ? TUNE.runFew : TUNE.runNoWorld;
}

/** The runs as bars against the target (the target's line drawn across). */
function runBars(runs: TuneRun[], target: number, kept: number | null, live: number | null): string {
  const top = Math.max(target * 1.25, ...runs.map((r) => r.fps ?? 0)) || 1;
  const rows = runs.map((r) => {
    const w = r.fps ? Math.min(100, (r.fps / top) * 100) : 0;
    const tone = r.fps === null ? "none" : r.fps >= target ? "ok" : "low";
    return `<div class="trun ${r.step === kept ? "tkept" : ""}"><span class="tn">${r.step + 1}</span><div class="tb"><b>${esc(stepName(r.step))}</b>
      <div class="tbar ${tone}"><i style="--w:${w.toFixed(1)}%"></i><s style="--t:${((target / top) * 100).toFixed(1)}%"></s></div><small>${esc(runLine(r, target))}</small></div></div>`;
  });
  if (live !== null) rows.push(`<div class="trun live"><span class="tn">${live + 1}</span><div class="tb"><b>${esc(stepName(live))}</b><div class="tbar"><i class="run"></i><s style="--t:${((target / top) * 100).toFixed(1)}%"></s></div></div></div>`);
  return `<div class="truns">${rows.join("")}</div>`;
}

function phaseLine(p: TuneProgress): string {
  switch (p.phase) {
    case "copying": return TUNE.copying;
    case "preparing": return TUNE.preparing;
    case "loading": return fmt(TUNE.loading, mmss(p.secs));
    case "measuring": return fmt(TUNE.measuring, Math.min(p.secs, 100), 100);
    case "closing": return TUNE.closing;
    case "stopping": return TUNE.stopping;
    case "restoring": return TUNE.restoring;
    default: return p.phase;
  }
}

/** The settings Tune's answer changes from what is set now. */
function tuneDiff(r: TuneReport): [string, string][] {
  return r.picks.filter(([k, v]) => !same(values[k] ?? DEFAULTS[k] ?? "", v));
}

function tuneHead(r: TuneReport): [string, string] {
  const o = r.outcome;
  if (o.kept === null) return [r.failed ? TUNE.headFailed : r.stopped ? TUNE.headStopped : TUNE.headNone, TUNE.whyNone];
  if (o.reached) return [fmt(TUNE.headReached, stepName(o.kept)), fmt(TUNE.whyReached, r.target, fps1(o.fps ?? 0))];
  return [fmt(TUNE.headClosest, r.target), fmt(TUNE.whyClosest, stepName(o.kept), fps1(o.fps ?? 0))];
}

/** The window over the page while Tune runs (it cannot be closed: Stop ends Tune), then its answer. */
function tuneLayer(): string {
  if (tuneProg) {
    const p = tuneProg;
    const live = ["preparing", "loading", "measuring", "closing", "stopping"].includes(p.phase) && !p.runs.some((r) => r.step === p.step) ? p.step : null;
    const frac = p.phase === "measuring" ? Math.min(1, p.secs / 100) : 0;
    const pct = ((Math.min(p.runs.length, p.steps) + (live !== null ? frac : 0)) / p.steps) * 100;
    return `<div class="modal-wrap tune-wrap"><div class="modal wide tune" role="dialog" aria-modal="true" aria-labelledby="t-title">
      <div class="mi">${ICON_GAUGE}</div><h2 id="t-title">${esc(fmt(TUNE.running, p.target))}</h2>
      <p class="tstep">${esc(fmt(TUNE.stepLine, Math.min(p.step + 1, p.steps), p.steps, stepName(p.step)))}</p>
      <div class="snote first"><span class="dot busy"></span>${esc(tuneStopping && p.phase !== "restoring" ? TUNE.stopping : phaseLine(p))}</div>
      <div class="track tune-track"><i style="--p:${pct.toFixed(1)}%"></i></div>
      ${p.runs.length || live !== null ? runBars(p.runs, p.target, null, live) : ""}
      <p class="warnbox">${esc(TUNE.hands)}</p>
      <div class="actions"><button class="btn" data-tune="stop" ${tuneStopping || p.phase === "restoring" ? "disabled" : ""}>${ICON_STOP}${esc(TUNE.stop)}</button></div>
    </div></div>`;
  }
  if (!tuneRep || !tuneView) return "";
  const r = tuneRep;
  const [head, why] = tuneHead(r);
  const diff = tuneDiff(r);
  const rows = diff.map(([k, v]) => `<li><b>${esc(labelOf(k))}</b>: ${esc(shown(k, unstar(values[k] ?? DEFAULTS[k] ?? "")))} → ${esc(v)}</li>`).join("");
  const notes = [
    r.stopped ? `<p>${esc(fmt(TUNE.stoppedNote, r.runs.length, r.steps))}</p>` : "",
    r.failed ? `<p class="warnbox">${esc(fmt(TUNE.failedNote, r.failed))}</p>` : "",
  ].join("");
  const put = r.restoreProblems.length
    ? `<div class="warnbox"><p>${esc(TUNE.notPutBack)}</p><ul class="changes">${r.restoreProblems.map((x) => `<li>${esc(x)}</li>`).join("")}</ul></div>`
    : `<p class="fine">${esc(TUNE.putBack)}</p>`;
  const take = r.picks.length
    ? `${diff.length ? `<p>${esc(TUNE.changes)}</p><ul class="changes">${rows}</ul>` : `<p>${esc(TUNE.same)}</p>`}<p class="fine">${esc(TUNE.notApplied)}</p>`
    : "";
  return `<div class="modal-wrap tune-wrap" data-tune-bg><div class="modal wide tune" role="dialog" aria-modal="true" aria-labelledby="t-title">
    <div class="mi">${ICON_GAUGE}</div><h2 id="t-title">${esc(head)}</h2>
    <p>${esc(why)}</p>${notes}
    ${r.runs.length ? runBars(r.runs, r.target, r.outcome.kept, null) : ""}
    ${take}${put}
    ${r.file ? `<p class="fine">${esc(fmt(TUNE.report, r.file))}</p>` : ""}
    <div class="actions">${r.file ? `<button class="btn lead" data-tune="logs">${ICON_FOLDER}Logs</button>` : ""}<button class="btn" data-tune="close">${esc(TUNE.close)}</button>${diff.length ? `<button class="btn acc" data-tune="take">${esc(TUNE.take)}</button>` : ""}</div>
  </div></div>`;
}

/** Home's card: the frame rate to tune for, and the last answer. */
function tuneCard(i: number): string {
  const can = ready() && !running && !starting() && !compiling && !tuneProg;
  const seg = `<div class="seg tseg" style="--n:${TUNE_TARGETS.length};--i:${TUNE_TARGETS.indexOf(tuneTarget)}"><span class="thumb"></span>${TUNE_TARGETS.map((t) => `<button class="${t === tuneTarget ? "on" : ""}" data-tune-fps="${t}">${t}</button>`).join("")}</div>`;
  let last = "";
  if (tuneRep && !tuneView) {
    const o = tuneRep.outcome;
    const text = o.kept === null ? TUNE.lastNone : o.reached ? fmt(TUNE.lastReached, stepName(o.kept), tuneRep.target) : fmt(TUNE.lastClosest, tuneRep.target, stepName(o.kept));
    last = `<div class="tlast"><span class="dot ${o.reached ? "calm" : "warn calm"}"></span><span>${esc(text)}</span><button class="btn sm" data-tune="show">${esc(TUNE.show)}</button></div>`;
  }
  return `<section class="card reveal" style="--i:${i}">
    <div class="ch"><div><h2>${esc(TUNE.title)}</h2><p class="desc">${esc(TUNE.desc)}</p></div></div>
    <div class="tune-row">${seg}<button class="btn acc" data-tune="start" ${can ? "" : "disabled"}>${ICON_GAUGE}${esc(fmt(TUNE.button, tuneTarget))}</button></div>
    ${last}
  </section>`;
}

async function tuneStart() {
  if (tuneProg || !ready() || running || starting() || compiling || modalOpen) return;
  const target = +tuneTarget;
  const go = await modal({
    icon: ICON_GAUGE,
    title: fmt(TUNE.askTitle, target),
    body: `<p>${esc(fmt(TUNE.askBody, target))}</p><p>${esc(fmt(TUNE.askPicture, boot.hardware.rtx ? "DLSS" : "FSR"))}</p>
      <p class="fine">${esc(TUNE.askKeep)}</p><p class="warnbox">${esc(TUNE.askHands)}</p>`,
    buttons: [{ id: "cancel", label: TUNE.cancel }, { id: "go", label: TUNE.askStart, kind: "acc" }],
  });
  if (go !== "go" || tuneProg || running || starting()) return;
  await flush();
  tuneCall = true;
  tuneStopping = false;
  tuneRep = null;
  tuneView = false;
  tuneProg = { target, step: 0, steps: TUNE_STEPS.length, phase: "copying", secs: 0, runs: [] };
  render();
  try {
    const r = demo ? demoTune("done") : await call<TuneReport>("tune_start", { target });
    tuneRep = r;
    tuneView = true;
  } catch (e) {
    toast(String(e), true);
  } finally {
    tuneCall = false;
    tuneProg = null;
    tuneStopping = false;
    // Tune put the settings back as they were: the window shows the saved ones.
    const fresh = await call<Boot>("boot").catch(() => null);
    if (fresh) for (const [k, v] of Object.entries(fresh.settings)) if (!(k in pending)) values[k] = v;
    render();
  }
}

async function tuneStop() {
  if (!tuneProg || tuneStopping) return;
  if (!(await ask(TUNE.stopAsk, { title: "ViCity", kind: "warning" }).catch(() => false))) return;
  tuneStopping = true;
  render();
  await call("tune_stop").catch(() => {});
}

function tuneTake() {
  if (!tuneRep) return;
  const diff = tuneDiff(tuneRep);
  for (const [k, v] of diff) set(k, v);
  toast(diff.length === 1 ? TUNE.taken1 : fmt(TUNE.takenN, diff.length));
  tuneView = false;
  render();
}

function tuneAct(a: string) {
  if (a === "start") tuneStart();
  else if (a === "stop") tuneStop();
  else if (a === "take") tuneTake();
  else if (a === "show") { tuneView = true; render(); }
  else if (a === "close") { tuneView = false; render(); }
  else if (a === "logs") openFolder("logs");
}

/** The Tune layer brought in line with the state, and its buttons wired. */
function renderTune() {
  const host = $("#tune");
  const html = tuneLayer();
  if (!html) {
    if (host.firstChild) host.innerHTML = "";
    return;
  }
  const fresh = !host.firstElementChild;
  patch(host, html);
  host.querySelectorAll<HTMLButtonElement>("[data-tune]").forEach((b) => (b.onclick = () => tuneAct(b.dataset.tune!)));
  const bg = host.querySelector<HTMLElement>("[data-tune-bg]");
  if (bg) bg.onpointerdown = (e) => { if (e.target === bg) tuneAct("close"); };
  if (fresh) (host.querySelector<HTMLElement>(".btn.acc") ?? host.querySelector<HTMLElement>(".actions .btn:last-child"))?.focus();
}

/** Where Tune is (a window opened again while it runs), and a Tune cut short that was undone at this start. */
async function tuneSync(first: boolean) {
  const st = await call<TuneState>("tune_state").catch(() => null);
  if (!st) return;
  if (st.running && !tuneProg) tuneProg = st.progress ?? { target: +tuneTarget, step: 0, steps: TUNE_STEPS.length, phase: "copying", secs: 0, runs: [] };
  if (!st.running && tuneProg && !tuneCall) {
    tuneProg = null;
    tuneStopping = false;
    if (st.last) { tuneRep = st.last; tuneView = true; }
  }
  if (first && st.last && !tuneRep) {
    tuneRep = st.last;
    // The dev preview's ?demo=tune-done (and the other answers) shows the answer itself.
    tuneView = demo;
  }
  render();
  if (first && st.recovered) {
    if (!st.recovered.length) toast(TUNE.recovered);
    else await modal({
      icon: ICON_CRASH, title: TUNE.headFailed,
      body: `<p>${esc(TUNE.recoveredBad)}</p><ul class="changes">${st.recovered.map((x) => `<li>${esc(x)}</li>`).join("")}</ul>`,
      buttons: [{ id: "ok", label: TUNE.close, kind: "acc" }],
    });
  }
}

/** Made-up answers for the dev preview (`?demo=tune-running`, tune-stopped, tune-done, tune-none, tune-failed). */
function demoTune(kind: string): TuneReport {
  const run = (step: number, fps: number | null, more: Partial<TuneRun> = {}): TuneRun => ({ step, fps, lines: fps ? 22 : 3, world: true, endedEarly: false, secs: 214, ...more });
  const picks = (step: number): [string, string][] => {
    const p: [string, string][] = [["DetailPreset", "Profile"], ["D_texture_detail", "Profile"], ["Resolution", "1080p"], ["Upscaler", demoBoot.hardware.rtx ? "DLSS" : "FSR"], ["UpscaleQuality", "Native"]];
    if (step >= 1) p.push(["D_lod_scale", step >= 3 ? "0.5" : "0.75"], ["D_grass_lod", step >= 2 ? "0.25" : "0.5"]);
    if (step >= 2) p.push(["D_small_cull_threshold", step >= 3 ? "4" : "2"]);
    p.push(["FrameRate", "60"]);
    return p;
  };
  const file = "D:\\Games\\ViCity\\logs\\tune-20261210-221500.txt";
  const base = { target: 60, steps: 6, restoreProblems: [] as string[], file, failed: null as string | null, stopped: false };
  if (kind === "stopped") return { ...base, runs: [run(0, 41.2), run(1, 47.9)], outcome: { kept: 1, fps: 47.9, reached: false }, picks: picks(1), stopped: true };
  if (kind === "none") return { ...base, runs: [run(0, null, { endedEarly: true, secs: 131 }), run(1, null, { world: false, secs: 420 })], outcome: { kept: null, fps: null, reached: false }, picks: [] };
  if (kind === "failed") return { ...base, runs: [run(0, 52.4)], outcome: { kept: 0, fps: 52.4, reached: false }, picks: picks(0), failed: "Windows did not let jaxe.exe start (Access is denied.). If a security prompt or your antivirus asked about jaxe.exe, allow it, then press Play again.", restoreProblems: ["D:\\Games\\ViCity\\bin\\winmm.dll: The process cannot access the file because it is being used by another process."] };
  return { ...base, runs: [run(0, 44.8), run(1, 53.1), run(2, 61.7)], outcome: { kept: 2, fps: 61.7, reached: true }, picks: picks(2) };
}

// ---- shell ------------------------------------------------------------------------

const NAV = [
  { id: "play", name: "Home", icon: '<path d="M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"/>' },
  { id: "graphics", name: "Graphics", icon: '<rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8M12 17v4"/>' },
  { id: "detail", name: "Detail", icon: '<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>' },
  { id: "saves", name: "Saves", icon: '<path d="M5 3h11l3 3v13a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M7 3v5h8V3M7 21v-7h10v7"/>' },
  { id: "mods", name: "Mods", icon: '<path d="M10 3h4v3a2 2 0 1 0 4 0V3h3v7h-3a2 2 0 1 0 0 4h3v7h-7v-3a2 2 0 1 0-4 0v3H3v-7h3a2 2 0 1 0 0-4H3V3z"/>' },
  { id: "system", name: "System", icon: '<rect x="4" y="4" width="16" height="16" rx="2"/><rect x="9" y="9" width="6" height="6"/><path d="M9 1v3M15 1v3M9 20v3M15 20v3M20 9h3M20 14h3M1 9h3M1 14h3"/>' },
  { id: "setup", name: "PC setup", icon: '<path d="M3 12h4l3-8 4 16 3-8h4"/>' },
  { id: "tools", name: "Tools", icon: '<path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.6 2.6-2.4-.6-.6-2.4z"/>' },
];

function shell() {
  $("#app").innerHTML = `
  <header class="bar" data-tauri-drag-region>
    ${logo("bar")}
    <span class="brand" data-tauri-drag-region>ViCity</span>
    <span class="spacer" data-tauri-drag-region></span>
    <div class="win">
      <button id="w-min" title="Minimize"><svg viewBox="0 0 12 12"><path d="M2 6h8"/></svg></button>
      <button id="w-max" title="Maximize"><svg viewBox="0 0 12 12"><rect x="2.5" y="2.5" width="7" height="7" rx="1"/></svg></button>
      <button id="w-close" class="x" title="Close"><svg viewBox="0 0 12 12"><path d="M3 3l6 6M9 3l-6 6"/></svg></button>
    </div>
  </header>
  <nav class="rail">
    <div class="navs"><span class="pill"></span>
      ${NAV.map((n) => `<button class="nav" data-page="${n.id}"><svg viewBox="0 0 24 24">${n.icon}</svg><span>${n.name}</span></button>`).join("")}
    </div>
    <span class="grow"></span>
    <div id="launch"></div>
  </nav>
  <main id="main"></main>
  <div class="toast" id="toast"></div>
  <div id="tune"></div>
  <div id="layer"></div>`;
  $("#w-min").onclick = () => !demo && getCurrentWindow().minimize();
  $("#w-max").onclick = () => !demo && getCurrentWindow().toggleMaximize();
  $("#w-close").onclick = async () => {
    // Closing ends a compile that runs (else jaxe.exe would go on with no window): asked first.
    if (compiling && !(await ask(STOP_ASK, { title: "ViCity", kind: "warning" }).catch(() => false))) return;
    if (updStep && !(await ask(UPDATE_ASK, { title: "ViCity", kind: "warning" }).catch(() => false))) return;
    // Closing stops Tune first: its game closes and everything is put back, then the launcher closes.
    if (tuneProg) {
      if (!(await ask(TUNE.closeAsk, { title: "ViCity", kind: "warning" }).catch(() => false))) return;
      tuneStopping = true;
      render();
    }
    await flush();
    if (!demo) getCurrentWindow().close();
  };
  document.querySelectorAll<HTMLButtonElement>(".nav").forEach((b) => (b.onclick = () => go(b.dataset.page!)));
  // The rail's community buttons and Check updates (Play has its own handler).
  $("#launch").addEventListener("click", (e) => {
    const b = (e.target as Element).closest<HTMLButtonElement>("[data-link], [data-rail-upd]");
    if (!b || b.disabled) return;
    if (b.dataset.link) setupLink(b.dataset.link);
    else railCheck();
  });
  $("#main").addEventListener("scroll", () => { closeMenu(); hideTip(true); }, { passive: true });
  paintLook();
}

// ---- rendering: the page is rebuilt as text and the live DOM brought in line with it,
// so what stays stays (its CSS transitions run) and only what is new animates in.

const LIVE = ["--mx", "--my"];

function morph(from: Node, to: Node) {
  const fe = from as Element;
  const te = to as Element;
  if (from.nodeType !== to.nodeType || from.nodeName !== to.nodeName || (from.nodeType === 1 && fe.getAttribute("data-k") !== te.getAttribute("data-k"))) {
    from.parentNode!.replaceChild(to, from);
    return;
  }
  if (from.nodeType !== 1) {
    if (from.nodeValue !== to.nodeValue) from.nodeValue = to.nodeValue;
    return;
  }
  // A slider being dragged keeps its place and its label until it is let go.
  if (fe.classList.contains("slider") && fe.contains(document.activeElement)) return;
  // The pointer's light on a card is set live, not by the template: kept.
  const style = (fe as HTMLElement).style;
  const live = style ? LIVE.map((p) => [p, style.getPropertyValue(p)]).filter(([, v]) => v) : [];
  for (const a of [...fe.attributes]) if (!te.hasAttribute(a.name)) fe.removeAttribute(a.name);
  for (const a of [...te.attributes]) if (fe.getAttribute(a.name) !== a.value) fe.setAttribute(a.name, a.value);
  for (const [p, v] of live) if (!style.getPropertyValue(p)) style.setProperty(p, v);
  // A text box being typed in keeps what is typed.
  if (fe instanceof HTMLInputElement && fe !== document.activeElement && fe.value !== (te as HTMLInputElement).value) fe.value = (te as HTMLInputElement).value;
  const a = [...from.childNodes];
  const b = [...to.childNodes];
  b.forEach((n, i) => (i < a.length ? morph(a[i], n) : from.appendChild(n)));
  for (let i = b.length; i < a.length; i++) from.removeChild(a[i]);
}

function patch(host: HTMLElement, html: string) {
  if (!host.firstElementChild) {
    host.innerHTML = html;
    return;
  }
  const t = document.createElement("div");
  t.innerHTML = html;
  morph(host.firstElementChild, t.firstElementChild!);
}

let shownPage = "";
let entered = 0;

function render() {
  document.querySelectorAll<HTMLButtonElement>(".nav").forEach((b) => {
    b.classList.toggle("on", b.dataset.page === page);
    // A newer release: a dot on Tools until it is installed.
    b.classList.toggle("news", b.dataset.page === "tools" && !!upd?.newer);
  });
  movePill();
  patch($("#launch"), launch());
  const p = $<HTMLButtonElement>("#play");
  p.onclick = p.hasAttribute("data-pick") ? pickFolder : doPlay;
  const m = $("#main");
  const fresh = shownPage !== page || !m.firstElementChild;
  if (fresh) {
    shownPage = page;
    closeMenu();
    hideTip(true);
    entered = performance.now();
  }
  const body = page === "play" ? playPage() : page === "tools" ? toolsPage() : page === "saves" ? savesPage() : page === "setup" ? setupPage() : page === "mods" ? modsPage() : settingsPage(page);
  // The page-enter animation runs once; a render while it runs keeps the class so it is not cut short.
  const html = `<div class="page ${performance.now() - entered < 1600 ? "enter" : ""}">${body}</div>`;
  if (fresh) {
    m.innerHTML = html;
    m.scrollTop = 0;
  } else patch(m, html);
  // The tip's row may have been rebuilt, or its button be something else now (Play turned Preparing).
  if (tip && (!tip.for.isConnected || !tip.for.hasAttribute("data-tip"))) hideTip(true);
  wire(m);
  renderTune();
}

function movePill() {
  const on = document.querySelector<HTMLElement>(".nav.on");
  const pill = document.querySelector<HTMLElement>(".pill");
  if (on && pill) pill.style.transform = `translateY(${on.offsetTop}px)`;
}

/** The ambient motion rests while the game runs or the window is not in front (it costs GPU time). */
function rest() {
  // The compile takes every CPU core: the window keeps still meanwhile, too.
  document.documentElement.classList.toggle("idle", running || !!compiling || document.hidden || !document.hasFocus());
}

function go(id: string) {
  if (id === page) return;
  page = id;
  render();
  if (id === "saves") loadSaves();
  if (id === "setup" && !checks) loadChecks();
  if (id === "mods") loadMods();
  if (id === "tools") loadDownloads();
}

function wire(m: HTMLElement) {
  m.querySelectorAll<HTMLElement>(".seg").forEach((seg) =>
    seg.querySelectorAll<HTMLButtonElement>("button").forEach((b) => (b.onclick = () => { set(seg.dataset.key!, b.dataset.v!); render(); })),
  );
  m.querySelectorAll<HTMLButtonElement>("[data-dd]").forEach((b) => {
    b.onclick = () => openMenu(b);
    b.onkeydown = (e) => { if (!menu && (e.key === "ArrowDown" || e.key === "ArrowUp")) { e.preventDefault(); e.stopPropagation(); openMenu(b); } };
  });
  m.querySelectorAll<HTMLInputElement>("input[type=range]").forEach((r) => {
    const s = findSetting(r.dataset.key!)!;
    r.oninput = () => {
      r.style.setProperty("--p", `${(+r.value / (s.choices!.length - 1)) * 100}%`);
      r.nextElementSibling!.textContent = optLabel(s, s.choices![+r.value]);
    };
    r.onchange = () => { set(s.key, s.choices![+r.value]); render(); };
  });
  m.querySelectorAll<HTMLInputElement>("input.text").forEach((t) => (t.onchange = () => { set(t.dataset.key!, t.value.trim()); render(); }));
  m.querySelectorAll<HTMLButtonElement>("[data-profile]").forEach((b) => (b.onclick = () => { set("Profile", b.dataset.profile!); render(); }));
  m.querySelectorAll<HTMLButtonElement>("[data-open]").forEach((b) => (b.onclick = () => openFolder(b.dataset.open!)));
  m.querySelectorAll<HTMLButtonElement>("[data-rec]").forEach((b) => (b.onclick = () => recAct(b.dataset.rec!)));
  m.querySelectorAll<HTMLButtonElement>("[data-compile]").forEach((b) => (b.onclick = () => compileShaders(b.dataset.compile === "1")));
  m.querySelectorAll<HTMLButtonElement>("[data-stop-compile]").forEach((b) => (b.onclick = stopCompile));
  m.querySelectorAll<HTMLButtonElement>("[data-act]").forEach((b) => (b.onclick = () => act(b.dataset.act!)));
  m.querySelectorAll<HTMLButtonElement>("[data-pick]").forEach((b) => (b.onclick = pickFolder));
  m.querySelectorAll<HTMLButtonElement>("[data-files]").forEach((b) => (b.onclick = () => (b.dataset.files === "stop" ? stopFullCheck() : fullFilesCheck())));
  m.querySelectorAll<HTMLButtonElement>("[data-saves]").forEach((b) => (b.onclick = () => savesAct(b.dataset.saves!)));
  m.querySelectorAll<HTMLButtonElement>("[data-restore]").forEach((b) => (b.onclick = () => {
    const [kind, ...id] = b.dataset.restore!.split(":");
    restoreBackup(kind, id.join(":"));
  }));
  m.querySelectorAll<HTMLButtonElement>("[data-delete]").forEach((b) => (b.onclick = () => deleteBackup(b.dataset.delete!)));
  m.querySelectorAll<HTMLButtonElement>("[data-mods]").forEach((b) => (b.onclick = () => modsAct(b.dataset.mods!)));
  m.querySelectorAll<HTMLButtonElement>("[data-mod-sw]").forEach((b) => (b.onclick = () => modToggle(b.dataset.modSw!)));
  m.querySelectorAll<HTMLButtonElement>("[data-mod-rm]").forEach((b) => (b.onclick = () => modRemove(b.dataset.modRm!)));
  // The info mark opens and closes its explanation on a click or a tap, too.
  m.querySelectorAll<HTMLButtonElement>(".info").forEach((b) => (b.onclick = () => {
    const t = b.closest<HTMLElement>("[data-tip]");
    if (!t) return;
    if (tip?.for === t) hideTip();
    else showTip(t);
  }));
  m.querySelectorAll<HTMLButtonElement>("[data-upd]").forEach((b) => (b.onclick = () => {
    const a = b.dataset.upd;
    if (a === "check") checkUpdates();
    else if (a === "install") installUpdate();
    else if (a === "back") goBack();
    else if (a === "page") call("update_page").catch((e) => toast(String(e), true));
  }));
  m.querySelectorAll<HTMLButtonElement>("[data-setup-link]").forEach((b) => (b.onclick = () => setupLink(b.dataset.setupLink!)));
  m.querySelectorAll<HTMLButtonElement>("[data-setup-fix]").forEach((b) => (b.onclick = () => setupFix(b.dataset.setupFix!)));
  m.querySelectorAll<HTMLButtonElement>("[data-setup-run]").forEach((b) => (b.onclick = () => loadChecks()));
  m.querySelectorAll<HTMLButtonElement>("[data-pslot]").forEach((b) => (b.onclick = () => slotAct(b.dataset.pslot!)));
  m.querySelectorAll<HTMLButtonElement>("[data-set]").forEach((b) => (b.onclick = () => {
    const a = b.dataset.set;
    if (a === "export") exportSettings();
    else if (a === "import") importSettings();
    else if (a === "resetall") resetAllSettings();
    else if (a === "resetgame") resetGameSettings();
  }));
  m.querySelectorAll<HTMLButtonElement>("[data-cachedir]").forEach((b) => (b.onclick = moveCache));
  m.querySelectorAll<HTMLButtonElement>("[data-dl]").forEach((b) => (b.onclick = () => getDownload(b.dataset.dl!)));
  m.querySelectorAll<HTMLButtonElement>("[data-look]").forEach((b) => (b.onclick = (e) => setLook(b.dataset.look!, e.clientX, e.clientY)));
  m.querySelectorAll<HTMLButtonElement>("[data-tune]").forEach((b) => (b.onclick = () => tuneAct(b.dataset.tune!)));
  m.querySelectorAll<HTMLButtonElement>("[data-tune-fps]").forEach((b) => (b.onclick = () => { tuneTarget = b.dataset.tuneFps!; render(); }));
  const reset = m.querySelector<HTMLButtonElement>("#reset-page");
  if (reset) reset.onclick = () => {
    const p = PAGES.find((x) => x.id === page)!;
    // The language stays, as in the classic launcher's Reset tab.
    for (const g of p.groups) for (const r of g.rows) if (r.key !== "Language") set(r.key, DEFAULTS[r.key] ?? "");
    render();
    toast(t("page.reset.done", { page: t(`page.${p.id}.title`) }));
  };
}

/** The pointer's light on cards. */
function pointer(e: PointerEvent) {
  const card = (e.target as Element).closest?.<HTMLElement>(".card, .tool");
  if (!card) return;
  const r = card.getBoundingClientRect();
  card.style.setProperty("--mx", `${e.clientX - r.left}px`);
  card.style.setProperty("--my", `${e.clientY - r.top}px`);
}

async function openFolder(which: string) {
  const extra = which === "game" ? values.GameDir : which === "cache" ? values.CacheDir : undefined;
  try { await call("open_folder", { which, extra }); } catch (e) { toast(String(e), true); }
}

async function act(a: string) {
  if (a.startsWith("open:")) return openFolder(a.slice(5));
  if (a.startsWith("go:")) return go(a.slice(3));
  if (a.startsWith("mods:")) return modsAct(a.slice(5));
  if (a === "feedback") return feedback();
  if (a === "savelogs") return saveLogs();
  if (a === "tester") return testerKey();
  if (a === "launchinfo") return copyLaunchInfo();
  if (a === "switches") return switchesGuide();
  if (a === "controls") return controlsGuide();
  if (a === "changelog") return changelog();
  if (a === "amd") return openAmdSoftware();
}

// ---- dialogs ------------------------------------------------------------------

interface ModalButton { id: string; label: string; kind?: "acc" | "lead" }
interface ModalOpts {
  icon?: string;
  /** A guide or a list: a wider dialog. */
  wide?: boolean;
  title: string;
  /** HTML (texts in it escaped by the caller). */
  body: string;
  buttons: ModalButton[];
  /** Wires the body's fields once it is shown. */
  onOpen?: (box: HTMLElement) => void;
  /** Typed text a click beside the dialog must not throw away. */
  dirty?: (box: HTMLElement) => boolean;
  /** A button pressed: false keeps the dialog open (a check failed, a send went wrong). */
  onAction?: (id: string, box: HTMLElement) => Promise<boolean | void> | boolean | void;
}
let modalOpen = false;

/** A dialog in the launcher's own look. The pressed button's id, or null (Esc, a click beside it, or another
 *  dialog already open: one at a time). */
function modal(o: ModalOpts): Promise<string | null> {
  if (modalOpen) return Promise.resolve(null);
  return new Promise((resolve) => {
    const before = document.activeElement as HTMLElement | null;
    hideTip(true);
    closeMenu();
    const wrap = document.createElement("div");
    wrap.className = "modal-wrap";
    wrap.innerHTML = `<div class="modal ${o.wide ? "wide" : ""}" role="dialog" aria-modal="true" aria-labelledby="m-title">
      ${o.icon ? `<div class="mi">${o.icon}</div>` : ""}<h2 id="m-title">${esc(o.title)}</h2>${o.body}
      <div class="actions">${o.buttons.map((b) => `<button class="btn ${b.kind ?? ""}" data-m="${b.id}">${esc(b.label)}</button>`).join("")}</div></div>`;
    document.body.append(wrap);
    modalOpen = true;
    const box = wrap.querySelector<HTMLElement>(".modal")!;
    // A click on its text keeps the focus in the dialog (else it goes to the page behind, and its keys with it).
    box.tabIndex = -1;
    let busy = false;
    const done = (v: string | null) => {
      document.removeEventListener("keydown", key, true);
      wrap.classList.add("out");
      setTimeout(() => wrap.remove(), reduced ? 0 : 160);
      modalOpen = false;
      before?.focus?.();
      resolve(v);
    };
    // Keys stay in the dialog (F5, the page's digits): Esc closes it, Tab goes round its own fields. Keys on its
    // fields reach them first (Enter in the key field) and stop at the dialog; keys from outside it stop at once.
    const handle = (e: KeyboardEvent) => {
      // The browser's own reload (F5, Ctrl+R) would end the launcher's page, the dialog and a send with it.
      if (e.key === "F5" || (e.ctrlKey && (e.key === "r" || e.key === "R"))) { e.preventDefault(); return; }
      if (e.key === "Escape") { e.preventDefault(); if (!busy) done(null); return; }
      if (e.key !== "Tab") return;
      const f = [...box.querySelectorAll<HTMLElement>("button:not(:disabled), textarea, input")];
      if (!f.length) return;
      const i = f.indexOf(document.activeElement as HTMLElement);
      const next = e.shiftKey ? (i <= 0 ? f.length - 1 : i - 1) : (i === f.length - 1 ? 0 : i + 1);
      e.preventDefault();
      f[next].focus();
    };
    const key = (e: KeyboardEvent) => {
      if (wrap.contains(e.target as Node)) return;
      e.stopPropagation();
      handle(e);
    };
    document.addEventListener("keydown", key, true);
    wrap.addEventListener("keydown", (e) => { e.stopPropagation(); handle(e); });
    wrap.addEventListener("pointerdown", (e) => { if (e.target === wrap && !busy && !o.dirty?.(box)) done(null); });
    box.querySelectorAll<HTMLButtonElement>("[data-m]").forEach((b) => (b.onclick = async () => {
      if (busy) return;
      if (o.onAction) {
        busy = true;
        box.classList.add("busy");
        let keep: boolean | void;
        try { keep = await o.onAction(b.dataset.m!, box); } finally { busy = false; box.classList.remove("busy"); }
        if (keep === false) return;
      }
      done(b.dataset.m!);
    }));
    o.onOpen?.(box);
    (box.querySelector<HTMLElement>("textarea, input.text") ?? box.querySelector<HTMLElement>(".btn.acc") ?? box.querySelector<HTMLElement>(".btn"))?.focus();
  });
}

/** Shows `text` as the dialog's error line (or clears it). */
function modalError(box: HTMLElement, text: string) {
  const e = box.querySelector<HTMLElement>(".err");
  if (e) { e.textContent = text; e.classList.toggle("on", !!text); }
}

const PRIVACY = "Your user name, the PC's name and network addresses are taken out.";

async function feedback() {
  if (modalOpen) return;
  await flush();
  await modal({
    icon: ICON_CHAT,
    title: "Send feedback",
    body: `<p>What happened, or what would you like? English if you can. It goes to the developers with jaxe's version and this PC's graphics card, processor and memory.</p>
      <p class="fine">Nothing private, please: there is no reply.</p>
      <textarea id="fb-text" maxlength="1500" placeholder="The game crashes when\u2026 / I'd like\u2026 / Works great on\u2026"></textarea>
      <div class="under"><label class="check"><input type="checkbox" id="fb-logs" checked><i></i><span>Attach the newest logs and settings</span></label><span class="count" id="fb-count">0 / 1500</span></div>
      <p class="fine">${esc(PRIVACY)}</p><div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "send", label: "Send", kind: "acc" }],
    dirty: (box) => !!box.querySelector<HTMLTextAreaElement>("#fb-text")?.value.trim(),
    onOpen: (box) => {
      const t = box.querySelector<HTMLTextAreaElement>("#fb-text")!;
      const c = box.querySelector<HTMLElement>("#fb-count")!;
      t.oninput = () => { c.textContent = `${t.value.length} / 1500`; modalError(box, ""); };
    },
    onAction: async (id, box) => {
      if (id !== "send") return;
      const words = box.querySelector<HTMLTextAreaElement>("#fb-text")!.value.trim();
      if (words.length < 10) { modalError(box, "Write a few words first."); box.querySelector<HTMLElement>("#fb-text")!.focus(); return false; }
      const btn = box.querySelector<HTMLButtonElement>('[data-m="send"]')!;
      btn.textContent = "Sending\u2026";
      try {
        toast(await call<string>("send_report", { kind: "feedback", message: words, withLogs: box.querySelector<HTMLInputElement>("#fb-logs")!.checked }));
      } catch (e) {
        btn.textContent = "Try again";
        modalError(box, String(e));
        return false;
      }
    },
  });
}

async function saveLogs() {
  try {
    const path = await call<string>("save_logs");
    toast(`Logs saved to your desktop: ${path.split(/[\\/]/).pop()}. Attach that zip to your report.`);
  } catch (e) {
    toast(String(e), true);
  }
}

async function testerKey() {
  if (modalOpen) return;
  await flush();
  const has = !!(values.TesterKey ?? "").trim();
  await modal({
    icon: ICON_KEY,
    title: "Tester key",
    body: `<p>Only if the developers gave you one: paste your tester key (it starts with jxt_). Reports from this PC then go with it, in full and with your tester name.</p>
      <p class="fine">${has ? "A tester key is set on this PC." : "No tester key is set on this PC."}</p>
      <input class="text wide" id="tk" spellcheck="false" autocomplete="off" placeholder="jxt_\u2026" value="${esc(values.TesterKey ?? "")}"><div class="err" role="alert"></div>`,
    buttons: [...(has ? [{ id: "remove", label: "Remove", kind: "lead" as const }] : []), { id: "cancel", label: "Cancel" }, { id: "save", label: "Save", kind: "acc" }],
    onOpen: (box) => {
      const i = box.querySelector<HTMLInputElement>("#tk")!;
      i.oninput = () => modalError(box, "");
      i.onkeydown = (e) => { if (e.key === "Enter") box.querySelector<HTMLButtonElement>('[data-m="save"]')!.click(); };
    },
    onAction: (id, box) => {
      if (id === "save") {
        const v = box.querySelector<HTMLInputElement>("#tk")!.value.trim();
        if (!/^jxt_[A-Za-z0-9_-]{16,100}$/.test(v)) { modalError(box, "That is no tester key: it starts with jxt_."); return false; }
        set("TesterKey", v);
        toast("Tester key saved. Reports from this PC now go with it.");
      } else if (id === "remove") {
        set("TesterKey", "");
        toast("Tester key removed.");
      }
    },
  });
}

let crashAsking = false;

/** After a crash (asked about once): a report, the logs on the desktop, or nothing, as System > Crash reports says;
 *  then, for a driver stop on an AMD card, the AMD crash fix. */
async function crashCheck() {
  if (!ready() || running || starting() || compiling || modalOpen || crashAsking) return;
  crashAsking = true;
  try {
    const c = await call<Crash | null>("crash_check").catch(() => null);
    if (!c) return;
    // The crash is remembered as asked about now: a dialog the user opened meanwhile (feedback) goes first, and the
    // question waits for it rather than stacking on it.
    while (modalOpen) await new Promise((r) => setTimeout(r, 300));
    const mode = values.CrashReports ?? "Ask";
    if (mode === "Always") {
      // Chosen by the user: sent without a question; only a report that arrived is mentioned.
      call<string>("send_report", { kind: "crash", message: "", withLogs: true })
        .then(() => toast("The game crashed last time: a crash report went to the developers (System > Crash reports)."))
        .catch(() => {});
    } else if (mode !== "Never") {
      const a = await modal({
        icon: ICON_CRASH,
        title: "The game crashed last time",
        body: `<p>Send a crash report to the developers of this jaxe build?</p>
          <p class="fine">It holds the newest logs and settings: what you were doing (mission, place), why it crashed, and this PC's graphics card, processor and memory. ${esc(PRIVACY)}</p>
          <p class="fine">System › Crash reports: Always sends without asking, Never does not send.</p><div class="err" role="alert"></div>`,
        buttons: [{ id: "save", label: "Save logs instead", kind: "lead" }, { id: "skip", label: "Not now" }, { id: "send", label: "Send report", kind: "acc" }],
        onAction: async (id, box) => {
          if (id !== "send") return;
          const btn = box.querySelector<HTMLButtonElement>('[data-m="send"]')!;
          btn.textContent = "Sending\u2026";
          try {
            toast(await call<string>("send_report", { kind: "crash", message: "", withLogs: true }));
          } catch (e) {
            btn.textContent = "Try again";
            modalError(box, String(e));
            return false;
          }
        },
      });
      if (a === "save") await saveLogs();
    } else {
      const a = await modal({
        icon: ICON_CRASH,
        title: "The game crashed last time",
        body: `<p>Save the logs to your desktop for a bug report? They show what you were doing (mission, place) and why it crashed.</p>`,
        buttons: [{ id: "skip", label: "Not now" }, { id: "save", label: "Save logs", kind: "acc" }],
      });
      if (a === "save") await saveLogs();
    }
    // A driver stop ('device removed') on an AMD card with the crash fix on Auto and not on by itself (RX 6000).
    if (c.deviceRemoved && (values.CrashFix ?? "Auto") === "Auto" && boot.hardware.vendor === "AMD" && boot.hardware.family !== "RDNA2") {
      const a = await modal({
        icon: ICON_CRASH,
        title: "Turn on the AMD crash fix?",
        body: `<p>The crash was the graphics driver stopping the game (device removed). The AMD crash fix often stops these.</p>
          <p class="fine">It can make some shadows flicker, and the next start builds the shaders again once (a few minutes). Graphics › AMD crash fix: set it back to Auto to undo.</p>`,
        buttons: [{ id: "no", label: "Not now" }, { id: "yes", label: "Turn it on", kind: "acc" }],
      });
      if (a === "yes") {
        set("CrashFix", "On (all AMD cards)");
        render();
        toast("AMD crash fix on. The next start builds the shaders again once.");
      }
    }
  } finally {
    crashAsking = false;
  }
}

// ---- the game files (see `verify` in the backend) -----------------------------------------------------------

const problems = (r: GameCheck) => r.files.filter((f) => f.state === "missing" || f.state === "different");
const bytes = (b: number) => (b >= 1e9 ? gb(b) : size(b));

/** The game card's line about the game files: quiet when they are verified. */
function filesLine(): string {
  if (fullCheck) {
    const p = fullCheck.total ? Math.min(100, (fullCheck.done / fullCheck.total) * 100) : 0;
    return `<div class="files"><div class="ft"><span>${fullStopping ? "Stopping…" : `Checking ${num(fullCheck.filesDone)} of ${num(fullCheck.files)} files · ${Math.floor(p)} %`}</span><small>${esc(fullCheck.current)}</small></div>
      <div class="track"><i style="--p:${p.toFixed(1)}%"></i></div></div>`;
  }
  if (gcheck === undefined) return `<div class="files"><div class="fl">Checking the game files…</div></div>`;
  if (gcheck === null) return "";
  const r = gcheck;
  const other = r.unlisted ? ` · ${num(r.unlisted)} other file${r.unlisted === 1 ? "" : "s"}` : "";
  if (!r.build) return `<div class="files"><div class="fl">${esc(r.version ? `Version ${r.version}: n` : "N")}o list of this game's files, so they are not checked.</div></div>`;
  const bad = problems(r);
  if (bad.length) {
    const names = bad.slice(0, 3).map((f) => f.path.split("/").pop()!).join(", ") + (bad.length > 3 ? ` and ${bad.length - 3} more` : "");
    return `<div class="files"><div class="fl warn">${ICON_CRASH}<span>${num(bad.length)} file${bad.length === 1 ? "" : "s"} ${r.missing && !r.different ? "missing" : r.different && !r.missing ? "different" : "missing or different"}: ${esc(names)}${r.acknowledged ? " (you chose to play anyway)" : ""}</span></div></div>`;
  }
  if (r.unchecked) return `<div class="files"><div class="fl">${num(r.verified)} files verified; ${num(r.unchecked)} large one${r.unchecked === 1 ? " has" : "s have"} the right size and ${r.unchecked === 1 ? "is" : "are"} checked by Full check${other}</div></div>`;
  return `<div class="files"><div class="fl ok">${ICON_OK}<span>Game files verified: all ${num(r.verified)} of version ${esc(r.build.split(" ").pop() ?? "")}${other}</span></div></div>`;
}

/** The quick check (sizes, the executable and the small files), on start and when the game folder changes. */
async function loadFilesCheck() {
  if (!boot.rootOk) return;
  const gen = ++gcheckGen;
  if (!values.GameDir) { gcheck = null; return; }
  const r = await call<GameCheck | null>("verify_quick").catch(() => null);
  if (gen !== gcheckGen) return;
  gcheck = r;
  render();
}

/** Every file hashed (those not hashed since they last changed), with a progress bar and Stop. */
async function fullFilesCheck() {
  if (fullCheck || running || starting()) return;
  fullCheck = { done: 0, total: 0, filesDone: 0, files: 0, current: "" };
  fullStopping = false;
  render();
  try {
    const r = await call<GameCheck | null>("verify_full");
    gcheckGen++;
    gcheck = r;
    if (!r) return;
    const bad = problems(r).length;
    if (r.cancelled) toast("Check stopped. What it hashed is kept: the next one goes on from there.");
    else if (bad) toast(`${num(bad)} game file${bad === 1 ? " does" : "s do"} not match the known files. Play says which before the game starts.`, true);
    else toast(`All ${num(r.verified)} game files verified.`);
  } catch (e) {
    toast(String(e), true);
  } finally {
    fullCheck = null;
    fullStopping = false;
    render();
  }
}

async function stopFullCheck() {
  if (!fullCheck) return;
  fullStopping = true;
  render();
  await call("verify_stop").catch(() => {});
}

/** Before Play: the quick check, and with files missing or different the warning. True: start. */
async function filesGate(): Promise<boolean> {
  const gen = ++gcheckGen;
  const r = await call<GameCheck | null>("verify_quick").catch(() => null);
  if (gen === gcheckGen) gcheck = r;
  // No answer: Play itself checks again and refuses with "game-files".
  if (!r || !r.signature || r.acknowledged) return true;
  return filesWarn(r);
}

/** The warning about missing or differing files; true once the player ticked the risk and confirmed. */
async function filesWarn(r: GameCheck): Promise<boolean> {
  const bad = problems(r);
  const why = (f: GameFile) => f.state === "missing" ? "missing" : f.size !== f.expected ? `${bytes(f.size)}, should be ${bytes(f.expected)}` : "the right size, but different content";
  const list = bad.slice(0, 10).map((f) => `<li><b>${esc(f.path)}</b> · ${why(f)}</li>`).join("") + (bad.length > 10 ? `<li>and ${bad.length - 10} more</li>` : "");
  const a = await modal({
    icon: ICON_BAD,
    title: bad.length === 1 ? "A game file does not match" : `${bad.length} game files do not match`,
    body: `<p>These files in the game folder are not the ones of the game version ViCity is made for (${esc(r.build)}):</p>
      <ul class="changes">${list}</ul>
      <p class="warnbox">They may have been changed or damaged, belong to another version of the game, or not be the real files: ViCity cannot tell which. Its patches fit only the known files, so the game may crash, misbehave or not start. ViCity has not changed anything in the game folder.</p>
      <p class="fine">Your answer is remembered for exactly these files. If any of them changes again, Play asks again.</p>
      <label class="check"><input type="checkbox" id="f-risk"><i></i><span>I understand the risk</span></label>
      <div class="err" role="alert"></div>`,
    buttons: [{ id: "cancel", label: "Cancel" }, { id: "start", label: "Start anyway", kind: "acc" }],
    onAction: async (id, box) => {
      if (id !== "start") return;
      if (!box.querySelector<HTMLInputElement>("#f-risk")!.checked) { modalError(box, "Tick that you understand the risk first."); return false; }
      try {
        await call("verify_ack", { signature: r.signature });
      } catch (e) {
        modalError(box, String(e));
        return false;
      }
    },
  });
  if (a !== "start") return false;
  gcheck = { ...r, acknowledged: true };
  return true;
}

async function pickFolder() {
  const dir = demo ? "D:\\Games\\Title" : await openDialog({ directory: true, title: "Pick the game folder" });
  if (typeof dir !== "string") return;
  try {
    const t = await call<Title>("check_game_dir", { dir });
    boot.title = t;
    set("GameDir", dir);
    // The saves are kept per title: the new one's, once the settings name it.
    saves = null;
    savesErr = "";
    render();
    toast(`Game folder set: ${t.exe}`);
    await flush();
    loadSaves();
    gcheck = undefined;
    render();
    loadFilesCheck();
  } catch (e) { toast(String(e), true); }
}

interface Started { summary: string; warnings: string[]; log: string; pid: number }

/** The Detail page's choices per D_ key: a value changed in the game's F10 menu is taken into the pick when it is one. */
function detailChoices(): Record<string, string[]> {
  const out: Record<string, string[]> = {};
  for (const p of PAGES) for (const g of p.groups) for (const r of g.rows) if (r.key.startsWith("D_") && r.choices) out[r.key] = r.choices;
  return out;
}

const END_ASK = "The game is already running (it may still be starting, or be stuck with no window).\n\nEnd it and start again?";

async function doPlay() {
  if (starting() || !ready() || compiling) return;
  if (tuneProg) { toast(TUNE.busyPlay, true); return; }
  if (updStep) { toast("An update is being installed. Play once it is done.", true); return; }
  // The game would write the saves while they are copied.
  if (savesWork) { toast("The saves are being copied. Start the game once that is done.", true); return; }
  // Taken at once: a second press (a double-click, F5) while the question below is open does nothing.
  launching = true;
  // The game runs (or is stuck with no window): Play ends it and starts again, once confirmed.
  let force = false;
  if (running) {
    asking = true;
    // A dialog that fails counts as "no" (Play must not stay dead).
    const end = await ask(END_ASK, { title: "ViCity", kind: "warning" }).catch(() => false).finally(() => (asking = false));
    if (!end) {
      launching = false;
      render();
      return;
    }
    force = true;
  }
  // Game files missing or different: started only once the player accepted exactly those.
  asking = true;
  const go = await filesGate().catch(() => true).finally(() => (asking = false));
  if (!go) {
    launching = false;
    render();
    return;
  }
  playGen++;
  // A text box still being edited (Advanced switches) saves first.
  const active = document.activeElement;
  if (active instanceof HTMLInputElement && active.classList.contains("text")) set(active.dataset.key!, active.value.trim());
  launching = true;
  progress = "";
  render();
  clearTimeout(saveTimer);
  await flush();
  try {
    // The backend checks the game files again: changed since the question above, it refuses ("game-files") and
    // the new set is asked about. False: not accepted.
    const play = async (f: boolean): Promise<Started | false> => {
      try {
        return await call<Started>("play", { force: f, detailChoices: detailChoices() });
      } catch (e) {
        if (String(e) !== "game-files") throw e;
        asking = true;
        const go = await filesGate().finally(() => (asking = false));
        if (!go) return false;
        try {
          return await call<Started>("play", { force: f, detailChoices: detailChoices() });
        } catch (e2) {
          throw String(e2) === "game-files" ? "The game files changed again while Play was starting. Press Play once more." : e2;
        }
      }
    };
    let started: Started | false;
    try {
      started = await play(force);
    } catch (e) {
      if (String(e) !== "running") throw e;
      // The backend just found the game running: the page says so behind the question.
      running = true;
      asking = true;
      render();
      const end = await ask(END_ASK, { title: "ViCity", kind: "warning" }).finally(() => (asking = false));
      if (!end) return;
      started = await play(true);
    }
    if (started === false) return;
    // The game is up: running until the status poll sees it end.
    running = true;
    rest();
    // Play can change saved settings (a Detail value changed in the game's F10 menu, the cache folder): shown now.
    const fresh = await call<Boot>("boot").catch(() => null);
    if (fresh) for (const [k, v] of Object.entries(fresh.settings)) if (!(k in pending)) values[k] = v;
    if (started?.warnings.length) toast(started.warnings.join("\n\n"), true);
    else toast("Starting\u2026 the first start compiles shaders (a progress bar shows it).");
  } catch (e) {
    toast(String(e), true);
  } finally {
    launching = false;
    progress = "";
    playGen++;
    render();
  }
}

const REBUILD_ASK = "Rebuild every shader from scratch?\n\nThe compiled shaders are set aside (the newest set-aside copy stays beside the cache) and all of them are built again now: 10 to 30 minutes on every CPU core.\n\nFor a broken picture or a crash while loading. After an update, Compile is enough.";
const STOP_ASK = "Shaders are still compiling.\n\nStop the compile and close? What is done is kept.";
const UPDATE_ASK = "An update is being installed.\n\nClose anyway? A download is dropped. If files were already being put in place, the next start finishes or undoes it.";

function refreshCache() {
  call<CacheInfo>("cache_info", { dir: values.CacheDir ?? "" }).then((c) => { cache = c; render(); }).catch(() => {});
}

/** Compiles every shader the game has met (`fresh`: all of them again), with the game closed. */
async function compileShaders(fresh: boolean) {
  if (compiling || starting() || running || !ready()) return;
  if (fresh) {
    const yes = await ask(REBUILD_ASK, { title: "ViCity", kind: "warning" }).catch(() => false);
    if (!yes || compiling || starting() || running) return;
  }
  compileCall = true;
  compileGen++;
  compiling = { say: fresh ? "Setting the old shaders aside" : "Preparing the shader cache", done: 0, total: 0, secs: 0, fresh };
  rest();
  render();
  await flush();
  try {
    const r = await call<Compiled | null>("compile_shaders", { fresh });
    if (r?.stopped) toast("Compile stopped. What was done is kept; the game builds the rest as it goes.");
    else if (r && r.total === 0) toast("Every shader the game has met is compiled already. The game starts without compiling.");
    else if (r) {
      const slow = r.left ? ` The driver was slow on ${num(r.left)}: the game builds those.` : "";
      toast(`${num(r.total - r.left)} shaders compiled in ${minutes(r.secs)}.${slow} The game starts without compiling now, until the next update or driver.`);
    }
  } catch (e) {
    toast(String(e), true);
  } finally {
    compileCall = false;
    compileGen++;
    compiling = null;
    rest();
    render();
    refreshCache();
  }
}

async function stopCompile() {
  if (!compiling) return;
  compiling = { ...compiling, say: "Stopping" };
  render();
  await call("stop_compile").catch(() => {});
}

let polls = 0;

async function poll() {
  // The saves page follows the game's saves while it runs (it autosaves), every ten seconds.
  if (page === "saves" && ++polls % 5 === 0 && !document.hidden) loadSaves();
  const gen = playGen;
  const cgen = compileGen;
  const s = await call<string>("status").catch(() => "idle");
  if (gen !== playGen || cgen !== compileGen || launching) return;
  // Tune runs (or ended) without this window having started it: its state is fetched.
  if ((s === "tuning") !== !!tuneProg && !tuneCall) tuneSync(false);
  const now = s === "running";
  const prep = s === "preparing";
  // A compile this window did not start (the window was reloaded), or one that ended without its answer here.
  const comp = s === "compiling";
  let changed = false;
  if (comp && !compiling) {
    compiling = { say: "", done: 0, total: 0, secs: 0, fresh: false };
    changed = true;
  } else if (!comp && compiling && !compileCall && !demo) {
    compiling = null;
    refreshCache();
    changed = true;
  }
  if (now !== running || prep !== preparing || changed) {
    // The game ended: its run may have listed shaders (Compile turns on), or it crashed (asked about once).
    const ended = running && !now;
    if (ended) refreshCache();
    running = now;
    preparing = prep;
    rest();
    if (shownPage) render();
    // Play backs the saves up as it starts, and the game saves as it ends.
    if (page === "saves") loadSaves();
    if (page === "mods") loadMods();
    if (ended) setTimeout(crashCheck, 1500);
  }
}


/** A new language: the window's texts at once, and the backend's (Auto's reasons, the PC setup checks, the mods' notes)
 * asked for again. No restart. */
async function changeLanguage(name: string) {
  setLanguage(name);
  try {
    await call("set_language", { name });
    const fresh = await call<Boot>("boot");
    boot = { ...boot, auto: fresh.auto, recommend: fresh.recommend, rootProblem: fresh.rootProblem };
  } catch { /* the backend's texts change at the next start */ }
  const m = $("#main");
  const top = m.scrollTop;
  shell();
  shownPage = "";
  render();
  $("#main").scrollTop = top;
  if (checks) loadChecks();
  if (page === "mods") loadMods();
}

async function start() {
  boot = await call<Boot>("boot");
  for (const [k, v] of Object.entries(boot.settings)) values[k] = v;
  setLanguage(values.Language ?? "English");
  if (!demo) await call("set_language", { name: values.Language ?? "English" }).catch(() => {});
  // Tune aims at the frame rate cap set, when it is one of Tune's.
  if (TUNE_TARGETS.includes(values.FrameRate)) tuneTarget = values.FrameRate;
  const want = location.hash.slice(1);
  if (NAV.some((n) => n.id === want)) page = want;
  shell();
  // The first picture already says whether the game runs, and whether Tune does.
  await poll();
  await tuneSync(true);
  document.documentElement.classList.add("still");
  render();
  requestAnimationFrame(() => requestAnimationFrame(() => document.documentElement.classList.remove("still")));
  rest();
  window.addEventListener("focus", rest);
  window.addEventListener("blur", () => { rest(); hideTip(true); });
  document.addEventListener("visibilitychange", rest);
  refreshCache();
  loadFilesCheck();
  loadSlots();
  if (page === "tools") loadDownloads();
  // Whether the game runs (also one started elsewhere, or ended): every two seconds.
  setInterval(poll, 2000);
  if (page === "saves") loadSaves();
  if (page === "setup") loadChecks();
  if (page === "mods") loadMods();
  if (!demo) {
    // Files dragged onto the window: the Mods page takes a .dll, .asi or .zip.
    await getCurrentWebview().onDragDropEvent((e) => {
      const t = e.payload.type;
      const was = dragging;
      dragging = t === "enter" || t === "over";
      if (t === "drop") modsDrop(e.payload.paths);
      if (was !== dragging && page === "mods") render();
    });
    await listen<[number, number]>("cache-move-progress", (e) => {
      if (!cacheMove) return;
      cacheMove = { done: e.payload[0], total: e.payload[1] };
      if (page === "tools") render();
    });
    await listen<UpdateStep>("update-progress", (e) => {
      if (!updStep) return;
      updStep = e.payload;
      render();
    });
    await listen<string>("play-progress", (e) => {
      progress = e.payload;
      render();
    });
    await listen<VerifyProgress>("verify-progress", (e) => {
      if (!fullCheck) return;
      fullCheck = e.payload;
      render();
    });
    await listen<TuneProgress>("tune-progress", (e) => {
      if (!tuneProg) return;
      tuneProg = e.payload;
      renderTune();
    });
    await listen<Step>("compile-progress", (e) => {
      // None known (one that already ended, or a reloaded window the status poll catches up on), or Stop
      // pressed: the line says so until the compile's answer comes.
      if (!compiling || compiling.say === "Stopping") return;
      compiling = { ...compiling, ...e.payload };
      render();
    });
  }
  document.addEventListener("pointermove", pointer, { passive: true });
  document.addEventListener("pointerover", tipOver, { passive: true });
  document.addEventListener("focusin", (e) => {
    const t = (e.target as Element).closest?.<HTMLElement>("[data-tip]");
    if (t && e.target instanceof HTMLElement && e.target.matches(":focus-visible")) showTip(t);
  });
  document.addEventListener("focusout", () => hideTip());
  document.addEventListener("pointerdown", (e) => {
    if (!(e.target as Element).closest?.(".info")) hideTip(true);
    else clearTimeout(tipTimer);
    if (menu && !menu.el.contains(e.target as Node) && !menu.btn.contains(e.target as Node)) closeMenu();
  });
  window.addEventListener("resize", () => { closeMenu(); hideTip(true); movePill(); });
  window.addEventListener("keydown", (e) => {
    if (menuKey(e)) return;
    if (e.key === "Escape") hideTip(true);
    if (e.key === "F5" || (e.ctrlKey && e.key === "Enter")) { e.preventDefault(); doPlay(); }
    const n = Number(e.key);
    if (!e.ctrlKey && !(e.target instanceof HTMLInputElement) && n >= 1 && n <= NAV.length) go(NAV[n - 1].id);
  });
  window.addEventListener("beforeunload", () => void flush());
  // A crash since the last start: asked about once the page has come in.
  setTimeout(crashCheck, 900);
  // An update's previous version kept, and whether a newer release is out (once per start; nothing is downloaded).
  call<Kept | null>("update_kept").then((k) => { kept = k; render(); }).catch(() => {});
  if (boot.rootOk) setTimeout(() => checkUpdates(true), 2500);
  // Headless Edge (screenshots of the dev preview) focuses a button at load and scrolls to it.
  if (demo) setTimeout(() => ($("#main").scrollTop = 0), 600);
  // ?open=feedback (or tester, or mods:add; play with ?demo=files: the game files' warning): a dialog opened, to work
  // on its look.
  const open = demo ? new URLSearchParams(location.search).get("open") : null;
  // The ported tools' dialogs too: ?open=switches, controls, changelog, preset, other, importset, resetall, resetgame,
  // cachemove, sixm, slotload, slotsave.
  const at: Record<string, () => unknown> = {
    play: doPlay, preset: loadPreset, other: importOtherInstall, importset: importSettings, resetall: resetAllSettings,
    resetgame: resetGameSettings, cachemove: moveCache, sixm: () => getDownload("sixm"), slotload: () => slotAct("load:1"), slotsave: () => slotAct("save:1"),
  };
  if (open) setTimeout(() => (at[open] ?? (() => act(open)))(), 700);
}

start().catch((e) => {
  document.body.innerHTML = `<pre class="fatal">${esc(String(e))}</pre>`;
});
