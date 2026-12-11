//! Upstream texts that the translation cache key ([`crate::sources`]) keeps
//! for translator files changed here in ways that leave every translation
//! as it was, so that the translations a Jaxe v2026.12.07.1 release
//! cached stay good and nobody's cache is translated again for them.
//!
//! Every text is first taken with the names it had before the rename to
//! ViCity ([`before_rename`]): the rename changed the crate's names
//! (`jaxe_core` to `vicity_core`, `JAXE_` to `VICITY_`, ...) and nothing a
//! translation is made of, so a player's cache stays good through it. The
//! rename in these files was made so that this step undoes it exactly:
//! `jaxe`, `Jaxe` and `JAXE` became `vicity`, `ViCity` and `VICITY`,
//! `jaxe.exe` (and the command `jaxe <command>`) `vicity-engine.exe`, and
//! nothing else changed in them; a `jaxe` left in them (the DXIL ident the
//! translator writes, `md_str("jaxe")`, and the names of upstream's
//! commits) stays as it is. Checked 2026-12-11: the texts this step gives
//! for the renamed files are, byte for byte, the files of 73b4b90. A file
//! changed in any other way keys by its new text, as before.
//!
//! An entry stands in for its file only while the file is, byte for byte,
//! the version that was checked (`ours`, FNV-1a 64 of its text). Any other
//! change to the file, here or in a later upstream release, keys
//! translations by the file's own text again, as upstream does; an entry
//! left behind then does nothing, and `entries_match_their_files` fails
//! to say it can go.
//!
//! Checked 2026-12-06 for upstream 17f7c2f, 2c7209f, 841b670, 5da0942 and
//! 5ed69ae (CPU time of the translator) on v2026.12.06.15: every program
//! of the title's `shaders.rpf` (26,084) translated by the release and by
//! this build (`vicity-engine translate` with `VICITY_EMIT_DUMP`), the 25,692 files
//! emitted byte-identical. `lib.rs`: only [`crate::sources`] changed.
//!
//! Checked again 2026-12-07 after the rebase to v2026.12.07.1, with the
//! min/max bits (1024, 2048) of `VICITY_SHADER_OPT` added: with the variable
//! unset, the release and this build translated `shaders.rpf` to the same
//! 25,692 files, byte for byte.

/// A file's upstream text, kept for the key while the file is `ours`.
struct Kept {
    path: &'static str,
    ours: u64,
    upstream: &'static str,
    /// FNV-1a 64 of `upstream` (checked by the tests).
    #[cfg_attr(not(test), allow(dead_code))]
    upstream_fnv: u64,
}

const KEPT: &[Kept] = &[
    Kept {
        path: "emit/container.rs",
        ours: 0xf1dc3f294fceb9a2,
        upstream: include_str!("../key-sources/v2026.12.07.1/emit/container.rs.txt"),
        upstream_fnv: 0xf0cfca25ea016bfa,
    },
    Kept {
        path: "emit/halves.rs",
        ours: 0x4defe2b4efd2791f,
        upstream: include_str!("../key-sources/v2026.12.07.1/emit/halves.rs.txt"),
        upstream_fnv: 0x474ee13a18d0adb1,
    },
    Kept {
        path: "emit/sites.rs",
        ours: 0x866c3ad0a5994d2c,
        upstream: include_str!("../key-sources/v2026.12.07.1/emit/sites.rs.txt"),
        upstream_fnv: 0xdac6c3ea8d0a2b39,
    },
    Kept {
        path: "gfx10/fields.rs",
        ours: 0x647cc249660e18b8,
        upstream: include_str!("../key-sources/v2026.12.07.1/gfx10/fields.rs.txt"),
        upstream_fnv: 0xf5d6fb565a6504e9,
    },
    Kept {
        path: "gfx10/mod.rs",
        ours: 0x33a2c2dcb48587b8,
        upstream: include_str!("../key-sources/v2026.12.07.1/gfx10/mod.rs.txt"),
        upstream_fnv: 0xa77ca4fc175fd479,
    },
    Kept {
        path: "ir.rs",
        ours: 0xf9098e07667b825e,
        upstream: include_str!("../key-sources/v2026.12.07.1/ir.rs.txt"),
        upstream_fnv: 0xecdf44aaee8d0f5d,
    },
    Kept {
        path: "resource.rs",
        ours: 0x0ff2ce49d3e82cb6,
        upstream: include_str!("../key-sources/v2026.12.07.1/resource.rs.txt"),
        upstream_fnv: 0x4fb5316e0b5de14f,
    },
];

/// The text the key takes for the file at `path` (under `src`), whose text
/// is `text`.
pub(crate) fn keyed(path: &str, text: &'static str) -> &'static str {
    let text = before_rename(text);
    // With `VICITY_SHADER_OPT` bit 4096 the lowering keys by its own text: its translations
    // are made again with each change to it, and so are the ones cached before the host
    // named the programs that have the bit's form (`vicity-gpu`'s `minmax_watch`).
    if path == "emit/lower.rs" && crate::emit::shader_opt() & crate::emit::OPT_MINMAX_EQUAL != 0 {
        return text;
    }
    KEPT.iter().find(|k| k.path == path && fnv(text) == k.ours).map_or(text, |k| k.upstream)
}

/// The names the rename to ViCity gave, each with the one it had before, in
/// the order they are tried at each place (the longer first).
const RENAMED: [(&str, &str); 4] = [("vicity-engine", "jaxe"), ("ViCity", "Jaxe"), ("VICITY", "JAXE"), ("vicity", "jaxe")];

/// `text` with the names from before the rename to ViCity (see the module's
/// notes): the text the file had then. Made once per text that has a new
/// name (the key's sources are read once per run).
pub(crate) fn before_rename(text: &'static str) -> &'static str {
    if !RENAMED.iter().any(|(new, _)| text.contains(new)) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'next: while let Some(c) = rest.chars().next() {
        for (new, old) in RENAMED {
            if let Some(after) = rest.strip_prefix(new) {
                out.push_str(old);
                rest = after;
                continue 'next;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    Box::leak(out.into_boxed_str())
}

/// FNV-1a, 64 bits.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each entry's file is one of the key's, and is the version checked.
    #[test]
    fn entries_match_their_files() {
        for k in KEPT {
            let text = crate::OWN_SOURCES.iter().find(|(path, _)| *path == k.path).map(|&(_, text)| text);
            let text = text.unwrap_or_else(|| panic!("{}: not among the key's sources", k.path));
            assert_eq!(
                fnv(before_rename(text)),
                k.ours,
                "{}: changed since it was checked; drop its entry (see the module's notes)",
                k.path
            );
            assert_eq!(keyed(k.path, text), k.upstream);
        }
    }

    /// The kept texts are whole (a damaged copy would change the key).
    #[test]
    fn upstream_texts_are_whole() {
        for k in KEPT {
            assert_eq!(fnv(k.upstream), k.upstream_fnv, "{}", k.path);
            assert!(!k.upstream.contains('\r'), "{}: line ends changed", k.path);
        }
    }

    /// A file that is not its entry's version keys by its own text.
    #[test]
    fn another_version_keys_by_its_own_text() {
        assert_eq!(keyed("ir.rs", "fn x() {}"), "fn x() {}");
        assert_eq!(keyed("bvh.rs", crate::OWN_SOURCES[0].1), before_rename(crate::OWN_SOURCES[0].1));
    }

    /// The key takes the names from before the rename to ViCity, and only those.
    #[test]
    fn the_key_takes_the_names_from_before_the_rename() {
        assert_eq!(
            before_rename("use vicity_core::x; // vicity-engine.exe, ViCity, VICITY_SHADER_OPT"),
            "use jaxe_core::x; // jaxe.exe, Jaxe, JAXE_SHADER_OPT"
        );
        assert_eq!(before_rename("md_str(\"jaxe\"), Vicity, vicit, \u{e9}vicity"), "md_str(\"jaxe\"), Vicity, vicit, \u{e9}jaxe");
        let plain = "fn x() {}";
        assert!(std::ptr::eq(before_rename(plain), plain), "a text without a new name is taken as it is");
        // Not one new name is left in what the key hashes.
        for text in crate::sources() {
            assert!(!text.contains("vicity") && !text.contains("VICITY") && !text.contains("ViCity"));
        }
    }

    /// With `VICITY_KEY_SOURCES_DUMP=<file>`: writes what the key hashes of
    /// the sources (each text's length, little-endian u64, then the text,
    /// as `vicity-gpu` `shader_cache` hashes them), to compare with the
    /// upstream release's files.
    #[test]
    #[ignore]
    fn dump_keyed_sources() {
        let Some(path) = std::env::var_os("VICITY_KEY_SOURCES_DUMP") else { return };
        let mut out = Vec::new();
        for text in crate::sources() {
            out.extend_from_slice(&(text.len() as u64).to_le_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        std::fs::write(path, out).unwrap();
    }
}
