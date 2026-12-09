//! ViCity launcher: a window over the install's `jaxe.ini`, with the game
//! started through `jaxe.ps1 -NoGui` (see `game`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod game;
mod hardware;
mod settings;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::State;

struct App {
    root: Option<PathBuf>,
    hardware: hardware::Hardware,
    /// One settings write at a time.
    io: Mutex<()>,
    /// The `jaxe.ps1 -NoGui` Play started, while it prepares the game.
    preparing: Mutex<Option<std::process::Child>>,
}

impl App {
    fn is_preparing(&self) -> bool {
        let Ok(mut p) = self.preparing.lock() else {
            return false;
        };
        match p.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => true,
            Some(_) => {
                *p = None;
                false
            }
            None => false,
        }
    }
}

type Reply<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl App {
    /// The install, if `jaxe.ps1` is there (else every action that needs it
    /// says so).
    fn install(&self) -> Reply<&Path> {
        match &self.root {
            Some(r) if r.join("jaxe.ps1").is_file() => Ok(r),
            Some(r) => Err(format!(
                "jaxe.ps1 is not in {}. Put ViCity.exe in the install folder, beside jaxe.ps1.",
                r.display()
            )),
            None => Err("The install folder could not be found.".to_owned()),
        }
    }
    fn ini(&self) -> Reply<PathBuf> {
        Ok(self.install()?.join("jaxe.ini"))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Boot {
    root: String,
    root_ok: bool,
    root_problem: Option<String>,
    version: String,
    launcher_version: &'static str,
    settings: BTreeMap<String, String>,
    title: Option<game::Title>,
    hardware: hardware::Hardware,
    auto: hardware::Auto,
}

#[tauri::command]
fn boot(app: State<'_, App>) -> Boot {
    // An older install's settings: the one-time changes jaxe.ps1 makes at its first start, made and saved now.
    // Best effort: a file that cannot be written (read-only, a protected folder) still opens; jaxe.ps1 then
    // makes the changes itself, and saving a pick shows the write error.
    if let (Ok(ini), Ok(_lock)) = (app.ini(), app.io.lock())
        && let Ok(entries) = settings::load(&ini)
    {
        let up = settings::migrate(&entries);
        if !entries.is_empty() && !up.is_empty() {
            let _ = settings::save(&ini, &up);
        }
    }
    boot_of(&app)
}

fn boot_of(app: &App) -> Boot {
    let root = app.root.clone().unwrap_or_default();
    let (root_ok, root_problem) = match app.install() {
        Ok(_) => (true, None),
        Err(e) => (false, Some(e)),
    };
    let mut settings: BTreeMap<String, String> = BTreeMap::new();
    if root_ok {
        if let Ok(entries) = settings::load(&root.join("jaxe.ini")) {
            settings.extend(entries);
        }
        // No game folder saved: the one the classic launcher finds by itself.
        if settings.get("GameDir").is_none_or(|d| d.trim().is_empty())
            && let Some(d) = game::guess_game_dir(&root)
        {
            settings.insert("GameDir".into(), d.display().to_string());
        }
    }
    let title = settings
        .get("GameDir")
        .and_then(|d| game::read_title(Path::new(d)));
    Boot {
        version: game::version(&root),
        root: root.display().to_string(),
        root_ok,
        root_problem,
        launcher_version: env!("CARGO_PKG_VERSION"),
        settings,
        title,
        auto: hardware::auto(&app.hardware),
        hardware: app.hardware.clone(),
    }
}

/// Saves `values` over the settings file. A file `jaxe.ps1` has never
/// written gets `SmoothOnce=4`, else its first start would treat the picks as
/// an old install's and put several back to defaults.
#[tauri::command]
fn save_settings(app: State<'_, App>, values: BTreeMap<String, String>) -> Reply<()> {
    let ini = app.ini()?;
    let _lock = app.io.lock().map_err(err)?;
    let mut values = values;
    let have = settings::load(&ini).map_err(err)?;
    if !have.iter().any(|(k, _)| k == "SmoothOnce") && !values.contains_key("SmoothOnce") {
        values.insert("SmoothOnce".into(), "4".into());
    }
    settings::save(&ini, &values).map(drop).map_err(err)
}

/// Checks a picked game folder: the title in it, or why it is not one.
#[tauri::command]
fn check_game_dir(dir: String) -> Reply<game::Title> {
    let d = Path::new(&dir);
    let t = game::read_title(d).ok_or("This folder has no MicrosoftGame.Config: pick the game's own folder (the one with the game's .exe).")?;
    if !d.join(&t.exe).is_file() {
        return Err(format!("{} is missing from this folder.", t.exe));
    }
    Ok(t)
}

#[tauri::command]
fn play(app: State<'_, App>) -> Reply<()> {
    let root = app.install()?;
    if !root.join("bin").join("jaxe.exe").is_file() {
        return Err("bin\\jaxe.exe is missing. Extract the release zip again (some antivirus tools quarantine it).".into());
    }
    if app.is_preparing() || game::running() {
        return Err("The game is already starting or running.".into());
    }
    let child = game::play(root).map_err(err)?;
    if let Ok(mut p) = app.preparing.lock() {
        *p = Some(child);
    }
    Ok(())
}

/// "running" (jaxe.exe is there), "preparing" (Play's jaxe.ps1 still prepares) or "idle".
#[tauri::command]
fn status(app: State<'_, App>) -> &'static str {
    if game::running() {
        "running"
    } else if app.is_preparing() {
        "preparing"
    } else {
        "idle"
    }
}

#[tauri::command]
async fn cache_info(dir: String) -> game::CacheInfo {
    let path = game::cache_dir(&dir);
    tauri::async_runtime::spawn_blocking(move || game::cache_info(&path))
        .await
        .unwrap_or(game::CacheInfo {
            path: String::new(),
            bytes: 0,
            files: 0,
            has_pipelines: false,
        })
}

/// Opens one of the install's folders: logs, mods, saves, install, game, cache.
#[tauri::command]
fn open_folder(app: State<'_, App>, which: String, extra: Option<String>) -> Reply<()> {
    let root = app.install()?;
    let dir = match which.as_str() {
        "install" => root.to_path_buf(),
        "logs" => root.join("logs"),
        "mods" => root.join("mods"),
        "data" => root.join("data"),
        "game" => PathBuf::from(
            extra
                .filter(|d| !d.is_empty())
                .ok_or("No game folder picked yet.")?,
        ),
        "cache" => game::cache_dir(extra.as_deref().unwrap_or_default()),
        _ => return Err(format!("unknown folder {which}")),
    };
    game::open_folder(&dir).map_err(err)
}

#[tauri::command]
fn open_classic(app: State<'_, App>) -> Reply<()> {
    game::classic(app.install()?).map_err(err)
}

fn main() {
    let app = App {
        root: game::find_root(),
        hardware: hardware::detect(),
        io: Mutex::new(()),
        preparing: Mutex::new(None),
    };
    // `vicity.exe --info`: what the launcher sees (install, settings, PC, Auto), as JSON, for bug reports.
    if std::env::args().any(|a| a == "--info") {
        let boot = boot_of(&app);
        println!(
            "{}",
            serde_json::to_string_pretty(&boot).unwrap_or_default()
        );
        return;
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(app)
        .invoke_handler(tauri::generate_handler![
            boot,
            save_settings,
            check_game_dir,
            play,
            status,
            cache_info,
            open_folder,
            open_classic
        ])
        .run(tauri::generate_context!())
        .expect("the launcher window could not start");
}
