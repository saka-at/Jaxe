// The settings this launcher shows: the keys, choices and defaults of jaxe.ps1
// ($Defaults and its Add-Choice rows), so both launchers read and write the
// same jaxe.ini. Help texts come from jaxe.ps1's English help table (help.json).

import helpJson from "./help.json";

export const help: Record<string, string> = helpJson;
// In jaxe.ps1 the theme also colours its own launcher; this one has its own looks (bottom left).
help.Theme = help.Theme.replace("The colours of this launcher and of the game's F10 menu and F3 panel.", "The colours of the game's F10 menu and F3 panel (and of the classic launcher). This launcher's own look is picked under Tools.").replace(" The launcher changes colour at once, without restarting.", "");
// No suggestions here; the Switches guide is under Tools and at the foot of this page.
help.Extra = help.Extra.replace(" Typing a name suggests switches; the Switches button lists them all.", " The Switches guide (Tools, or the foot of this page) lists them all.");
help.ModMenu = help.ModMenu.replace("Tools > Open VISE Scripts Folder", "Tools › VISE scripts");

/** The top quality choice is marked with a star in the list; never saved with it. */
export const STAR = "★ ";
export const unstar = (v: string) => v.replace(/^★\s*/, "");

export interface Setting {
  key: string;
  label: string;
  choices?: string[];
  /** Choices drawn as a slider (ordered values). */
  slider?: boolean;
  /** Free text (Advanced switches). */
  text?: boolean;
  /** The choice marked best quality. */
  best?: string;
  /** Shown only when this returns true (hardware-dependent rows). */
  when?: (ctx: Ctx) => boolean;
}

export interface Ctx {
  vendor: string;
  rtx: boolean;
}

export interface Page {
  id: string;
  title: string;
  sub: string;
  groups: { title: string; rows: Setting[] }[];
}

export const DEFAULTS: Record<string, string> = {
  GameDir: "", Profile: "Auto", Console: "Profile", Resolution: "Profile", Upscaler: "Profile", UpscaleQuality: "Profile",
  FrameRate: "Profile", FrameGen: "Off", AntiLag: "Off", CrashFix: "Auto", Compile: "Smooth", ModMenu: "On", Window: "Borderless",
  Controls: "Auto", Overlay: "Off", Intro: "Skip", Ultrawide: "Off", Prompts: "Auto", FirstPerson: "Off", Hdr: "Off",
  FsrVersion: "Auto", RayTracing: "Profile", CrashData: "Off", CrashReports: "Ask", Extra: "", CacheDir: "", Theme: "Purple", StreamBudget: "Auto", Vignette: "Off",
  CompileThreads: "Auto", Multiplayer: "Off", DepthOfField: "Off", Ultimate: "On", Mods: "On",
  D_texture_detail: "Profile", D_texture_streaming_quality: "Profile", D_lod_scale: "Profile", D_grass_lod: "Profile",
  D_small_cull_threshold: "Profile", D_directional_shadow_quality: "Profile", D_reflection_quality: "Profile",
  D_global_illumination_quality: "Profile", D_volumetrics_quality: "Profile", D_particle_quality: "Profile",
  D_hair_gpu_memory_budget: "Profile", D_rt_directional_shadows: "Profile", D_rt_dynamic_shadows: "Profile",
  D_motion_blur: "Profile", D_upscaler_sharpening: "Profile", D_exposure: "Profile",
  DetailPreset: "Profile", RecommendSeen: "",
  D_film_grain: "Profile", D_lens_flares: "Profile", D_fov_third_on_foot: "Profile", D_fov_third_vehicle: "Profile",
  D_fov_first_on_foot: "Profile", D_fov_first_vehicle: "Profile", D_hdr_paper_white: "Profile", D_hdr_peak_nits: "Profile",
};

export const PROFILES = [
  { key: "Auto", name: "Auto", line: "Picked for this PC" },
  { key: "Low end", name: "Low end", line: "Series S · 8 GB+ cards" },
  { key: "High end", name: "High end", line: "Series X · 12 GB+ cards" },
  { key: "Ultra", name: "★ Ultra", line: "Maxed · 16 GB+ cards" },
];

const amd = (c: Ctx) => c.vendor === "AMD" || c.vendor === "";
const q5 = ["Profile", "low", "medium", "high", "ultra"];

export const THEMES: Record<string, [string, string]> = {
  Purple: ["#FFA846", "#3A1A5C"], Red: ["#ED1C24", "#161619"], Midnight: ["#38BDF8", "#131A24"],
  Santos: ["#34D399", "#161B19"], Gold: ["#EAB308", "#121216"], Synth: ["#EC4899", "#180E26"], Slate: ["#CBD5E1", "#1C1D21"],
};

export const PAGES: Page[] = [
  {
    id: "graphics", title: "Graphics", sub: "On top of the profile. 'Profile' keeps the profile's choice.",
    groups: [
      { title: "Picture", rows: [
        { key: "Console", label: "Console profile", choices: ["Profile", "Ultra PC", "Series X", "Series S"], best: "Ultra PC" },
        // Experimental, not yet seen on screen: offered in its own list, not as a profile's pick.
        { key: "RayTracing", label: "Ray tracing", choices: ["Profile", "Off (experimental)"] },
        { key: "Resolution", label: "Resolution", choices: ["Profile", "Monitor", "Game", "4K", "1440p", "1080p", "936p", "720p"] },
        { key: "Ultrawide", label: "Ultrawide", choices: ["Off", "Auto (this monitor)", "2560x1080 (21:9)", "3440x1440 (21:9)", "3840x1600 (21:9)", "5120x2160 (21:9)", "3840x1080 (32:9)", "5120x1440 (32:9)"] },
        { key: "Hdr", label: "HDR", choices: ["Off", "On"] },
      ] },
      { title: "Upscaling", rows: [
        { key: "Upscaler", label: "Upscaler", choices: ["Profile", "Game", "DLSS", "FSR", "XeSS", "Off"] },
        { key: "UpscaleQuality", label: "Upscale quality", choices: ["Profile", "Native", "Ultra Quality", "Quality", "Balanced", "Performance", "Ultra Performance"] },
        { key: "FsrVersion", label: "FSR version", choices: ["Auto", "4.1 (FSR 4)", "4.0 (FSR 4)", "3.1 (FSR 3)"], when: amd },
      ] },
      { title: "Frame rate", rows: [
        { key: "FrameRate", label: "Frame rate cap", choices: ["Profile", "30", "40", "45", "50", "60", "75", "90", "120", "Uncapped", "30 game, 60 shown"] },
        { key: "FrameGen", label: "Frame generation", choices: ["Off", "FSR 2x", "MV 2x (experimental)", "XeSS 2x", "XeSS 3x", "XeSS 4x", "XeSS 3x (OptiScaler)", "XeSS 4x (OptiScaler)", "ANR 2x (OptiScaler)", "ANR 3x (OptiScaler)", "ANR 4x (OptiScaler)"] },
        { key: "AntiLag", label: "Anti-Lag 2 (AMD)", choices: ["Off", "On"], when: amd },
      ] },
      { title: "Memory and stability", rows: [
        { key: "StreamBudget", label: "Streaming memory", choices: ["Auto", ...Array.from({ length: 45 }, (_, i) => `${(i + 16) * 100} MB`), "Game's own (6236 MB)"] },
        { key: "CrashFix", label: "AMD crash fix", choices: ["Auto", "On (all AMD cards)", "Off"], when: amd },
      ] },
    ],
  },
  {
    id: "detail", title: "Detail", sub: "The game's own graphics settings, over the profile.",
    groups: [
      { title: "Preset", rows: [
        { key: "DetailPreset", label: "Detail preset", choices: ["Profile", "Potato", "Low", "Medium", "High", "Ultra"], best: "Ultra" },
      ] },
      { title: "World", rows: [
        { key: "D_texture_detail", label: "Textures", choices: ["Profile", "full", "1 level down", "2 levels down"], best: "full" },
        { key: "D_texture_streaming_quality", label: "Texture streaming", choices: q5, best: "ultra" },
        { key: "D_lod_scale", label: "World detail (LOD)", choices: ["Profile", "0.5", "0.75", "1", "1.5"], best: "1.5" },
        { key: "D_grass_lod", label: "Grass detail", choices: ["Profile", "0.25", "0.5", "1", "1.5"], best: "1.5" },
        { key: "D_small_cull_threshold", label: "Small objects", choices: ["Profile", "0", "1", "2", "4"], best: "0" },
      ] },
      { title: "Lighting", rows: [
        { key: "D_directional_shadow_quality", label: "Shadows", choices: q5, best: "ultra" },
        { key: "D_reflection_quality", label: "Reflections", choices: q5, best: "ultra" },
        { key: "D_global_illumination_quality", label: "Global illumination", choices: ["Profile", "low", "medium", "high"], best: "high" },
        { key: "D_volumetrics_quality", label: "Volumetrics (fog, clouds)", choices: q5, best: "ultra" },
        { key: "D_rt_directional_shadows", label: "RT sun shadows", choices: q5, best: "ultra" },
        { key: "D_rt_dynamic_shadows", label: "RT moving shadows", choices: ["Profile", "off", "on"], best: "on" },
      ] },
      { title: "Effects", rows: [
        { key: "D_particle_quality", label: "Particles", choices: q5, best: "ultra" },
        { key: "D_hair_gpu_memory_budget", label: "Hair", choices: q5, best: "ultra" },
        { key: "D_motion_blur", label: "Motion blur", choices: ["Profile", "off", "on"] },
        { key: "Vignette", label: "Vignette", choices: ["Off", "On"] },
        // Film grain and lens flares: ported from larp (GPL-3.0-or-later), commit be515ff.
        { key: "D_film_grain", label: "Film grain", choices: ["Profile", "off", "on"] },
        { key: "D_lens_flares", label: "Lens flares", choices: ["Profile", "off", "on"] },
        { key: "DepthOfField", label: "Depth of field", choices: ["Off", "On"] },
        { key: "D_upscaler_sharpening", label: "Sharpening", slider: true, choices: ["Profile", "off", "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1.0"] },
        { key: "D_exposure", label: "Exposure (brightness)", slider: true, choices: ["Profile", "-1.0", "-0.75", "-0.5", "-0.25", "0.0", "+0.25", "+0.5", "+0.75", "+1.0"] },
      ] },
      // Field of view: ported from larp (GPL-3.0-or-later), commit cd23ba3.
      { title: "Field of view", rows: [
        { key: "D_fov_third_on_foot", label: "Third person, on foot", slider: true, choices: ["Profile", "default", "80", "85", "90", "95", "100", "105", "110", "115", "120"] },
        { key: "D_fov_third_vehicle", label: "Third person, vehicle", slider: true, choices: ["Profile", "default", "80", "85", "90", "95", "100", "105", "110", "115", "120"] },
        { key: "D_fov_first_on_foot", label: "First person, on foot", slider: true, choices: ["Profile", "default", "80", "85", "90", "95", "100", "105", "110", "115", "120"] },
        { key: "D_fov_first_vehicle", label: "First person, vehicle", slider: true, choices: ["Profile", "default", "80", "85", "90", "95", "100", "105", "110", "115", "120"] },
      ] },
      { title: "HDR", rows: [
        { key: "D_hdr_paper_white", label: "HDR paper white (nits)", slider: true, choices: ["Profile", "default", "80", "100", "120", "150", "200", "250", "300", "350", "400", "500"] },
        { key: "D_hdr_peak_nits", label: "HDR peak brightness (nits)", choices: ["Profile", "default", "400", "600", "800", "1000", "1500", "2000", "4000"] },
      ] },
    ],
  },
  {
    id: "system", title: "System", sub: "Window, controls, mods and advanced switches.",
    groups: [
      { title: "Window and controls", rows: [
        { key: "Window", label: "Window", choices: ["Borderless", "Fullscreen", "Windowed", "Borderless (No Signal fix)"] },
        { key: "Controls", label: "Controls", choices: ["Auto", "Mouse and keyboard", "Controller only"] },
        { key: "Prompts", label: "Button icons", choices: ["Auto", "Keyboard", "PlayStation", "Xbox"] },
        { key: "FirstPerson", label: "First-person view", choices: ["Off", "On"] },
        { key: "Intro", label: "Intro videos", choices: ["Skip", "Play"] },
      ] },
      { title: "Mods and online", rows: [
        { key: "ModMenu", label: "Mod menu (VISE, F4)", choices: ["Off", "On"] },
        { key: "Mods", label: "Mods (mods folder)", choices: ["Off", "On"] },
        { key: "Multiplayer", label: "Multiplayer (sixm, F7)", choices: ["Off", "On"] },
        { key: "Ultimate", label: "Ultimate edition", choices: ["Off", "On"] },
      ] },
      { title: "Shaders and diagnostics", rows: [
        { key: "Compile", label: "Shader compiles in play", choices: ["Complete", "Smooth"] },
        { key: "CompileThreads", label: "Shader build threads", choices: ["Auto", "Max", "Fewer", "Few"] },
        { key: "Overlay", label: "F3 overlay at start", choices: ["Off", "On"] },
        { key: "CrashData", label: "Crash data", choices: ["Off", "On"] },
        { key: "CrashReports", label: "Crash reports", choices: ["Ask", "Always", "Never"] },
        { key: "Extra", label: "Advanced switches", text: true },
      ] },
      { title: "Look", rows: [
        { key: "Theme", label: "Game menu theme", choices: Object.keys(THEMES) },
      ] },
    ],
  },
];

/** Settings only the classic launcher shows, with its lists: the settings file (Export / Import Settings) and the
 * profile slots carry them too. Language by its saved name (the classic list shows "Español (Spanish)"). */
const CLASSIC_ONLY: Record<string, string[]> = {
  Language: ["English", "Español", "Português", "Français", "Русский", "Deutsch", "Türkçe", "简体中文", "繁體中文", "한국어", "日本語"],
  UiScale: ["Auto", "75%", "85%", "100%", "115%", "125%", "150%"],
  AutoHideHelp: ["Off", "On"],
  ShowUltraPill: ["Off", "On"],
};

/** Every setting with a fixed list of choices (`jaxe.ps1` `$choices`), the star left off: what a settings file and
 * a profile slot may set. */
export function choiceLists(): Record<string, string[]> {
  const out: Record<string, string[]> = {};
  for (const p of PAGES) for (const g of p.groups) for (const r of g.rows) if (r.choices) out[r.key] = [...r.choices];
  return { ...out, ...CLASSIC_ONLY };
}

/** Quick settings on the Play page. */
export const QUICK = ["Upscaler", "UpscaleQuality", "FrameGen", "FrameRate", "ModMenu", "Intro"];

export function findSetting(key: string): Setting | undefined {
  for (const p of PAGES) for (const g of p.groups) for (const r of g.rows) if (r.key === key) return r;
  return undefined;
}
