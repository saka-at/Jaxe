import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, open as openDialog } from "@tauri-apps/plugin-dialog";
import { logo } from "./logo";
import { DEFAULTS, PAGES, PROFILES, QUICK, STAR, findSetting, help, unstar, type Ctx, type Setting } from "./schema";

// ---- backend ----------------------------------------------------------------

interface Hardware { gpu: string; family: string; vendor: string; rtx: boolean; vramGb: number; ramGb: number; threads: number; cpu: string; monitorWidth: number; monitorHeight: number }
interface Auto { profile: string; upscaler: string; why: string[] }
interface Title { exe: string; titleId: string }
interface Boot { root: string; rootOk: boolean; rootProblem: string | null; version: string; launcherVersion: string; settings: Record<string, string>; title: Title | null; hardware: Hardware; auto: Auto }
interface CacheInfo { path: string; bytes: number; files: number; hasPipelines: boolean }

// Outside Tauri (a plain browser on the dev server) the page runs on made-up data, to work on the look.
// ?demo=running, ?demo=preparing and ?demo=nofolder show those states.
const demo = !isTauri();
const demoState = demo ? (new URLSearchParams(location.search).get("demo") ?? "") : "";
const demoBoot: Boot = {
  root: "D:\\Games\\ViCity", rootOk: true, rootProblem: null, version: "2026.12.09.3", launcherVersion: "0.1.0",
  settings: { GameDir: demoState === "nofolder" ? "" : "D:\\Games\\Title" }, title: demoState === "nofolder" ? null : { exe: "game.exe", titleId: "1A2B3C4D" },
  hardware: { gpu: "NVIDIA GeForce RTX 5050", family: "Other", vendor: "NVIDIA", rtx: true, vramGb: 8, ramGb: 16, threads: 12, cpu: "AMD Ryzen 5 7600 6-Core Processor", monitorWidth: 2560, monitorHeight: 1440 },
  auto: { profile: "Low end", upscaler: "DLSS Performance", why: ["8 GB graphics memory: Low end (High end needs 12 GB+)", "16 GB RAM: Low end (High end needs 24 GB+)", "GeForce RTX: DLSS upscaling (in place of FSR 3.1)"] },
};
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!demo) return invoke<T>(cmd, args);
  const fake: Record<string, unknown> = {
    boot: demoBoot, status: demoState === "running" || demoState === "preparing" ? demoState : "idle", save_settings: null, play: null, open_folder: null, open_classic: null,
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
let toastTimer = 0;
const pending: Record<string, string> = {};
let saveTimer = 0;
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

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
  document.querySelectorAll<HTMLElement>(".sw").forEach((s) => s.classList.toggle("on", s.dataset.look === look));
  const n = document.querySelector(".themes .tname");
  if (n) n.textContent = LOOKS.find((l) => l.id === look)!.name;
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

// ---- controls -----------------------------------------------------------------

const CHEVRON = '<svg viewBox="0 0 24 24"><path d="M6 9l6 6 6-6" stroke-linecap="round" stroke-linejoin="round"/></svg>';

function optLabel(s: Setting, c: string): string {
  const t = c === "Profile" ? shown(s.key, c) : c;
  return s.best === c ? STAR + t : t;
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
  const dot = text.indexOf(" \u00b7 ");
  const label = dot > 0 ? `${esc(text.slice(0, dot))} <em>${esc(text.slice(dot + 1))}</em>` : esc(text);
  return `<button class="dd ${menu?.key === s.key ? "open" : ""}" data-dd="${s.key}" aria-haspopup="listbox" ${menu?.key === s.key ? 'aria-expanded="true"' : ""}><span class="v">${label}</span>${CHEVRON}</button>`;
}

function row(s: Setting): string {
  const changed = (values[s.key] ?? "") !== (DEFAULTS[s.key] ?? "");
  return `<div class="row" data-help="${s.key}">
    <div class="rl"><span class="ch-dot ${changed ? "on" : ""}" title="${changed ? "Changed from the default" : ""}"></span>${esc(s.label)}</div>
    <div class="rc">${control(s)}</div>
  </div>`;
}

// ---- dropdown menu ----------------------------------------------------------------

let menu: { key: string; btn: HTMLElement; el: HTMLElement; act: number } | null = null;

function openMenu(btn: HTMLElement) {
  const key = btn.dataset.dd!;
  if (menu?.key === key) return closeMenu();
  closeMenu();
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
    const h = 34 + rnd() * 58;
    back += `<rect x="${f(x)}" y="${f(120 - h)}" width="${f(w)}" height="${f(h)}"/>`;
    if (rnd() < 0.2) back += `<rect x="${f(x + w / 2 - 1)}" y="${f(120 - h - 14)}" width="2" height="14"/>`;
    x += w + rnd() * 6;
  }
  for (let x = -6; x < 1210; ) {
    const w = 16 + rnd() * 34;
    const h = 14 + rnd() * 38;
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
    svg("skyline", `<g class="b2">${back}</g><g class="b">${front}</g><g class="palms" fill="none" stroke-width="2.6" stroke-linecap="round">${palm(70, 88)}${palm(118, 70)}${palm(1040, 80)}</g>`) +
    lit.map((l, i) => svg(`lights l${i + 1}`, l)).join("")
  );
})();

const ICON_PLAY = '<svg viewBox="0 0 24 24"><path d="M7 4.5v15a1 1 0 0 0 1.5.86l12.4-7.5a1 1 0 0 0 0-1.72L8.5 3.64A1 1 0 0 0 7 4.5z"/></svg>';
const ICON_FOLDER = '<svg viewBox="0 0 24 24"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>';
const ICON_RESTART = '<svg viewBox="0 0 24 24"><path d="M3 12a9 9 0 1 0 3-6.7"/><path d="M3 3v5h5"/></svg>';

function hero(): string {
  const busy = preparing || (launching && !asking);
  const [tone, eyebrow] = !boot.rootOk ? ["bad", "Install problem"] : !boot.title ? ["warn", "One step left"] : busy ? ["busy", "Preparing"] : running ? ["", "Game running"] : ["", "Ready"];
  const headline = !boot.rootOk ? "Install not found" : !boot.title ? "Find your game" : busy ? "Getting ready" : running ? "Game on" : "Ready to play";
  let below: string;
  if (!boot.rootOk) below = `<p class="problem">${esc(boot.rootProblem ?? "")}</p>`;
  else if (!boot.title) below = `<p class="problem">The folder with MicrosoftGame.Config and the game's .exe. Pick it once; ViCity remembers it.</p>`;
  else {
    const up = shown("Upscaler", values.Upscaler).replace("Profile \u00b7 ", "");
    const chips = [
      `<span class="chip hot" style="--i:0">${esc(profileNow())}</span>`,
      `<span class="chip" style="--i:1">${esc(up === "Off" ? "No upscaling" : `${up} ${qualityNow()}`)}</span>`,
      values.FrameGen !== "Off" ? `<span class="chip" style="--i:2">${esc(values.FrameGen)}</span>` : "",
      `<span class="chip" style="--i:3">${cache?.hasPipelines ? "Shaders compiled" : "First start compiles shaders"}</span>`,
    ];
    below = `<div class="chips">${chips.join("")}</div>`;
  }
  // Without a game folder the big button picks one.
  const needDir = boot.rootOk && !boot.title;
  const cls = busy ? "busy" : running ? "restart" : needDir ? "pickdir" : "";
  const label = busy
    ? `<span class="spinner"></span><span>PREPARING</span>`
    : running
      ? `${ICON_RESTART}<span>RESTART</span>`
      : needDir
        ? `${ICON_FOLDER}<span>PICK FOLDER</span>`
        : `${ICON_PLAY}<span>PLAY</span>`;
  const hint = busy
    ? `<div class="track"></div><span class="step" data-k="${esc(progress)}">${esc(progress ? `${progress}\u2026` : "Starting\u2026")}</span>`
    : running
      ? `<span>Ends the game and starts it again</span>`
      : ready()
        ? `<kbd>F5</kbd><span>starts the game</span>`
        : needDir
          ? `<span>Then Play starts the game</span>`
          : "";
  return `
  <section class="hero reveal" style="--i:0">
    <div class="stars"></div><div class="sun-glow"></div><div class="floor"></div>${SKYLINE}
    <div class="hero-copy">
      <div class="eyebrow"><span class="dot ${tone}"></span><span>${eyebrow}</span></div>
      <h1 class="display">${words(headline)}</h1>
      ${below}
    </div>
    <div class="hero-act">
      <div class="sun"></div>
      <button class="play ${cls}" id="play" ${needDir ? "data-pick" : ""} ${(ready() && !busy) || needDir ? "" : "disabled"} title="${running ? "End the running game and start it again" : ""}">
        <span class="halo"></span><span class="fill"></span><span class="in">${label}</span>
      </button>
      <div class="hint ${busy ? "busy" : ""}">${hint}</div>
    </div>
  </section>`;
}

const LEVEL: Record<string, number> = { "Low end": 2, "High end": 3, Ultra: 4 };

function playPage(): string {
  const hw = boot.hardware;
  const tag = hw.rtx ? `<span class="tag ok">DLSS ready</span>` : hw.family !== "Other" ? `<span class="tag">${esc(hw.family)}</span>` : "";
  const pi = PROFILES.findIndex((p) => p.key === values.Profile);
  const profiles = PROFILES.map((p) => {
    const lv = LEVEL[p.key === "Auto" ? boot.auto.profile : p.key] ?? 2;
    return `<button class="pcard ${values.Profile === p.key ? "on" : ""}" data-profile="${p.key}">
      <span class="bars">${[1, 2, 3, 4].map((n) => `<i class="${n <= lv ? "f" : ""}"></i>`).join("")}</span>
      <b>${esc(p.name)}</b><small>${esc(p.key === "Auto" ? `Picks ${boot.auto.profile}` : p.line)}</small></button>`;
  }).join("");
  const quick = QUICK.map((k) => findSetting(k)).filter((s): s is Setting => !!s).map(row).join("");
  const pct = cache ? (cache.hasPipelines ? 100 : Math.min(95, Math.round((cache.bytes / 2.2e9) * 100))) : 0;
  const stat = (n: number, unit: string, k: string, of: number) =>
    `<div class="stat"><div class="n"><span data-count="${n}">${n}</span><small>${unit}</small></div><div class="k">${k}</div><div class="meter"><i style="--w:${Math.min(100, (n / of) * 100)}%"></i></div></div>`;
  return `${hero()}
  <section class="bento">
    <div class="card s5 reveal" style="--i:1">
      <h3>Your PC</h3>
      <div class="gpu">${esc(hw.gpu || "Unknown graphics card")}${tag}</div>
      <div class="cpu">${esc(hw.cpu || "Unknown processor")}</div>
      <div class="stats">${stat(hw.vramGb, "GB", "Video memory", 16)}${stat(hw.ramGb, "GB", "Memory", 32)}${stat(hw.threads, "", "Threads", 32)}</div>
    </div>
    <div class="card s7 reveal" style="--i:2">
      <div class="ch"><h3>Profile</h3><span class="note">Auto picks <b>${esc(boot.auto.profile)}</b> on this PC</span></div>
      <div class="pcards"><span class="hl" style="--i:${pi}"></span>${profiles}</div>
      <ul class="why">${boot.auto.why.map((w) => `<li>${esc(w)}</li>`).join("")}</ul>
    </div>
    <div class="card s7 reveal" style="--i:3">
      <div class="ch"><h3>Quick settings</h3><span class="note">More under Graphics and Detail</span></div>
      <div class="rows">${quick}</div>
    </div>
    <div class="stack s5">
      <div class="card folder reveal" style="--i:4">
        <h3>Game folder</h3>
        <div class="path">${esc(values.GameDir || "Not picked yet")}</div>
        ${boot.title ? `<div class="sub"><span class="tag">${esc(boot.title.exe)}</span><span class="tag">${esc(boot.title.titleId)}</span></div>` : ""}
        <div class="btns">
          <button class="btn ${boot.title ? "" : "acc"}" data-pick>${ICON_FOLDER}${boot.title ? "Change" : "Pick folder"}</button>
          ${values.GameDir ? `<button class="btn" data-open="game"><svg viewBox="0 0 24 24"><path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>Open</button>` : ""}
        </div>
      </div>
      <div class="card reveal" style="--i:5">
        <h3>Shader cache</h3>
        <div class="cache">
          <div class="ring-wrap">
            <svg class="ring" viewBox="0 0 76 76"><defs><linearGradient id="ringgrad" x1="0" y1="0" x2="1" y2="1"><stop offset="0" style="stop-color:var(--a1)"/><stop offset="1" style="stop-color:var(--a2)"/></linearGradient></defs>
              <circle class="bg" cx="38" cy="38" r="32"/><circle class="fg" cx="38" cy="38" r="32" style="stroke-dashoffset:${(201 * (1 - pct / 100)).toFixed(1)}"/></svg>
            <span class="pct">${cache ? `${pct}%` : ""}</span>
          </div>
          <div><div class="big">${cache ? gb(cache.bytes) : "\u2026"}</div><div class="note">${cache ? (cache.hasPipelines ? "Compiled: starts are quick" : "The first start compiles shaders") : "Looking\u2026"}</div></div>
        </div>
      </div>
    </div>
  </section>`;
}

function settingsPage(id: string): string {
  const p = PAGES.find((x) => x.id === id)!;
  let i = 1;
  return `<section class="head reveal" style="--i:0"><h1>${words(p.title)}</h1><p>${esc(p.sub)}</p></section>
  ${p.groups
    .map((g) => {
      const rows = g.rows.filter((r) => !r.when || r.when(ctx()));
      return rows.length ? `<section class="card reveal" style="--i:${i++}"><h3>${esc(g.title)}</h3><div class="rows">${rows.map(row).join("")}</div></section>` : "";
    })
    .join("")}
  <div class="pagefoot reveal" style="--i:${i}"><button class="btn" id="reset-page"><svg viewBox="0 0 24 24"><path d="M3 12a9 9 0 1 0 3-6.7"/><path d="M3 3v5h5"/></svg>Reset this page</button></div>`;
}

const TOOLS: { title: string; text: string; act: string; icon: string }[] = [
  { title: "Logs", text: "Every run writes a log and the settings it used. Attach them to a bug report.", act: "open:logs", icon: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M9 13h6M9 17h4"/>' },
  { title: "Mods folder", text: "A mod's .dll or .asi goes here; it loads at the next start.", act: "open:mods", icon: '<path d="M10 3h4v3a2 2 0 1 0 4 0V3h3v7h-3a2 2 0 1 0 0 4h3v7h-7v-3a2 2 0 1 0-4 0v3H3v-7h3a2 2 0 1 0 0-4H3V3z"/>' },
  { title: "Saves and data", text: "Your saves (data\\<title id>\\saves) and their automatic backups.", act: "open:data", icon: '<path d="M5 3h11l3 3v13a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M7 3v5h8V3M7 21v-7h10v7"/>' },
  { title: "Shader cache", text: "Compiled shaders, shared by every install (several GB).", act: "open:cache", icon: '<path d="M12 3l9 5-9 5-9-5z"/><path d="M3 13l9 5 9-5"/>' },
  { title: "Install folder", text: "Where ViCity, jaxe.ps1 and bin\\ live.", act: "open:install", icon: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>' },
  { title: "Classic launcher", text: "Compile shaders, import saves, check for updates, send feedback and every tool not moved here yet.", act: "classic", icon: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 9h18M7 6.5h.01M10 6.5h.01"/>' },
];
const ARROW = '<svg viewBox="0 0 24 24"><path d="M7 17L17 7M8 7h9v9"/></svg>';

function toolsPage(): string {
  return `<section class="head reveal" style="--i:0"><h1>${words("Tools")}</h1><p>Folders, and the classic launcher for everything not moved here yet.</p></section>
  <section class="tools">${TOOLS.map(
    (t, i) => `<button class="tool reveal" style="--i:${i + 1}" data-act="${t.act}"><span class="ico"><svg viewBox="0 0 24 24">${t.icon}</svg></span><b>${esc(t.title)}${ARROW}</b><small>${esc(t.text)}</small></button>`,
  ).join("")}</section>
  <section class="card about reveal" style="--i:7">${logo("about")}<div>
    <div class="name">ViCity</div>
    <div class="kv">
      <b>Launcher</b><span>${esc(boot.launcherVersion)}</span>
      <b>Build</b><span>${esc(boot.version || "unknown")}</span>
      <b>Install</b><span>${esc(boot.root)}</span>
    </div>
  </div></section>`;
}

// ---- shell ------------------------------------------------------------------------

const NAV = [
  { id: "play", name: "Play", icon: '<path d="M7 4.5v15a1 1 0 0 0 1.5.86l12.4-7.5a1 1 0 0 0 0-1.72L8.5 3.64A1 1 0 0 0 7 4.5z"/>' },
  { id: "graphics", name: "Graphics", icon: '<rect x="3" y="4" width="18" height="13" rx="2"/><path d="M8 21h8M12 17v4"/>' },
  { id: "detail", name: "Detail", icon: '<path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/>' },
  { id: "system", name: "System", icon: '<rect x="4" y="4" width="16" height="16" rx="2"/><rect x="9" y="9" width="6" height="6"/><path d="M9 1v3M15 1v3M9 20v3M15 20v3M20 9h3M20 14h3M1 9h3M1 14h3"/>' },
  { id: "tools", name: "Tools", icon: '<path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.6 2.6-2.4-.6-.6-2.4z"/>' },
];

function shell() {
  $("#app").innerHTML = `
  <header class="bar" data-tauri-drag-region>
    ${logo("bar")}
    <span class="brand" data-tauri-drag-region>ViCity</span>
    ${boot.version ? `<span class="chip-ver" data-tauri-drag-region>build ${esc(boot.version)}</span>` : ""}
    <span class="spacer" data-tauri-drag-region></span>
    <div class="win">
      <button id="w-min" title="Minimize"><svg viewBox="0 0 12 12"><path d="M2 6h8"/></svg></button>
      <button id="w-max" title="Maximize"><svg viewBox="0 0 12 12"><rect x="2.5" y="2.5" width="7" height="7" rx="1"/></svg></button>
      <button id="w-close" class="x" title="Close"><svg viewBox="0 0 12 12"><path d="M3 3l6 6M9 3l-6 6"/></svg></button>
    </div>
  </header>
  <nav class="rail">
    <div class="navs"><span class="pill"></span>
      ${NAV.map((n, i) => `<button class="nav" data-page="${n.id}"><svg viewBox="0 0 24 24">${n.icon}</svg><span>${n.name}</span><kbd>${i + 1}</kbd></button>`).join("")}
    </div>
    <span class="grow"></span>
    <div class="themes">
      <div class="label">Look</div>
      <div class="swatches">${LOOKS.map((l) => `<button class="sw" data-look="${l.id}" title="${l.name}" aria-label="${l.name} look" style="--s1:${l.a1};--s2:${l.a2}"></button>`).join("")}</div>
      <div class="tname"></div>
    </div>
    <div class="hwmini"><i></i><span>${esc(boot.hardware.gpu || "Unknown graphics card")}</span></div>
  </nav>
  <main id="main"></main>
  <footer class="dock" id="help"></footer>
  <div class="toast" id="toast"></div>
  <div id="layer"></div>`;
  $("#w-min").onclick = () => !demo && getCurrentWindow().minimize();
  $("#w-max").onclick = () => !demo && getCurrentWindow().toggleMaximize();
  $("#w-close").onclick = async () => { await flush(); if (!demo) getCurrentWindow().close(); };
  document.querySelectorAll<HTMLButtonElement>(".nav").forEach((b) => (b.onclick = () => go(b.dataset.page!)));
  document.querySelectorAll<HTMLButtonElement>(".sw").forEach((b) => (b.onclick = (e) => setLook(b.dataset.look!, e.clientX, e.clientY)));
  $("#main").addEventListener("scroll", closeMenu, { passive: true });
  paintLook();
}

let helpKey: string | undefined = "\0";
function setHelp(key?: string) {
  if (key === helpKey) return;
  helpKey = key;
  let title: string;
  let body: string;
  if (!key) {
    const p = PAGES.find((x) => x.id === page);
    title = page === "play" ? "Tip" : (p?.title ?? "Tools");
    body = esc(page === "play" ? "Point at a setting to see what it does. Changes save by themselves; F5 starts the game." : (p?.sub ?? "Folders and the classic launcher."));
  } else {
    title = findSetting(key)?.label ?? key;
    body = esc(help[key] ?? "").replace(/\n/g, "<br>");
  }
  $("#help").innerHTML = `<span class="q">${key ? "?" : "i"}</span><div class="txt"><div class="ht">${esc(title)}</div><div class="hb">${body}</div></div>`;
}

// ---- rendering: the page is rebuilt as text and the live DOM brought in line with it,
// so what stays stays (its CSS transitions run) and only what is new animates in.

const LIVE = ["--mx", "--my", "--mxp", "--myp"];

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
  // The pointer's light and the Play button's lean are set live, not by the template: kept.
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

let shownPage = "";
let entered = 0;

function render() {
  document.querySelectorAll<HTMLButtonElement>(".nav").forEach((b) => b.classList.toggle("on", b.dataset.page === page));
  movePill();
  const m = $("#main");
  const fresh = shownPage !== page || !m.firstElementChild;
  if (fresh) {
    shownPage = page;
    closeMenu();
    entered = performance.now();
    helpKey = "\0";
  }
  const body = page === "play" ? playPage() : page === "tools" ? toolsPage() : settingsPage(page);
  // The page-enter animation runs once; a render while it runs keeps the class so it is not cut short.
  const html = `<div class="page ${performance.now() - entered < 1600 ? "enter" : ""}">${body}</div>`;
  if (fresh) {
    m.innerHTML = html;
    m.scrollTop = 0;
    countUp(m);
  } else {
    const t = document.createElement("div");
    t.innerHTML = html;
    morph(m.firstElementChild!, t.firstElementChild!);
  }
  wire(m);
  setHelp();
}

/** The ambient motion rests while the game runs or the window is not in front (it costs GPU time). */
function rest() {
  document.documentElement.classList.toggle("idle", running || document.hidden || !document.hasFocus());
}

function movePill() {
  const on = document.querySelector<HTMLElement>(".nav.on");
  const pill = document.querySelector<HTMLElement>(".pill");
  if (on && pill) pill.style.transform = `translateY(${on.offsetTop}px)`;
}

function countUp(root: HTMLElement) {
  if (reduced) return;
  root.querySelectorAll<HTMLElement>("[data-count]").forEach((el) => {
    const to = Number(el.dataset.count);
    const t0 = performance.now() + 350;
    const step = (now: number) => {
      const k = Math.min(1, Math.max(0, (now - t0) / 1100));
      el.textContent = String(Math.round(to * (1 - Math.pow(2, -10 * k))));
      if (k < 1) requestAnimationFrame(step);
      else el.textContent = String(to);
    };
    el.textContent = "0";
    requestAnimationFrame(step);
  });
}

function go(id: string) {
  if (id === page) return;
  page = id;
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
  m.querySelectorAll<HTMLButtonElement>("[data-act]").forEach((b) => (b.onclick = () => act(b.dataset.act!)));
  m.querySelectorAll<HTMLButtonElement>("[data-pick]").forEach((b) => (b.onclick = pickFolder));
  const play = m.querySelector<HTMLButtonElement>("#play");
  if (play) play.onclick = play.hasAttribute("data-pick") ? pickFolder : doPlay;
  const reset = m.querySelector<HTMLButtonElement>("#reset-page");
  if (reset) reset.onclick = () => {
    const p = PAGES.find((x) => x.id === page)!;
    for (const g of p.groups) for (const r of g.rows) set(r.key, DEFAULTS[r.key] ?? "");
    render();
    toast(`${p.title} back to defaults`);
  };
}

/** The pointer's light on cards, and the Play button leaning toward it. */
function pointer(e: PointerEvent) {
  const t = e.target as Element;
  const card = t.closest?.<HTMLElement>(".card, .tool");
  if (card) {
    const r = card.getBoundingClientRect();
    card.style.setProperty("--mx", `${e.clientX - r.left}px`);
    card.style.setProperty("--my", `${e.clientY - r.top}px`);
  }
  const play = document.querySelector<HTMLElement>("#play");
  if (!play || reduced) return;
  const r = play.getBoundingClientRect();
  const dx = e.clientX - (r.left + r.width / 2);
  const dy = e.clientY - (r.top + r.height / 2);
  const near = !play.hasAttribute("disabled") && Math.abs(dx) < r.width && Math.abs(dy) < r.height * 1.6;
  play.style.setProperty("--mxp", near ? `${(dx * 0.12).toFixed(1)}px` : "0px");
  play.style.setProperty("--myp", near ? `${(dy * 0.18).toFixed(1)}px` : "0px");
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
      // The backend just found the game running: the page says so behind the question.
      running = true;
      asking = true;
      render();
      const end = await ask(END_ASK, { title: "ViCity", kind: "warning" }).finally(() => (asking = false));
      if (!end) return;
      started = await call<Started>("play", { force: true, detailChoices: detailChoices() });
    }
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

async function poll() {
  const gen = playGen;
  const s = await call<string>("status").catch(() => "idle");
  if (gen !== playGen || launching) return;
  const now = s === "running";
  const prep = s === "preparing";
  if (now !== running || prep !== preparing) {
    running = now;
    preparing = prep;
    rest();
    if (page === "play" && shownPage) render();
  }
}

async function start() {
  boot = await call<Boot>("boot");
  for (const [k, v] of Object.entries(boot.settings)) values[k] = v;
  const want = location.hash.slice(1);
  if (NAV.some((n) => n.id === want)) page = want;
  shell();
  // The first picture already says whether the game runs.
  await poll();
  document.documentElement.classList.add("still");
  render();
  requestAnimationFrame(() => requestAnimationFrame(() => document.documentElement.classList.remove("still")));
  rest();
  window.addEventListener("focus", rest);
  window.addEventListener("blur", rest);
  document.addEventListener("visibilitychange", rest);
  call<CacheInfo>("cache_info", { dir: values.CacheDir ?? "" }).then((c) => { cache = c; if (page === "play") render(); });
  // Whether the game runs (also one started elsewhere, or ended): every two seconds.
  setInterval(poll, 2000);
  if (!demo) {
    await listen<string>("play-progress", (e) => {
      progress = e.payload;
      if (page === "play") render();
    });
  }
  document.addEventListener("pointermove", pointer, { passive: true });
  document.addEventListener("pointerdown", (e) => {
    if (menu && !menu.el.contains(e.target as Node) && !menu.btn.contains(e.target as Node)) closeMenu();
  });
  window.addEventListener("resize", () => { closeMenu(); movePill(); });
  window.addEventListener("keydown", (e) => {
    if (menuKey(e)) return;
    if (e.key === "F5" || (e.ctrlKey && e.key === "Enter")) { e.preventDefault(); doPlay(); }
    const n = Number(e.key);
    if (!e.ctrlKey && !(e.target instanceof HTMLInputElement) && n >= 1 && n <= NAV.length) go(NAV[n - 1].id);
  });
  window.addEventListener("beforeunload", () => void flush());
  // Headless Edge (screenshots of the dev preview) focuses Play at load and scrolls to it.
  if (demo) setTimeout(() => ($("#main").scrollTop = 0), 600);
}

start().catch((e) => {
  document.body.innerHTML = `<pre class="fatal">${esc(String(e))}</pre>`;
});
