//! The install and the game: where the install is, the title in the game
//! folder, the shader cache, starting the game, whether it runs.
//!
//! Starting the game goes through `jaxe.ps1 -NoGui` for now: it turns the
//! saved settings into the engine's environment, writes the game's own
//! settings file, fetches what a pick needs (DLSS, XeSS, the mod menu) and
//! starts `bin\jaxe.exe`, exactly as the classic launcher's Play button does.
//! Moving that logic here comes in a later step.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The install's folder: `VICITY_ROOT`, else the folder of this program or
/// the nearest one above it that has `jaxe.ps1` (a build run from
/// `launcher\src-tauri\target\...` finds the source tree's `release\`).
pub fn find_root() -> Option<PathBuf> {
    if let Some(r) = std::env::var_os("VICITY_ROOT").map(PathBuf::from) {
        return Some(r);
    }
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent();
    while let Some(d) = dir {
        if d.join("jaxe.ps1").is_file() {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    exe.parent().map(Path::to_path_buf)
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Title {
    pub exe: String,
    pub title_id: String,
}

fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let i = text.find(start)? + start.len();
    let j = text[i..].find(end)? + i;
    Some(text[i..j].trim())
}

/// The title's executable and ID from the folder's `MicrosoftGame.Config`
/// (as `jaxe.ps1` Read-TitleInfo reads them).
pub fn read_title(dir: &Path) -> Option<Title> {
    let text = std::fs::read_to_string(dir.join("MicrosoftGame.Config")).ok()?;
    let exe_at = text.find("<Executable")?;
    let exe = between(&text[exe_at..], "Name=\"", "\"")?.to_owned();
    if exe.is_empty() {
        return None;
    }
    let title_id = between(&text, "<TitleId>", "</TitleId>")
        .unwrap_or_default()
        .to_ascii_uppercase();
    Some(Title { exe, title_id })
}

/// The game folder the classic launcher finds by itself when none is saved:
/// the install's parent or the install itself.
pub fn guess_game_dir(root: &Path) -> Option<PathBuf> {
    [root.parent(), Some(root)]
        .into_iter()
        .flatten()
        .find(|d| read_title(d).is_some())
        .map(Path::to_path_buf)
}

pub fn version(root: &Path) -> String {
    std::fs::read_to_string(root.join("version.txt"))
        .map(|v| v.trim().to_owned())
        .unwrap_or_default()
}

/// The shared shader cache (`%LOCALAPPDATA%\jaxe\cache`) unless the settings
/// moved it (`CacheDir`).
pub fn cache_dir(setting: &str) -> PathBuf {
    if !setting.trim().is_empty() {
        return PathBuf::from(setting.trim());
    }
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    local.join("jaxe").join("cache")
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CacheInfo {
    pub path: String,
    pub bytes: u64,
    pub files: u64,
    /// The pipeline list a finished compile leaves.
    pub has_pipelines: bool,
}

pub fn cache_info(dir: &Path) -> CacheInfo {
    fn walk(d: &Path, bytes: &mut u64, files: &mut u64) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                walk(&e.path(), bytes, files);
            } else if ft.is_file() {
                *files += 1;
                *bytes += e.metadata().map_or(0, |m| m.len());
            }
        }
    }
    let (mut bytes, mut files) = (0, 0);
    walk(dir, &mut bytes, &mut files);
    CacheInfo {
        path: dir.display().to_string(),
        bytes,
        files,
        has_pipelines: dir
            .join("pipelines")
            .join("created-pipelines.bin")
            .is_file(),
    }
}

fn powershell(root: &Path, args: &[&str]) -> std::io::Result<std::process::Child> {
    let script = root.join("jaxe.ps1");
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .args(args)
        .current_dir(root);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.spawn()
}

/// Starts the game with the saved settings (`jaxe.ps1 -NoGui`): the script
/// prepares (downloads, settings) and ends once it has started `jaxe.exe`.
pub fn play(root: &Path) -> std::io::Result<std::process::Child> {
    powershell(root, &["-NoGui"])
}

/// Opens the classic launcher (every tool not moved here yet).
pub fn classic(root: &Path) -> std::io::Result<()> {
    let script = root.join("jaxe.ps1");
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
    ])
    .arg(&script)
    .current_dir(root);
    cmd.spawn().map(drop)
}

/// Opens a folder (made first) in Explorer.
pub fn open_folder(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    Command::new("explorer.exe").arg(dir).spawn().map(drop)
}

/// Whether `jaxe.exe` runs.
#[cfg(windows)]
pub fn running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: a process snapshot, walked with an entry of the right size, then closed.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case("jaxe.exe") {
                found = true;
                break;
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

#[cfg(not(windows))]
pub fn running() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_title() {
        let dir = std::env::temp_dir().join(format!("vicity-title-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("MicrosoftGame.Config"),
            "<Game><ExecutableList><Executable Name=\"game_x.exe\" Id=\"Game\"/></ExecutableList><TitleId> 1a2b3c4d </TitleId></Game>",
        )
        .unwrap();
        assert_eq!(
            read_title(&dir),
            Some(Title {
                exe: "game_x.exe".into(),
                title_id: "1A2B3C4D".into()
            })
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
