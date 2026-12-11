//! The install's file names, and what an install from before the rename to ViCity (when they began with `jaxe`)
//! has under its old names: taken over at the launcher's start ([`migrate_install`]), as `vicity.ps1`
//! (`Update-OldNames`) does at its own. The player's folder under `%LOCALAPPDATA%` follows the engine's rule
//! (`crate::renamed`, the engine's own file).
//!
//! The names the package gives these files are in `tools\package\package.ps1` (its names block).

use std::fs;
use std::path::{Path, PathBuf};

use crate::i18n::tr;

/// The engine's program, in `bin\`.
pub const ENGINE_EXE: &str = "vicity-engine.exe";
/// The engine's program before the rename (an older install's, or one still running from it).
pub const OLD_ENGINE_EXE: &str = "jaxe.exe";
/// The settings file both launchers share.
pub const SETTINGS: &str = "vicity.ini";
pub const OLD_SETTINGS: &str = "jaxe.ini";
/// The classic launcher's script: the folder that holds it is the install (`game::find_root`,
/// `update::package_root`).
pub const SCRIPT: &str = "vicity.ps1";
pub const OLD_SCRIPT: &str = "jaxe.ps1";
pub const ICON: &str = "vicity.ico";
pub const OLD_ICON: &str = "jaxe.ico";
/// What older installs started the classic launcher with, and its successor.
pub const OLD_LAUNCHER_CMD: &str = "jaxe Launcher.cmd";
pub const LAUNCHER_CMD: &str = "ViCity Launcher.cmd";
/// The desktop shortcut the classic launcher makes (`New-DesktopShortcut`), and its old name.
pub const SHORTCUT: &str = "vicity.lnk";
pub const OLD_SHORTCUT: &str = "jaxe.lnk";

/// The old program files and the new file that takes each one's place: an old one goes once its successor is
/// there (never before: the install keeps a program that starts). `jaxe.ps1` and `jaxe Launcher.cmd` are not
/// among them: shortcuts and pins of the player's own start them, so `jaxe.ps1` stays, made a script that starts
/// `vicity.ps1` ([`OLD_SCRIPT_TEXT`]), and `jaxe Launcher.cmd` (which starts `jaxe.ps1`) stays as it is.
pub const OLD_PROGRAM: &[(&str, &str)] = &[
    (r"bin\jaxe.exe", r"bin\vicity-engine.exe"),
    (r"bin\jaxe.exe.new", r"bin\vicity-engine.exe"),
    ("jaxe.ico", "vicity.ico"),
];

/// `jaxe.ps1` once `vicity.ps1` is there: it starts `vicity.ps1` (`Update-OldNames` writes the same text).
pub const OLD_SCRIPT_TEXT: &str = "# Before the rename to ViCity this install's launcher was jaxe.ps1; shortcuts made then still start it.\r\n# It starts vicity.ps1, the launcher now.\r\n& (Join-Path $PSScriptRoot 'vicity.ps1') @args\r\n"; // i18n-ignore

/// Whether `dir` is an install (has the classic launcher's script, by either name).
pub fn is_install(dir: &Path) -> bool {
    dir.join(SCRIPT).is_file() || dir.join(OLD_SCRIPT).is_file()
}

/// Why `root` is not an install the launcher can work in, or `None` when it is (`vicity.ps1` is there). An install
/// from before the rename to ViCity without the package put over it (only `jaxe.ps1`) is refused with its own words:
/// nothing of it is taken over or written there ([`migrate_install`] waits for `vicity.ps1` too), so its `jaxe.ini`
/// is taken over whole once the package is unpacked over it, never shadowed by a `vicity.ini` of defaults.
pub fn not_an_install(root: &Path) -> Option<String> {
    if root.join(SCRIPT).is_file() {
        None
    } else if root.join(OLD_SCRIPT).is_file() {
        Some(tr!("main.old_install", path = root.display()))
    } else {
        Some(tr!("main.no_vicity_ps1", path = root.display()))
    }
}

/// Whether the file name is the engine's program, by either name.
pub fn is_engine_exe(name: &str) -> bool {
    name.eq_ignore_ascii_case(ENGINE_EXE) || name.eq_ignore_ascii_case(OLD_ENGINE_EXE)
}

/// What [`migrate_install`] did, for the log.
#[derive(Debug, Default, PartialEq)]
pub struct Migrated {
    pub settings: bool,
    pub old_script: bool,
    pub retired: Vec<String>,
    pub shortcut: bool,
}

/// Takes over what an install from before the rename has under its old names. Safe to run at every start and to
/// cut short: each step is one rename, or a removal of an old program whose successor is in place.
///
/// Nothing is done before `vicity.ps1` is there (the package was put over the install): until then the old
/// launcher, with its own names, is the install's.
///
/// - `jaxe.ini` becomes `vicity.ini` when there is no `vicity.ini` (one rename, never over a file). With both,
///   `vicity.ini` is the settings and `jaxe.ini` is left as it is.
/// - `jaxe.ps1` becomes a script that starts `vicity.ps1` ([`OLD_SCRIPT_TEXT`]): what starts it (`jaxe
///   Launcher.cmd`, a shortcut or pin) starts the launcher now. `jaxe Launcher.cmd` gets a successor that starts
///   `vicity.ps1`; the desktop shortcut the classic launcher made (`jaxe.lnk`, starting this install's
///   `jaxe.ps1`) is made again as `vicity.lnk`, unless a `vicity.lnk` is there (then it is left as it is).
/// - The old programs go ([`OLD_PROGRAM`]), each only once its successor is there; `jaxe.ico` only when no
///   desktop `jaxe.lnk` of this install is left (it shows it). One that cannot be deleted (it runs) is moved into
///   `.vicity-update\rejected`, which the next start clears.
pub fn migrate_install(root: &Path) -> Migrated {
    let mut done = Migrated::default();
    if !root.join(SCRIPT).is_file() {
        return done;
    }
    if !root.join(SETTINGS).exists() && root.join(OLD_SETTINGS).is_file() {
        done.settings =
            crate::renamed::move_no_replace(&root.join(OLD_SETTINGS), &root.join(SETTINGS));
    }
    let old_script = root.join(OLD_SCRIPT);
    if old_script.is_file()
        && fs::read_to_string(&old_script).ok().as_deref() != Some(OLD_SCRIPT_TEXT)
    {
        done.old_script = replace_text(&old_script, OLD_SCRIPT_TEXT).is_ok();
    }
    if root.join(OLD_LAUNCHER_CMD).is_file() && !root.join(LAUNCHER_CMD).exists() {
        let _ = write_new(&root.join(LAUNCHER_CMD), &launcher_cmd());
    }
    done.shortcut = shortcut::remake(&crate::reports::desktop(), root);
    let shortcut_left = shortcut::starts_old_script(&crate::reports::desktop(), root);
    for (old, new) in OLD_PROGRAM {
        let p = root.join(old);
        if !p.is_file() || !root.join(new).is_file() {
            continue;
        }
        if *old == OLD_ICON && shortcut_left {
            continue;
        }
        if retire(root, old).is_ok() {
            done.retired.push((*old).to_owned());
        }
    }
    done
}

/// `ViCity Launcher.cmd`: what `jaxe Launcher.cmd` did, for `vicity.ps1`.
fn launcher_cmd() -> String {
    // i18n-ignore-start: a batch file's lines, as `jaxe Launcher.cmd` had them
    [
        "@echo off",
        "rem The launcher hides this window once it is running. If it stays open, it shows why the launcher could not start.",
        "start \"vicity launcher\" powershell -NoProfile -NoExit -ExecutionPolicy Bypass -File \"%~dp0vicity.ps1\"",
        "",
    ]
    .join("\r\n")
    // i18n-ignore-end
}

/// Writes a file that is not there yet, put in place in one step.
fn write_new(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    if crate::renamed::move_no_replace(&tmp, path) {
        Ok(())
    } else {
        let _ = fs::remove_file(&tmp);
        Err(std::io::Error::other("not put in place")) // i18n-ignore: for the log only
    }
}

/// A file of ours given new text in one step (written beside it, then renamed over it).
fn replace_text(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// An old program out of the install: deleted, or (it runs) moved into `.vicity-update\rejected`.
fn retire(root: &Path, rel: &str) -> std::io::Result<()> {
    let p = root.join(rel);
    if fs::remove_file(&p).is_ok() {
        return Ok(());
    }
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let to: PathBuf = root
        .join(crate::update::WORK)
        .join("rejected")
        .join(n.to_string())
        .join(rel);
    if let Some(d) = to.parent() {
        fs::create_dir_all(d)?;
    }
    fs::rename(&p, &to)
}

/// The desktop shortcut the classic launcher made before the rename.
pub mod shortcut {
    use std::path::Path;

    /// The shortcut's arguments with `root`'s `jaxe.ps1` changed to its `vicity.ps1`; `None` when they do not
    /// start this install's `jaxe.ps1` (another install's shortcut, or the player's own).
    pub fn new_arguments(args: &str, root: &Path) -> Option<String> {
        let old = root.join(super::OLD_SCRIPT).display().to_string();
        // ASCII case only, so that a place in `lower` is the same place in `args`.
        let lower = args.to_ascii_lowercase();
        let at = lower.find(&old.to_ascii_lowercase())?;
        Some(format!(
            "{}{}{}",
            &args[..at],
            root.join(super::SCRIPT).display(),
            &args[at + old.len()..]
        ))
    }

    /// Whether `desktop\jaxe.lnk` still starts this install's `jaxe.ps1`.
    pub fn starts_old_script(desktop: &Path, root: &Path) -> bool {
        read_arguments(&desktop.join(super::OLD_SHORTCUT))
            .is_some_and(|a| new_arguments(&a, root).is_some())
    }

    /// `desktop\jaxe.lnk`, if it starts this install's `jaxe.ps1`, made again as `vicity.lnk` and then removed.
    /// A `vicity.lnk` that is there (another install's, or the player's own) is left alone, and so is `jaxe.lnk`
    /// then: it still starts this install (`jaxe.ps1` starts `vicity.ps1`). Whether it was made again.
    pub fn remake(desktop: &Path, root: &Path) -> bool {
        let old = desktop.join(super::OLD_SHORTCUT);
        let new = desktop.join(super::SHORTCUT);
        if new.exists() {
            return false;
        }
        let Some(args) = read_arguments(&old) else {
            return false;
        };
        let Some(args) = new_arguments(&args, root) else {
            return false;
        };
        if !write(&old, &new, &args, &root.join(super::ICON)) {
            return false;
        }
        std::fs::remove_file(&old).is_ok()
    }

    #[cfg(windows)]
    fn com<T>(f: impl FnOnce() -> Option<T> + Send) -> Option<T>
    where
        T: Send,
    {
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
        };
        // A thread of its own: the window's thread has COM set up its own way.
        std::thread::scope(|s| {
            s.spawn(|| {
                // SAFETY: COM set up for this thread only, and taken down after `f` (which drops its objects).
                let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
                let r = f();
                if ok {
                    unsafe { CoUninitialize() };
                }
                r
            })
            .join()
            .ok()
            .flatten()
        })
    }

    #[cfg(windows)]
    fn wide(p: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    #[cfg(windows)]
    fn read_arguments(lnk: &Path) -> Option<String> {
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows::core::{Interface, PCWSTR};
        if !lnk.is_file() {
            return None;
        }
        com(|| {
            // SAFETY: COM objects used on the thread that set COM up; the buffers outlive the calls.
            unsafe {
                let link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let file: IPersistFile = link.cast().ok()?;
                let name = wide(lnk);
                file.Load(PCWSTR(name.as_ptr()), STGM_READ).ok()?;
                let mut buf = vec![0u16; 32 * 1024];
                link.GetArguments(&mut buf).ok()?;
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                Some(String::from_utf16_lossy(&buf[..len]))
            }
        })
    }

    /// `old` saved as `new` with the arguments and icon given.
    #[cfg(windows)]
    fn write(old: &Path, new: &Path, args: &str, icon: &Path) -> bool {
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows::core::{Interface, PCWSTR};
        com(|| {
            // SAFETY: as in `read_arguments`.
            unsafe {
                let link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let file: IPersistFile = link.cast().ok()?;
                let from = wide(old);
                file.Load(PCWSTR(from.as_ptr()), STGM_READ).ok()?;
                let a: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();
                link.SetArguments(PCWSTR(a.as_ptr())).ok()?;
                let i = wide(icon);
                link.SetIconLocation(PCWSTR(i.as_ptr()), 0).ok()?;
                // i18n-ignore-start: the shortcut's description, as the classic launcher writes it
                let d: Vec<u16> = "ViCity launcher"
                    .encode_utf16()
                    .chain(std::iter::once(0))
                    .collect();
                // i18n-ignore-end
                link.SetDescription(PCWSTR(d.as_ptr())).ok()?;
                let to = wide(new);
                file.Save(PCWSTR(to.as_ptr()), true).ok()?;
                Some(())
            }
        })
        .is_some()
    }

    #[cfg(not(windows))]
    fn read_arguments(_lnk: &Path) -> Option<String> {
        None
    }

    #[cfg(not(windows))]
    fn write(_old: &Path, _new: &Path, _args: &str, _icon: &Path) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct T(PathBuf);
    impl T {
        fn new(name: &str) -> T {
            let p =
                std::env::temp_dir().join(format!("vicity-names-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(p.join("bin")).unwrap();
            T(p)
        }
        fn put(&self, rel: &str, text: &str) {
            fs::write(self.0.join(rel), text).unwrap();
        }
        fn read(&self, rel: &str) -> Option<String> {
            fs::read_to_string(self.0.join(rel)).ok()
        }
    }
    impl Drop for T {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_old_install_after_the_new_package_was_put_over_it() {
        let t = T::new("old");
        t.put("jaxe.ini", "Profile=Ultra\r\n");
        t.put("jaxe.ps1", "old script");
        t.put("jaxe.ico", "old icon");
        t.put("jaxe Launcher.cmd", "old cmd");
        t.put(r"bin\jaxe.exe", "old engine");
        t.put("vicity.ps1", "new script");
        t.put("vicity.ico", "new icon");
        t.put(r"bin\vicity-engine.exe", "new engine");
        let m = migrate_install(&t.0);
        assert!(m.settings);
        assert!(m.old_script);
        assert_eq!(t.read("vicity.ini").as_deref(), Some("Profile=Ultra\r\n"));
        assert_eq!(t.read("jaxe.ini"), None);
        for (old, _) in OLD_PROGRAM {
            assert_eq!(t.read(old), None, "{old}");
        }
        assert!(t.read(LAUNCHER_CMD).unwrap().contains("%~dp0vicity.ps1"));
        // What starts the old script (its .cmd, a pin) starts the launcher now.
        assert_eq!(t.read("jaxe.ps1").as_deref(), Some(OLD_SCRIPT_TEXT));
        assert_eq!(t.read("jaxe Launcher.cmd").as_deref(), Some("old cmd"));
        // Every start again: nothing more to do.
        let again = migrate_install(&t.0);
        assert_eq!(again, Migrated::default());
        assert_eq!(t.read("vicity.ini").as_deref(), Some("Profile=Ultra\r\n"));
    }

    #[test]
    fn both_settings_files_keep_the_new_one() {
        let t = T::new("both");
        t.put("vicity.ps1", "new script");
        t.put("jaxe.ini", "Profile=Ultra\r\n");
        t.put("vicity.ini", "Profile=Auto\r\n");
        assert!(!migrate_install(&t.0).settings);
        assert_eq!(t.read("vicity.ini").as_deref(), Some("Profile=Auto\r\n"));
        assert_eq!(t.read("jaxe.ini").as_deref(), Some("Profile=Ultra\r\n"));
    }

    #[test]
    fn an_old_install_without_the_package_is_refused_and_keeps_its_settings() {
        let t = T::new("old-only");
        t.put("jaxe.ini", "Profile=Ultra\r\n");
        t.put("jaxe.ps1", "old script");
        assert_eq!(
            not_an_install(&t.0),
            Some(tr!("main.old_install", path = t.0.display()))
        );
        assert_eq!(migrate_install(&t.0), Migrated::default());
        assert!(!t.0.join("vicity.ini").exists());
        assert_eq!(t.read("jaxe.ini").as_deref(), Some("Profile=Ultra\r\n"));
        // Once the package is over it: an install, and its settings are taken over.
        t.put("vicity.ps1", "new script");
        assert_eq!(not_an_install(&t.0), None);
        assert!(migrate_install(&t.0).settings);
        assert_eq!(t.read("vicity.ini").as_deref(), Some("Profile=Ultra\r\n"));
        // A folder of neither.
        let e = T::new("neither");
        assert_eq!(
            not_an_install(&e.0),
            Some(tr!("main.no_vicity_ps1", path = e.0.display()))
        );
    }

    #[test]
    fn an_old_program_stays_until_its_successor_is_there() {
        // Cut short while the package was put over the install: the old engine still starts the game.
        let t = T::new("cut");
        t.put("jaxe.ini", "Profile=Ultra\r\n");
        t.put("jaxe.ps1", "old script");
        t.put(r"bin\jaxe.exe", "old engine");
        // Not even the new script yet: the old launcher keeps everything of its own.
        assert_eq!(migrate_install(&t.0), Migrated::default());
        assert_eq!(t.read("jaxe.ini").as_deref(), Some("Profile=Ultra\r\n"));
        assert_eq!(t.read("jaxe.ps1").as_deref(), Some("old script"));
        t.put("vicity.ps1", "new script");
        let m = migrate_install(&t.0);
        assert!(m.retired.is_empty());
        assert_eq!(t.read(r"bin\jaxe.exe").as_deref(), Some("old engine"));
    }

    #[test]
    fn a_settings_file_that_cannot_take_the_new_name_stays_where_it_is() {
        // `vicity.ini` is a folder here (nothing can be renamed over it): the old file is left whole.
        let t = T::new("blocked");
        t.put("vicity.ps1", "new script");
        t.put("jaxe.ini", "Profile=Ultra\r\n");
        fs::create_dir_all(t.0.join("vicity.ini")).unwrap();
        assert!(!migrate_install(&t.0).settings);
        assert_eq!(t.read("jaxe.ini").as_deref(), Some("Profile=Ultra\r\n"));
    }

    #[test]
    fn the_shortcut_is_changed_only_for_this_install() {
        let root = Path::new(r"D:\Games\ViCity");
        let args = r#"-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "D:\Games\ViCity\jaxe.ps1""#;
        assert_eq!(
            shortcut::new_arguments(args, root).as_deref(),
            Some(
                r#"-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "D:\Games\ViCity\vicity.ps1""#
            )
        );
        let upper = args.replace(r"D:\Games\ViCity", r"d:\GAMES\vicity");
        assert!(shortcut::new_arguments(&upper, root).is_some());
        let other = args.replace(r"D:\Games\ViCity", r"E:\Other");
        assert_eq!(shortcut::new_arguments(&other, root), None);
    }

    #[test]
    fn names_of_either_age() {
        assert!(is_engine_exe("vicity-engine.exe") && is_engine_exe("JAXE.EXE"));
        assert!(!is_engine_exe("vicity.exe"));
        let t = T::new("is");
        assert!(!is_install(&t.0));
        t.put("jaxe.ps1", "");
        assert!(is_install(&t.0));
    }
}
