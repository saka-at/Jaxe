//! Exports the two data symbols the D3D12 loader reads to pick the Agility
//! SDK's runtime (`src/agility.rs`), and compiles the replacement shaders.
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
    }
    replacements();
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
