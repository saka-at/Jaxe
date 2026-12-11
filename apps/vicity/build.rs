//! Exports the two data symbols the D3D12 loader reads to pick the Agility
//! SDK's runtime (`src/agility.rs`), puts the program's icon and version
//! text into it ([`resources`]), and compiles the replacement shaders.
//!
//! The replacement shaders (`shaders/replace/`, its `README.md`) are loaded
//! by the layer from `target/shader-replace/`, compiled. They are compiled
//! here so that no build of the program leaves them out or behind their
//! sources: each `<16 hex>.<stage>.hlsl` into `<16 hex>.<stage>.dxil` when
//! that is missing or older than the source or than any include (`*.hlsli`,
//! `*.h` under `shaders/`); and a `.views` or `.interface` file beside a
//! source is copied beside the output. A file that fails, or is misnamed,
//! fails the build.
//!
//! The compiler is dxc: the one `DXC` names, else on a Windows host the
//! newest of the Windows Kits, else `dxc` on the path. Flags: `-O3` (dxc's
//! default, stated); validation on, which also writes the container's hash
//! (native D3D12 refuses a container without one outside developer mode);
//! `-Qstrip_reflect` drops the reflection part, which no runtime reads.
//!
//! Defines ([`defines`]): a build with the `diagnostics` feature compiles with
//! `-D VICITY_RT_COUNTS`, which keeps the ray-tracing replacements' counter
//! atomics the report reads (without it they are compiled out; ported from a
//! fork of this layer, GPL-3.0-or-later). Builds with and without the feature
//! share the output folder, so the defines the outputs were compiled with are
//! kept beside it (`<folder>.defines`); when they differ from this build's, the
//! sources (or, for an include, all of them) whose text names a define that
//! changed are compiled again, and nothing else.
//!
//! The script runs again when anything under `shaders/` changes, and when
//! the output folder does: a compiled file taken out of it (to see a fault
//! go with a replacement) is put back by the next build. A build that
//! wrote into that folder is therefore followed by one more run of the
//! script, which writes nothing.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKVersion,DATA");
        println!("cargo:rustc-link-arg-bins=/EXPORT:D3D12SDKPath,DATA");
        // Exports from an executable need no import library: none is
        // written (link.exe's "Creating library" line, a build warning
        // where the tools' messages are not in English).
        println!("cargo:rustc-link-arg-bins=/NOIMPLIB");
        println!("cargo:rustc-link-arg-bins=/NOEXP");
        resources();
    }
    replacements();
}

/// The program's icon (`vicity-engine.ico`, drawn by `tools/icon/engine_icon.py`: the ViCity mark, a variant of the
/// launcher's so that the two can be told apart in the taskbar) and its version text (Task Manager and Explorer
/// name the program by its description), as a compiled resource file that the linker takes as it is: no resource
/// compiler is needed. The icon group is resource 1: Explorer shows it for the file, and the game's window takes it
/// for its class (`vicity-gpu` `host.rs`).
fn resources() {
    println!("cargo:rerun-if-changed=vicity-engine.ico");
    let ico = std::fs::read("vicity-engine.ico").expect("apps/vicity/vicity-engine.ico (tools/icon/engine_icon.py makes it)");
    let version = release_version();
    let res = res::file(&ico, &version).expect("vicity-engine.ico is an icon file");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("vicity-engine.res");
    std::fs::write(&out, res).expect("the resource file is written");
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

/// The version the program's version block names: the release's (`VICITY_VERSION`, which the release workflow sets
/// to the version it packages and writes to version.txt, two to four numbers), else the crate's for a local build.
fn release_version() -> String {
    println!("cargo:rerun-if-env-changed=VICITY_VERSION");
    let crate_version = || std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let Ok(given) = std::env::var("VICITY_VERSION") else {
        return crate_version();
    };
    let given = given.trim();
    let parts: Vec<&str> = given.split('.').collect();
    if (2..=4).contains(&parts.len()) && parts.iter().all(|p| p.parse::<u16>().is_ok()) {
        return given.to_owned();
    }
    // A version block holds four numbers up to 65535.
    println!("cargo:warning=VICITY_VERSION '{given}' is not two to four numbers up to 65535: the version block names the crate's");
    crate_version()
}

/// A compiled resource file (`.res`, the resource compiler's output), with an icon group and a version block.
mod res {
    /// `RT_ICON`, `RT_GROUP_ICON`, `RT_VERSION`.
    const ICON: u16 = 3;
    const GROUP_ICON: u16 = 14;
    const VERSION: u16 = 16;
    /// English (United States), the language the version text is in; code page 1200 (UTF-16).
    const LANGUAGE: u16 = 0x0409;

    /// The resource file of `ico` (an `.ico` file's bytes) as icon group 1, and a version block.
    pub(super) fn file(ico: &[u8], version: &str) -> Option<Vec<u8>> {
        let word = |at: usize| ico.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let dword = |at: usize| ico.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        if word(0)? != 0 || word(2)? != 1 {
            return None;
        }
        let count = word(4)?;
        let mut out = Vec::new();
        // A resource file starts with an empty entry.
        entry(&mut out, 0, 0, 0, &[]);
        let mut group = Vec::new();
        group.extend_from_slice(&[0, 0, 1, 0]);
        group.extend_from_slice(&count.to_le_bytes());
        for n in 0..count {
            let at = 6 + 16 * usize::from(n);
            let (size, offset) = (dword(at + 8)? as usize, dword(at + 12)? as usize);
            let image = ico.get(offset..offset + size)?;
            let id = n + 1;
            entry(&mut out, ICON, id, 0x1010, image);
            // The directory entry as an icon group has it: the file's twelve bytes, then the image's id for its offset.
            group.extend_from_slice(ico.get(at..at + 12)?);
            group.extend_from_slice(&id.to_le_bytes());
        }
        entry(&mut out, GROUP_ICON, 1, 0x1030, &group);
        entry(&mut out, VERSION, 1, 0x0030, &version_block(version));
        Some(out)
    }

    /// One resource: its header (sizes, numeric type and name, flags, language) and its data, each to four bytes.
    fn entry(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&32u32.to_le_bytes());
        out.extend_from_slice(&[0xFF, 0xFF]);
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&[0xFF, 0xFF]);
        out.extend_from_slice(&name.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&(if kind == 0 { 0 } else { LANGUAGE }).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(data);
        pad(out);
    }

    fn pad(out: &mut Vec<u8>) {
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
    }

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    /// A node of the version block: its length (without padding after its end), its value's length (in characters
    /// for text, bytes otherwise), its kind (1 text), its key, its value and its children, each of the last three
    /// starting at four bytes.
    fn node(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0, 0];
        out.extend_from_slice(&value_len.to_le_bytes());
        out.extend_from_slice(&u16::from(text).to_le_bytes());
        out.extend_from_slice(&wide(key));
        pad(&mut out);
        out.extend_from_slice(value);
        for child in children {
            pad(&mut out);
            out.extend_from_slice(child);
        }
        let len = out.len() as u16;
        out[0..2].copy_from_slice(&len.to_le_bytes());
        out
    }

    fn string(key: &str, value: &str) -> Vec<u8> {
        node(key, &wide(value), (value.encode_utf16().count() + 1) as u16, true, &[])
    }

    /// `VS_VERSIONINFO`: the fixed part (the crate's version as file and product version) and the English text.
    fn version_block(version: &str) -> Vec<u8> {
        let mut parts = version.split('.').map(|p| p.parse::<u16>().unwrap_or(0));
        let v: [u16; 4] = std::array::from_fn(|_| parts.next().unwrap_or(0));
        let ms = u32::from(v[0]) << 16 | u32::from(v[1]);
        let ls = u32::from(v[2]) << 16 | u32::from(v[3]);
        // VS_FIXEDFILEINFO: signature, structure version, file and product version, flags (none), Windows NT, an
        // application, no subtype, no date.
        let fixed: Vec<u8> = [0xFEEF_04BD, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect();
        let strings = node(
            "040904B0",
            &[],
            0,
            true,
            &[
                string("CompanyName", "ViCity"),
                string("FileDescription", "ViCity game"),
                string("FileVersion", version),
                string("InternalName", "vicity-engine"),
                string("LegalCopyright", "GPL-3.0-or-later"),
                string("OriginalFilename", "vicity-engine.exe"),
                string("ProductName", "ViCity"),
                string("ProductVersion", version),
            ],
        );
        let string_info = node("StringFileInfo", &[], 0, true, &[strings]);
        let translation = [LANGUAGE.to_le_bytes(), 1200u16.to_le_bytes()].concat();
        let var_info = node("VarFileInfo", &[], 0, true, &[node("Translation", &translation, 4, false, &[])]);
        node("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[string_info, var_info])
    }
}

/// The defines a build can compile the replacements with, and whether this one does (by the
/// package's features): a source that names one is compiled again when the choice changes.
fn defines() -> [(&'static str, bool); 1] {
    [("VICITY_RT_COUNTS", std::env::var_os("CARGO_FEATURE_DIAGNOSTICS").is_some())]
}

/// A replacement's stage names and dxc's target profiles.
const STAGES: [(&str, &str); 4] = [("compute", "cs_6_6"), ("pixel", "ps_6_6"), ("vertex", "vs_6_6"), ("mesh", "ms_6_6")];

/// The target profile of a file named `<16 hex>.<stage>` (without its
/// extension); `None` for any other name.
fn profile(name: &str) -> Option<&'static str> {
    let (hash, stage) = name.split_once('.')?;
    if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    STAGES.iter().find(|(s, _)| *s == stage).map(|(_, p)| *p)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The newest include under `dir`, by modification time.
fn newest_include(dir: &Path, newest: &mut Option<SystemTime>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            newest_include(&path, newest);
        } else if matches!(path.extension().and_then(|e| e.to_str()), Some("hlsli" | "h")) {
            *newest = (*newest).max(modified(&path));
        }
    }
}

fn dxc() -> PathBuf {
    if let Some(named) = std::env::var_os("DXC").filter(|d| !d.is_empty()) {
        return named.into();
    }
    #[cfg(windows)]
    {
        let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut found: Vec<PathBuf> = std::fs::read_dir(kits)
            .into_iter()
            .flatten()
            .flatten()
            .map(|version| version.path().join("x64").join("dxc.exe"))
            .filter(|exe| exe.is_file())
            .collect();
        found.sort();
        if let Some(newest) = found.pop() {
            return newest;
        }
    }
    "dxc".into()
}

/// One file compiled; written beside the output and renamed, so a reader
/// never sees half a file, and on failure the old output stays.
fn compile(dxc: &Path, from: &Path, to: &Path, profile: &str, defines: &[&str]) -> Result<(), String> {
    let part = to.with_extension("dxil.part");
    let run = Command::new(dxc)
        .args(["-nologo", "-T", profile, "-E", "main", "-HV", "2021", "-O3", "-Qstrip_reflect"])
        .args(defines.iter().flat_map(|d| ["-D", d]))
        .arg(from)
        .arg("-Fo")
        .arg(&part)
        .output()
        .map_err(|e| format!("dxc ({}) did not start: {e}; name the compiler in DXC", dxc.display()))?;
    if !run.status.success() {
        return Err(format!("{}:\n{}", from.display(), String::from_utf8_lossy(&run.stderr)));
    }
    std::fs::rename(&part, to).map_err(|e| format!("{}: {e}", to.display()))
}

/// The defines whose choice differs between this build and the outputs in a folder, by the
/// stamp `stamp` beside it (the defines they were compiled with, one a line): all of them
/// when there is no stamp (outputs of a build before it, or none).
fn changed_defines(stamp: &Path) -> Vec<&'static str> {
    let was = std::fs::read_to_string(stamp).ok();
    defines()
        .into_iter()
        .filter(|(name, on)| was.as_deref().is_none_or(|was| was.lines().any(|l| l.trim() == *name) != *on))
        .map(|(name, _)| name)
        .collect()
}

/// Whether the text of `path` names any of `defines`.
fn names_any(path: &Path, defines: &[&str]) -> bool {
    !defines.is_empty() && std::fs::read_to_string(path).is_ok_and(|text| defines.iter().any(|d| text.contains(d)))
}

/// Whether an include under `dir` names any of `defines`.
fn include_names_any(dir: &Path, defines: &[&str]) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|entry| {
        let path = entry.path();
        if path.is_dir() {
            include_names_any(&path, defines)
        } else {
            matches!(path.extension().and_then(|e| e.to_str()), Some("hlsli" | "h")) && names_any(&path, defines)
        }
    })
}

fn replacements() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let target = repo.join("target");
    replacements_in(
        &repo.join("shaders").join("replace"),
        &target.join("shader-replace"),
        &target.join("shader-replace.defines"),
    );
    // Variants read in place of a replacement by a launch switch (the final pass with the title's vignette:
    // VICITY_VIGNETTE=on). Its stamp is not in the folder above, which the layer reads.
    replacements_in(
        &repo.join("shaders").join("replace").join("vignette"),
        &target.join("shader-replace").join("vignette"),
        &target.join("shader-replace-vignette.defines"),
    );
}

fn replacements_in(sources: &Path, out: &Path, stamp: &Path) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let shaders = repo.join("shaders");
    let (sources, out) = (sources.to_path_buf(), out.to_path_buf());
    println!("cargo:rerun-if-changed={}", shaders.display());
    println!("cargo:rerun-if-changed={}", out.display());
    println!("cargo:rerun-if-env-changed=DXC");
    let Ok(entries) = std::fs::read_dir(&sources) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    files.sort();
    std::fs::create_dir_all(&out).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
    let mut include = None;
    newest_include(&shaders, &mut include);
    let defines: Vec<&str> = defines().into_iter().filter(|(_, on)| *on).map(|(name, _)| name).collect();
    let changed = changed_defines(stamp);
    let every = !changed.is_empty() && include_names_any(&shaders, &changed);
    // Taken away before anything is compiled: a run that fails or is stopped part way leaves the outputs
    // of either choice, and the next build then compiles those sources again, whichever its choice is.
    if !changed.is_empty() {
        let _ = std::fs::remove_file(stamp);
    }
    let mut compiler: Option<PathBuf> = None;
    let mut failed: Vec<String> = Vec::new();
    for path in &files {
        let (Some(name), Some(kind)) =
            (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str()))
        else {
            continue;
        };
        if !matches!(kind, "hlsl" | "views" | "interface") {
            continue;
        }
        let Some(profile) = profile(name) else {
            failed.push(format!("{}: not named <16 hex digits>.<compute|pixel|vertex|mesh>.{kind}", path.display()));
            continue;
        };
        let from = modified(path);
        if kind != "hlsl" {
            let to = out.join(format!("{name}.{kind}"));
            if modified(&to) < from
                && let Err(e) = std::fs::copy(path, &to)
            {
                failed.push(format!("{}: {e}", to.display()));
            }
            continue;
        }
        let to = out.join(format!("{name}.dxil"));
        if modified(&to).is_some_and(|made| Some(made) >= from && Some(made) >= include)
            && !every
            && !names_any(path, &changed)
        {
            continue;
        }
        if let Err(e) = compile(compiler.get_or_insert_with(dxc), path, &to, profile, &defines) {
            failed.push(e);
        }
    }
    assert!(failed.is_empty(), "replacement shaders:\n{}", failed.join("\n"));
    // Written once every output is this build's; a stamp that cannot be written leaves the
    // next build to compile those sources again.
    if !changed.is_empty() {
        let lines: String = defines.iter().map(|d| format!("{d}\n")).collect();
        let _ = std::fs::write(stamp, lines);
    }
}
