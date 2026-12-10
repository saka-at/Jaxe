//! ViCity launcher: a window over the install's `jaxe.ini` that prepares and
//! starts the game itself (`start`, a port of `jaxe.ps1`'s Play).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod addons;
mod fetch;
mod game;
mod hardware;
mod launch;
mod reports;
mod saves;
mod settings;
mod shaders;
mod start;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

struct App {
    root: Option<PathBuf>,
    hardware: hardware::Hardware,
    /// One settings write at a time.
    io: Mutex<()>,
    /// Play is preparing the game (downloads, files) and has not started it yet.
    preparing: AtomicBool,
    /// The game Play started (kept so its handle stays open while it runs).
    game: Mutex<Option<std::process::Child>>,
    /// Shaders are being compiled (`compile_shaders`).
    compiling: AtomicBool,
    /// The engine compiling them, for Stop.
    compile: Mutex<Option<std::process::Child>>,
    /// Stop was pressed for the compile that runs.
    stop: AtomicBool,
    /// One change of the saves at a time.
    saves_io: Mutex<()>,
}

/// Clears `preparing` (or `compiling`) however Play (or the compile) ends.
struct Preparing<'a>(&'a AtomicBool);

impl Drop for Preparing<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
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
    /// Settings recommended for this PC, for the player to take or leave.
    recommend: hardware::Recommendation,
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
        recommend: hardware::recommend(&app.hardware),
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

/// Play: prepares and starts the game (see `start`), telling the window each
/// step (`play-progress`). The game already running: the answer is the error
/// "running" unless `force`, which ends it first (as the classic launcher's
/// "End it and start again?").
#[tauri::command]
async fn play(
    handle: AppHandle,
    force: bool,
    detail_choices: BTreeMap<String, Vec<String>>,
) -> Reply<start::Started> {
    let app = handle.state::<App>();
    let root = app.install()?.to_path_buf();
    if app
        .preparing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("The game is already starting.".into());
    }
    // Shaders being compiled: jaxe.exe already runs (and Restart would end the compile).
    if app.compiling.load(Ordering::SeqCst) {
        app.preparing.store(false, Ordering::SeqCst);
        return Err(
            "Shaders are compiling. Wait until they are done, or stop the compile on Home.".into(),
        );
    }
    // A save action copying the saves (Back up, Export, Restore...): the game would write them meanwhile. Checked
    // after `preparing` is set, which a save action checks after it takes the lock: one of the two waits.
    if matches!(
        app.saves_io.try_lock(),
        Err(std::sync::TryLockError::WouldBlock)
    ) {
        app.preparing.store(false, Ordering::SeqCst);
        return Err("The saves are being copied. Start the game once that is done.".into());
    }
    let h = handle.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let app = h.state::<App>();
        let _preparing = Preparing(&app.preparing);
        if game::running() {
            if !force {
                return Err("running".to_owned());
            }
            let _ = h.emit("play-progress", "Ending the running game");
            game::end_game();
        }
        let say = |m: &str| {
            let _ = h.emit("play-progress", m);
        };
        let inp = start::Input {
            root: &root,
            hw: &app.hardware,
            detail_choices: &detail_choices,
            io: &app.io,
        };
        let (started, child) = start::start(&inp, &say)?;
        if let Ok(mut g) = app.game.lock() {
            *g = Some(child);
        }
        Ok(started)
    })
    .await
    .map_err(err)?
}

/// "compiling" (the shader compile runs), "running" (jaxe.exe is there), "preparing" (Play still prepares) or
/// "idle".
#[tauri::command]
fn status(app: State<'_, App>) -> &'static str {
    if app.compiling.load(Ordering::SeqCst) {
        "compiling"
    } else if app.preparing.load(Ordering::SeqCst) {
        "preparing"
    } else if game::running() {
        "running"
    } else {
        "idle"
    }
}

/// Compiles every shader the game has met, ahead of play (`fresh`: all of them again, the compiled ones set
/// aside first), telling the window (`compile-progress`). Not while the game runs or starts.
#[tauri::command]
async fn compile_shaders(handle: AppHandle, fresh: bool) -> Reply<shaders::Compiled> {
    let app = handle.state::<App>();
    let root = app.install()?.to_path_buf();
    if app
        .compiling
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Shaders are already compiling.".into());
    }
    let busy = if app.preparing.load(Ordering::SeqCst) {
        Some("The game is starting. Compile after it, with the game closed.")
    } else if game::running() {
        Some("Close the game first, then compile the shaders.")
    } else {
        None
    };
    if let Some(why) = busy {
        app.stop.store(false, Ordering::SeqCst);
        app.compiling.store(false, Ordering::SeqCst);
        return Err(why.into());
    }
    let h = handle.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let app = h.state::<App>();
        let _compiling = Preparing(&app.compiling);
        let choices = BTreeMap::new();
        let inp = start::Input {
            root: &root,
            hw: &app.hardware,
            detail_choices: &choices,
            io: &app.io,
        };
        let step = |s: shaders::Step| {
            let _ = h.emit("compile-progress", s);
        };
        // A Stop pressed before this call came counts (the window shows Stop at once); it is spent here.
        let done = shaders::compile(&inp, fresh, &step, &app.compile, &app.stop);
        app.stop.store(false, Ordering::SeqCst);
        done
    })
    .await
    .map_err(err)?
}

/// Stops the shader compile that runs; what it made is kept.
#[tauri::command]
fn stop_compile(app: State<'_, App>) {
    shaders::stop(&app.compile, &app.stop);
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

/// The saved settings with their defaults, and the game's title id (from the saved or found game folder).
fn saved(root: &Path) -> (launch::Settings, Option<String>) {
    let s =
        launch::Settings::from_entries(&settings::load(&root.join("jaxe.ini")).unwrap_or_default());
    let dir = if s.get("GameDir").trim().is_empty() {
        game::guess_game_dir(root)
    } else {
        Some(PathBuf::from(s.get("GameDir")))
    };
    let tid = dir.and_then(|d| game::read_title(&d)).map(|t| t.title_id);
    (s, tid)
}

/// A crash of the game the launcher has not asked about yet (see `reports::check`); remembered as asked about.
#[tauri::command]
async fn crash_check(handle: AppHandle) -> Option<reports::Crash> {
    // Off the window's thread: the newest error log is read whole.
    tauri::async_runtime::spawn_blocking(move || crash_check_now(&handle.state::<App>()))
        .await
        .ok()
        .flatten()
}

fn crash_check_now(app: &App) -> Option<reports::Crash> {
    let root = app.install().ok()?;
    let (s, tid) = saved(root);
    let ini = root.join("jaxe.ini");
    reports::check(root, &tid?, s.get("CrashSeen"), &|stamp| {
        if let Ok(_lock) = app.io.lock() {
            let _ = settings::save(
                &ini,
                &BTreeMap::from([("CrashSeen".to_owned(), stamp.to_owned())]),
            );
        }
    })
}

/// Sends a crash report or feedback to the developers (`reports::send`). The answer is the text to show: Ok when
/// it was sent, Err when not.
#[tauri::command]
async fn send_report(
    handle: AppHandle,
    kind: String,
    message: String,
    with_logs: bool,
) -> Reply<String> {
    if kind != "crash" && kind != "feedback" {
        return Err(format!("unknown report {kind}"));
    }
    let root = handle.state::<App>().install()?.to_path_buf();
    let h = handle.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let app = h.state::<App>();
        let (s, title_id) = saved(&root);
        let ctx = reports::Ctx {
            root: &root,
            title_id,
            // The version jaxe.ps1 reports (its fallbacks included), so both launchers name an install alike.
            version: game::release_version(&root),
            hw: &app.hardware,
            profile: s.get("Profile").to_owned(),
            lang: s.get("Language").to_owned(),
            tester_key: s.get("TesterKey").to_owned(),
        };
        let r = reports::send(&ctx, &kind, &message, with_logs);
        let text = reports::result_text(&r);
        if r.ok { Ok(text) } else { Err(text) }
    })
    .await
    .map_err(err)?
}

/// Puts the logs zip on the desktop; its path.
#[tauri::command]
async fn save_logs(app: State<'_, App>) -> Reply<String> {
    let root = app.install()?.to_path_buf();
    tauri::async_runtime::spawn_blocking(move || {
        let (_, tid) = saved(&root);
        reports::save_logs(&root, tid.as_deref()).map(|p| p.display().to_string())
    })
    .await
    .map_err(err)?
}

/// The install and the title its saves are kept under.
fn save_place(app: &App) -> Reply<(PathBuf, String)> {
    let root = app.install()?.to_path_buf();
    let tid = saved(&root).1.ok_or(
        "Pick the game folder first (the one with MicrosoftGame.Config and the game's .exe).",
    )?;
    Ok((root, tid))
}

/// Saves change only with the game closed (it writes them while it runs) and not while Play prepares (it backs
/// them up).
fn saves_free(app: &App) -> Reply<()> {
    if app.preparing.load(Ordering::SeqCst) {
        return Err("The game is starting. Change saves with the game closed.".into());
    }
    if game::running() && !app.compiling.load(Ordering::SeqCst) {
        return Err("Close the game first: it writes the saves while it runs.".into());
    }
    Ok(())
}

/// How a save action may run.
#[derive(Clone, Copy, PartialEq)]
enum SaveUse {
    /// Reads only what is there (the list): any time.
    Look,
    /// Changes the backups, not the saves (delete one): one at a time.
    Backups,
    /// Copies the saves or puts others in place: one at a time, and only with the game closed (it writes
    /// them while it runs; a copy made meanwhile can hold a half-written save).
    Saves,
}

/// Runs a save action off the window's thread.
async fn with_saves<T: Send + 'static>(
    handle: AppHandle,
    to: SaveUse,
    f: impl FnOnce(&Path, &str) -> Reply<T> + Send + 'static,
) -> Reply<T> {
    tauri::async_runtime::spawn_blocking(move || {
        let app = handle.state::<App>();
        // One at a time (two windows, a double click, a delete during a restore). Taken before the check of
        // the game: Play sets `preparing` first and then looks at this lock, so one of the two waits.
        let _lock = (to != SaveUse::Look).then(|| app.saves_io.lock());
        if to == SaveUse::Saves {
            saves_free(&app)?;
        }
        let (root, tid) = save_place(&app)?;
        f(&root, &tid)
    })
    .await
    .map_err(err)?
}

/// The story slots and every backup.
#[tauri::command]
async fn list_saves(handle: AppHandle) -> Reply<saves::Saves> {
    with_saves(handle, SaveUse::Look, |r, t| Ok(saves::list(r, t))).await
}

#[tauri::command]
async fn backup_saves(handle: AppHandle) -> Reply<String> {
    with_saves(handle, SaveUse::Saves, saves::make_backup).await
}

#[tauri::command]
async fn restore_backup(handle: AppHandle, kind: String, id: String) -> Reply<Option<String>> {
    with_saves(handle, SaveUse::Saves, move |r, t| {
        saves::restore(r, t, &kind, &id)
    })
    .await
}

#[tauri::command]
async fn delete_backup(handle: AppHandle, id: String) -> Reply<()> {
    with_saves(handle, SaveUse::Backups, move |r, t| {
        saves::delete_backup(r, t, &id)
    })
    .await
}

/// Imports a save zip or folder; the number of save folders taken.
#[tauri::command]
async fn import_saves(handle: AppHandle, path: String) -> Reply<usize> {
    with_saves(handle, SaveUse::Saves, move |r, t| {
        saves::import(r, t, Path::new(&path)).map(|(n, _)| n)
    })
    .await
}

/// Every save in a zip on the desktop; its path.
#[tauri::command]
async fn export_saves(handle: AppHandle) -> Reply<String> {
    with_saves(handle, SaveUse::Saves, |r, t| {
        saves::export(r, t).map(|p| p.display().to_string())
    })
    .await
}

/// Opens one of the install's folders: logs, mods, data, saves (the title's), install, game, cache.
#[tauri::command]
fn open_folder(app: State<'_, App>, which: String, extra: Option<String>) -> Reply<()> {
    let root = app.install()?;
    let dir = match which.as_str() {
        "install" => root.to_path_buf(),
        "logs" => root.join("logs"),
        "mods" => root.join("mods"),
        "data" => root.join("data"),
        // The title's saves with their backups beside them.
        "saves" => {
            let (root, tid) = save_place(&app)?;
            root.join("data").join(tid)
        }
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
        preparing: AtomicBool::new(false),
        game: Mutex::new(None),
        compiling: AtomicBool::new(false),
        compile: Mutex::new(None),
        stop: AtomicBool::new(false),
        saves_io: Mutex::new(()),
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
    // `vicity.exe --plan`: what Play would hand the engine with the saved settings (environment, command line,
    // the game's settings), as JSON. Nothing is written or started.
    if std::env::args().any(|a| a == "--plan") {
        let Some(root) = app.root.as_deref() else {
            eprintln!("The install folder could not be found.");
            return;
        };
        let plan = start::plan_for(root, &app.hardware);
        println!(
            "{}",
            serde_json::to_string_pretty(&plan).unwrap_or_default()
        );
        return;
    }
    // `vicity.exe --play`: starts the game with the saved settings and no window (for a shortcut), as the classic
    // launcher's -NoGui. Its warnings go to the error output.
    if std::env::args().any(|a| a == "--play") {
        let Ok(root) = app.install().map(Path::to_path_buf) else {
            eprintln!("The install folder could not be found.");
            std::process::exit(2);
        };
        if game::running() {
            eprintln!("The game is already running.");
            std::process::exit(1);
        }
        let choices = BTreeMap::new();
        let inp = start::Input {
            root: &root,
            hw: &app.hardware,
            detail_choices: &choices,
            io: &app.io,
        };
        match start::start(&inp, &|m| eprintln!("{m}")) {
            Ok((started, _)) => {
                for w in &started.warnings {
                    eprintln!("warning: {w}");
                }
                println!("{}", started.summary);
                return;
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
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
            compile_shaders,
            stop_compile,
            crash_check,
            send_report,
            save_logs,
            list_saves,
            backup_saves,
            restore_backup,
            delete_backup,
            import_saves,
            export_saves,
            open_folder,
            open_classic
        ])
        .build(tauri::generate_context!())
        .expect("the launcher window could not start")
        .run(|h, e| {
            // A compile left running with no window would hold jaxe.exe (the next launcher would see the game).
            if let tauri::RunEvent::Exit = e {
                let app = h.state::<App>();
                shaders::stop(&app.compile, &app.stop);
            }
        });
}
