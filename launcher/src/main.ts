import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open as openDialog } from "@tauri-apps/plugin-dialog";
import { DEFAULTS, PAGES, PROFILES, QUICK, STAR, THEMES, findSetting, help, unstar, type Ctx, type Setting } from "./schema";

// ---- backend ----------------------------------------------------------------

interface Hardware { gpu: string; family: string; vendor: string; rtx: boolean; vramGb: number; ramGb: number; threads: number; cpu: string; monitorWidth: number; monitorHeight: number }
interface Auto { profile: string; upscaler: string; why: string[] }
interface Title { exe: string; titleId: string }
interface Boot { root: string; rootOk: boolean; rootProblem: string | null; version: string; launcherVersion: string; settings: Record<string, string>; title: Title | null; hardware: Hardware; auto: Auto }
interface CacheInfo { path: string; bytes: number; files: number; hasPipelines: boolean }

// Outside Tauri (a plain browser on the dev server) the page runs on made-up data, to work on the look.
const demo = !isTauri();
const demoBoot: Boot = {
  root: "D:\\Games\\ViCity", rootOk: true, rootProblem: null, version: "2026.12.09.3", launcherVersion: "0.1.0",
  settings: { GameDir: "D:\\Games\\Title" }, title: { exe: "game.exe", titleId: "1A2B3C4D" },
  hardware: { gpu: "NVIDIA GeForce RTX 5050", family: "Other", vendor: "NVIDIA", rtx: true, vramGb: 8, ramGb: 16, threads: 12, cpu: "AMD Ryzen 5 7600 6-Core Processor", monitorWidth: 2560, monitorHeight: 1440 },
  auto: { profile: "Low end", upscaler: "DLSS Performance", why: ["8 GB graphics memory: Low end (High end needs 12 GB+)", "16 GB RAM: Low end (High end needs 24 GB+)", "GeForce RTX: DLSS upscaling (in place of FSR 3.1)"] },
};
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!demo) return invoke<T>(cmd, args);
  const fake: Record<string, unknown> = {
    boot: demoBoot, status: "idle", save_settings: null, play: null, open_folder: null, open_classic: null,
    cache_info: { path: "C:\\Users\\you\\AppData\\Local\\jaxe\\cache", bytes: 2.3e9, files: 41000, hasPipelines: true },
    check_game_dir: { exe: "game.exe", titleId: "1A2B3C4D" },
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
let progress = "";
/** Changes when Play starts and ends: a status poll begun before is stale and dropped. */
let playGen = 0;
/** Between the click and the backend's answer (a poll then must not re-enable Play). */
let launching = false;
const starting = () => preparing || launching;
const ready = () => boot.rootOk && !!boot.title;
let cache: CacheInfo | null = null;
let toastTimer = 0;
const pending: Record<string, string> = {};
let saveTimer = 0;

const ctx = (): Ctx => ({ vendor: boot.hardware.vendor, rtx: boot.hardware.rtx });
const $ = <T extends HTMLElement>(sel: string, root: ParentNode = document) => root.querySelector<T>(sel)!;
const esc = (s: string) => s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);

function set(key: string, value: string) {
  values[key] = value;
  pending[key] = value;
  // The classic launcher drops an Ultra PC pick unless its "Show Ultra PC pill" is on.
  if (key === "Console" && unstar(value) === "Ultra PC") { values.ShowUltraPill = "On"; pending.ShowUltraPill = "On"; }
  clearTimeout(saveTimer);
  saveTimer = window.setTimeout(flush, 250);
  if (key === "Theme") applyTheme();
}
async function flush() {
  const batch = { ...pending };
  for (const k of Object.keys(batch)) delete pending[k];
  if (!Object.keys(batch).length) return;
  try { await call("save_settings", { values: batch }); } catch (e) { toast(String(e), true); }
}

function toast(text: string, bad = false) {
  const t = $("#toast");
  t.textContent = text;
  t.className = bad ? "toast show bad" : "toast show";
  clearTimeout(toastTimer);
  // Long texts (Play's warnings) stay long enough to read.
  toastTimer = window.setTimeout(() => (t.className = "toast"), Math.max(bad ? 6000 : 2600, text.length * 45));
}

function applyTheme() {
  const [acc, bg] = THEMES[values.Theme] ?? THEMES.Purple;
  document.documentElement.style.setProperty("--acc", acc);
  document.documentElement.style.setProperty("--tint", bg);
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

// ---- controls -----------------------------------------------------------------

function control(s: Setting): string {
  const v = values[s.key] ?? "";
  const cur = unstar(v);
  if (s.text) return `<input class="text" data-key="${s.key}" value="${esc(v)}" placeholder="KEY=value; KEY=value" spellcheck="false">`;
  const choices = s.choices ?? [];
  const label = (c: string) => (s.best === c ? STAR + c : c);
  if (s.slider) {
    const i = Math.max(0, choices.indexOf(cur));
    return `<div class="slider"><input type="range" data-key="${s.key}" min="0" max="${choices.length - 1}" value="${i}"><span class="sv">${esc(label(choices[i]))}</span></div>`;
  }
  const short = choices.length <= 4 && choices.every((c) => c.length <= 12);
  if (short) {
    return `<div class="seg" data-key="${s.key}">${choices
      .map((c) => `<button class="${c === cur ? "on" : ""}" data-v="${esc(c)}">${esc(label(c))}</button>`)
      .join("")}</div>`;
  }
  const known = choices.includes(cur);
  return `<div class="select"><select data-key="${s.key}">${known ? "" : `<option selected>${esc(cur)}</option>`}${choices
    .map((c) => `<option value="${esc(c)}" ${c === cur ? "selected" : ""}>${esc(label(c === "Profile" ? shown(s.key, c) : c))}</option>`)
    .join("")}</select></div>`;
}

function row(s: Setting): string {
  const changed = (values[s.key] ?? "") !== (DEFAULTS[s.key] ?? "");
  return `<div class="row" data-help="${s.key}">
    <div class="rl"><span class="dot ${changed ? "on" : ""}"></span>${esc(s.label)}</div>
    <div class="rc">${control(s)}</div>
  </div>`;
}

// ---- pages ----------------------------------------------------------------------

function gb(bytes: number) {
  return bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.round(bytes / 1e6)} MB`;
}

function playPage(): string {
  const hw = boot.hardware;
  const busy = running || starting();
  const headline = !boot.rootOk ? "Install not found" : !boot.title ? "Pick your game folder" : running ? "Game running" : starting() ? "Starting\u2026" : "Ready to play";
  const sub = starting() && progress
    ? `${esc(progress)}\u2026`
    : !boot.rootOk
    ? esc(boot.rootProblem ?? "")
    : !boot.title
      ? "The folder with MicrosoftGame.Config and the game's .exe."
      : `${esc(profileNow())} \u00b7 ${esc(shown("Upscaler", values.Upscaler).replace("Profile \u00b7 ", ""))} ${esc(qualityNow())} \u00b7 ${cache?.hasPipelines ? "shaders compiled" : "first start compiles shaders"}`;
  const tag = hw.rtx ? `<span class="tag ok">DLSS ready</span>` : hw.family !== "Other" ? `<span class="tag">${esc(hw.family)}</span>` : "";
  const profiles = PROFILES.map(
    (p) => `<button class="pcard ${values.Profile === p.key ? "on" : ""}" data-profile="${p.key}"><b>${esc(p.name)}</b><small>${esc(p.key === "Auto" ? `${p.line}: ${boot.auto.profile}` : p.line)}</small></button>`,
  ).join("");
  const quick = QUICK.map((k) => findSetting(k)).filter((s): s is Setting => !!s).map(row).join("");
  const cachePct = cache ? (cache.hasPipelines ? 100 : Math.min(95, Math.round((cache.bytes / 2.2e9) * 100))) : 0;
  return `
  <section class="hero">
    <div><h1>${headline}</h1><p>${sub}</p></div>
    <button class="play ${busy ? "busy" : ""}" id="play" ${ready() && !starting() ? "" : "disabled"} title="${running ? "End the running game and start it again" : ""}">${running ? "\u21bb RESTART" : busy ? "STARTING" : "\u25b6 PLAY"}</button>
  </section>
  <section class="grid">
    <div class="card">
      <h3>Your PC</h3>
      <div class="hw">
        <b>GPU</b><span>${esc(hw.gpu || "unknown")} \u00b7 ${hw.vramGb} GB${tag}</span>
        <b>CPU</b><span>${esc(hw.cpu || "unknown")} \u00b7 ${hw.threads} threads</span>
        <b>RAM</b><span>${hw.ramGb} GB</span>
      </div>
      <h3 class="mt">Profile</h3>
      <div class="pcards">${profiles}</div>
      <ul class="why">${boot.auto.why.map((w) => `<li>${esc(w)}</li>`).join("")}</ul>
    </div>
    <div class="card">
      <h3>Quick settings</h3>
      <div class="rows compact">${quick}</div>
    </div>
  </section>
  <section class="card folder">
    <div class="fl"><h3>Game folder</h3><span class="path">${esc(values.GameDir || "not picked")}</span>${boot.title ? `<span class="tag">${esc(boot.title.exe)}</span>` : ""}</div>
    <div class="fb"><button class="btn" id="pick">Change\u2026</button><button class="btn ghost" data-open="game">Open</button></div>
  </section>
  <section class="foot">
    <span>Shader cache</span><div class="prog"><i style="width:${cachePct}%"></i></div>
    <span>${cache ? `${gb(cache.bytes)}${cache.hasPipelines ? " \u00b7 compiled" : ""}` : "\u2026"}</span>
  </section>`;
}

function settingsPage(id: string): string {
  const p = PAGES.find((x) => x.id === id)!;
  return `<section class="head"><h1>${esc(p.title)}</h1><p>${esc(p.sub)}</p></section>
  ${p.groups
    .map((g) => {
      const rows = g.rows.filter((r) => !r.when || r.when(ctx()));
      return rows.length ? `<section class="card"><h3>${esc(g.title)}</h3><div class="rows">${rows.map(row).join("")}</div></section>` : "";
    })
    .join("")}
  <div class="pagefoot"><button class="btn ghost" id="reset-page">Reset this page</button></div>`;
}

const TOOLS: { id: string; title: string; text: string; act: string }[] = [
  { id: "logs", title: "Logs", text: "Every run writes a log and the settings it used. Attach them to a bug report.", act: "open:logs" },
  { id: "mods", title: "Mods folder", text: "A mod's .dll or .asi goes here; it loads at the next start.", act: "open:mods" },
  { id: "data", title: "Saves and data", text: "Your saves (data\\<title id>\\saves) and their automatic backups.", act: "open:data" },
  { id: "cache", title: "Shader cache", text: "Compiled shaders, shared by every install (several GB).", act: "open:cache" },
  { id: "install", title: "Install folder", text: "Where ViCity, jaxe.ps1 and bin\\ live.", act: "open:install" },
  { id: "classic", title: "Classic launcher", text: "Compile shaders, import saves, check for updates, send feedback and every tool not moved here yet.", act: "classic" },
];

function toolsPage(): string {
  return `<section class="head"><h1>Tools</h1><p>Folders, and the classic launcher for everything not moved here yet.</p></section>
  <section class="tools">${TOOLS.map(
    (t) => `<button class="tool" data-act="${t.act}"><b>${esc(t.title)}</b><small>${esc(t.text)}</small></button>`,
  ).join("")}</section>
  <section class="card about"><h3>About</h3><div class="hw">
    <b>Launcher</b><span>ViCity ${esc(boot.launcherVersion)}</span>
    <b>Build</b><span>${esc(boot.version || "unknown")}</span>
    <b>Install</b><span>${esc(boot.root)}</span>
  </div></section>`;
}

// ---- shell ------------------------------------------------------------------------

const NAV = [
  { id: "play", name: "Play", icon: '<path d="M8 5v14l11-7z" fill="currentColor" stroke="none"/>' },
  { id: "graphics", name: "Graphics", icon: '<rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8"/>' },
  { id: "detail", name: "Detail", icon: '<path d="M4 6h16M4 12h10M4 18h6"/>' },
  { id: "system", name: "System", icon: '<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1 7 17M17 7l2.1-2.1"/>' },
  { id: "tools", name: "Tools", icon: '<path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.6 2.6-2.4-.6-.6-2.4z"/>' },
];

function shell() {
  $("#app").innerHTML = `
  <header class="bar" data-tauri-drag-region>
    <span class="logo" data-tauri-drag-region>VICITY</span>
    <span class="ver" data-tauri-drag-region>${esc(boot.version ? `build ${boot.version}` : "")}</span>
    <span class="spacer" data-tauri-drag-region></span>
    <div class="win">
      <button id="w-min" title="Minimize"><svg viewBox="0 0 12 12"><path d="M2 6h8"/></svg></button>
      <button id="w-max" title="Maximize"><svg viewBox="0 0 12 12"><rect x="2.5" y="2.5" width="7" height="7"/></svg></button>
      <button id="w-close" class="x" title="Close"><svg viewBox="0 0 12 12"><path d="M3 3l6 6M9 3l-6 6"/></svg></button>
    </div>
  </header>
  <div class="body">
    <nav class="side">
      ${NAV.map((n) => `<button class="nav" data-page="${n.id}"><svg viewBox="0 0 24 24">${n.icon}</svg><span>${n.name}</span></button>`).join("")}
      <span class="grow"></span>
      <div class="hwmini">${esc(boot.hardware.gpu)}</div>
    </nav>
    <main id="main"></main>
  </div>
  <footer class="help" id="help"></footer>
  <div class="toast" id="toast"></div>`;
  $("#w-min").onclick = () => !demo && getCurrentWindow().minimize();
  $("#w-max").onclick = () => !demo && getCurrentWindow().toggleMaximize();
  $("#w-close").onclick = async () => { await flush(); if (!demo) getCurrentWindow().close(); };
  document.querySelectorAll<HTMLButtonElement>(".nav").forEach((b) => (b.onclick = () => go(b.dataset.page!)));
}

function setHelp(key?: string) {
  const h = $("#help");
  if (!key) {
    const p = PAGES.find((x) => x.id === page);
    h.innerHTML = `<span class="ht">${page === "play" ? "Tip" : esc(p?.title ?? "Tools")}</span><span class="hb">${
      page === "play" ? "Point at a setting to see what it does. Changes save by themselves." : esc(p?.sub ?? "Folders and the classic launcher.")
    }</span>`;
    return;
  }
  const s = findSetting(key);
  h.innerHTML = `<span class="ht">${esc(s?.label ?? key)}</span><span class="hb">${esc(help[key] ?? "").replace(/\n/g, "<br>")}</span>`;
}

function render() {
  document.querySelectorAll<HTMLButtonElement>(".nav").forEach((b) => b.classList.toggle("on", b.dataset.page === page));
  const m = $("#main");
  const top = m.scrollTop;
  m.innerHTML = page === "play" ? playPage() : page === "tools" ? toolsPage() : settingsPage(page);
  m.scrollTop = top;
  wire(m);
  setHelp();
}

function go(id: string) {
  page = id;
  $("#main").scrollTop = 0;
  render();
}

function wire(m: HTMLElement) {
  m.querySelectorAll<HTMLElement>(".row").forEach((r) => {
    r.onmouseenter = () => setHelp(r.dataset.help);
    r.onmouseleave = () => setHelp();
  });
  m.querySelectorAll<HTMLElement>(".seg").forEach((seg) =>
    seg.querySelectorAll<HTMLButtonElement>("button").forEach((b) => (b.onclick = () => { set(seg.dataset.key!, b.dataset.v!); render(); })),
  );
  m.querySelectorAll<HTMLSelectElement>("select").forEach((sel) => (sel.onchange = () => { set(sel.dataset.key!, sel.value); render(); }));
  m.querySelectorAll<HTMLInputElement>("input[type=range]").forEach((r) => {
    const s = findSetting(r.dataset.key!)!;
    r.oninput = () => { r.nextElementSibling!.textContent = (s.best === s.choices![+r.value] ? STAR : "") + s.choices![+r.value]; };
    r.onchange = () => { set(s.key, s.choices![+r.value]); render(); };
  });
  m.querySelectorAll<HTMLInputElement>("input.text").forEach((t) => (t.onchange = () => set(t.dataset.key!, t.value.trim())));
  m.querySelectorAll<HTMLButtonElement>("[data-profile]").forEach((b) => (b.onclick = () => { set("Profile", b.dataset.profile!); render(); }));
  m.querySelectorAll<HTMLButtonElement>("[data-open]").forEach((b) => (b.onclick = () => openFolder(b.dataset.open!)));
  m.querySelectorAll<HTMLButtonElement>("[data-act]").forEach((b) => (b.onclick = () => act(b.dataset.act!)));
  const play = m.querySelector<HTMLButtonElement>("#play");
  if (play) play.onclick = doPlay;
  const pick = m.querySelector<HTMLButtonElement>("#pick");
  if (pick) pick.onclick = pickFolder;
  const reset = m.querySelector<HTMLButtonElement>("#reset-page");
  if (reset) reset.onclick = () => {
    const p = PAGES.find((x) => x.id === page)!;
    for (const g of p.groups) for (const r of g.rows) set(r.key, DEFAULTS[r.key] ?? "");
    render();
    toast(`${p.title} back to defaults`);
  };
}

async function openFolder(which: string) {
  const extra = which === "game" ? values.GameDir : which === "cache" ? values.CacheDir : undefined;
  try { await call("open_folder", { which, extra }); } catch (e) { toast(String(e), true); }
}

async function act(a: string) {
  if (a.startsWith("open:")) return openFolder(a.slice(5));
  if (a === "classic") {
    await flush();
    try { await call("open_classic"); toast("Opening the classic launcher\u2026"); } catch (e) { toast(String(e), true); }
  }
}

async function pickFolder() {
  const dir = demo ? "D:\\Games\\Title" : await openDialog({ directory: true, title: "Pick the game folder" });
  if (typeof dir !== "string") return;
  try {
    const t = await call<Title>("check_game_dir", { dir });
    boot.title = t;
    set("GameDir", dir);
    render();
    toast(`Game folder set: ${t.exe}`);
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
  if (starting() || !ready()) return;
  // Taken at once: a second press (a double-click, F5) while the question below is open does nothing.
  launching = true;
  // The game runs (or is stuck with no window): Play ends it and starts again, once confirmed.
  let force = false;
  if (running) {
    render();
    if (!(await ask(END_ASK, { title: "ViCity", kind: "warning" }))) {
      launching = false;
      render();
      return;
    }
    force = true;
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
    let started: Started | null = null;
    try {
      started = await call<Started>("play", { force, detailChoices: detailChoices() });
    } catch (e) {
      if (String(e) !== "running") throw e;
      const end = await ask(END_ASK, { title: "ViCity", kind: "warning" });
      if (!end) return;
      started = await call<Started>("play", { force: true, detailChoices: detailChoices() });
    }
    // The game is up: running until the status poll sees it end.
    running = true;
    // Play can change saved settings (a Detail value changed in the game's F10 menu, the cache folder): shown now.
    const fresh = await call<Boot>("boot").catch(() => null);
    if (fresh) for (const [k, v] of Object.entries(fresh.settings)) if (!(k in pending)) values[k] = v;
    if (started?.warnings.length) toast(started.warnings.join("\n\n"), true);
    else toast("Starting… the first start compiles shaders (a progress bar shows it).");
  } catch (e) {
    toast(String(e), true);
  } finally {
    launching = false;
    progress = "";
    playGen++;
    render();
  }
}

async function poll() {
  const gen = playGen;
  const s = await call<string>("status").catch(() => "idle");
  if (gen !== playGen || launching) return;
  const now = s === "running";
  const prep = s === "preparing";
  if (now !== running || prep !== preparing) {
    running = now;
    preparing = prep;
    if (page === "play") render();
  }
}

async function start() {
  boot = await call<Boot>("boot");
  for (const [k, v] of Object.entries(boot.settings)) values[k] = v;
  applyTheme();
  const want = location.hash.slice(1);
  if (NAV.some((n) => n.id === want)) page = want;
  shell();
  render();
  call<CacheInfo>("cache_info", { dir: values.CacheDir ?? "" }).then((c) => { cache = c; if (page === "play") render(); });
  // Whether the game runs (also one started elsewhere, or ended): every two seconds.
  setInterval(poll, 2000);
  if (!demo) {
    await listen<string>("play-progress", (e) => {
      progress = e.payload;
      if (page === "play") render();
    });
  }
  window.addEventListener("keydown", (e) => {
    if (e.key === "F5" || (e.ctrlKey && e.key === "Enter")) { e.preventDefault(); doPlay(); }
    const n = Number(e.key);
    if (!e.ctrlKey && !(e.target instanceof HTMLInputElement) && n >= 1 && n <= NAV.length) go(NAV[n - 1].id);
  });
  window.addEventListener("beforeunload", () => void flush());
}

start().catch((e) => {
  document.body.innerHTML = `<pre class="fatal">${esc(String(e))}</pre>`;
});
