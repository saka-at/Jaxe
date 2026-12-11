//! What the storage module's store of decoded results takes for the decoder's identity
//! ([`identity`]), so that the rename to ViCity leaves it as it was and a player's store stays good
//! through it.
//!
//! The store hashes the decoder's own source ([`crate::bcpack::IDENTITY`]: `bcpack.rs`,
//! `bcpack/avx2.rs`, the tables). The rename changed only names in those two files (comments and
//! the switches' names, `JAXE_BCPACK_*` to `VICITY_BCPACK_*`), nothing of what the decoder writes.
//! While each file is, byte for byte (line ends aside), the version checked here (FNV-1a 64 of its
//! text without carriage returns), the identity takes its text as of 73b4b90, the last version
//! before the rename (`key-sources/*.rs.txt`, kept with `\n` line ends), with the line ends the
//! file itself has in this checkout: the store's identity always followed the checkout's line ends
//! (the files have no `eol` in `.gitattributes`), and so it still does. Any other change to a file
//! takes its own text again, and `the_entries_match_their_files` fails to say this can go.

use std::borrow::Cow;

/// `bcpack.rs` before the rename, and FNV-1a 64 of the file as checked (without `\r`).
const BCPACK_BEFORE: &[u8] = include_bytes!("../key-sources/bcpack.rs.txt");
const BCPACK_OURS: u64 = 0xe5ce_67ff_36dc_3463;
/// `bcpack/avx2.rs` before the rename, and FNV-1a 64 of the file as checked (without `\r`).
const AVX2_BEFORE: &[u8] = include_bytes!("../key-sources/avx2.rs.txt");
const AVX2_OURS: u64 = 0xc38d_dd62_515f_379d;

/// The decoder's identity as the store hashes it: [`crate::bcpack::IDENTITY`] with its two
/// sources as they were before the rename (see the module's notes).
pub fn identity() -> [Cow<'static, [u8]>; 3] {
    let [source, avx2, tables] = crate::bcpack::IDENTITY;
    [before(source, BCPACK_OURS, BCPACK_BEFORE), before(avx2, AVX2_OURS, AVX2_BEFORE), Cow::Borrowed(tables)]
}

/// `text` (a file's bytes in this checkout), or `kept` with the file's line ends when the file is
/// the version checked (`ours`).
fn before(text: &'static [u8], ours: u64, kept: &'static [u8]) -> Cow<'static, [u8]> {
    if fnv(text.iter().copied().filter(|&b| b != b'\r')) != ours {
        return Cow::Borrowed(text);
    }
    if text.contains(&b'\r') {
        let mut out = Vec::with_capacity(kept.len() + kept.len() / 32);
        for &b in kept {
            if b == b'\n' {
                out.push(b'\r');
            }
            out.push(b);
        }
        Cow::Owned(out)
    } else {
        Cow::Borrowed(kept)
    }
}

/// FNV-1a, 64 bits.
fn fnv(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files are the versions checked, and the kept texts are whole (a damaged copy would
    /// empty every player's store).
    #[test]
    fn the_entries_match_their_files() {
        let [source, avx2, _] = crate::bcpack::IDENTITY;
        let strip = |t: &[u8]| t.iter().copied().filter(|&b| b != b'\r').collect::<Vec<u8>>();
        assert_eq!(
            fnv(strip(source).into_iter()),
            BCPACK_OURS,
            "bcpack.rs changed since it was checked: drop its entry (see the module's notes)"
        );
        assert_eq!(
            fnv(strip(avx2).into_iter()),
            AVX2_OURS,
            "bcpack/avx2.rs changed since it was checked: drop its entry (see the module's notes)"
        );
        assert_eq!(fnv(BCPACK_BEFORE.iter().copied()), 0xb01e_402a_acba_33c3);
        assert_eq!(fnv(AVX2_BEFORE.iter().copied()), 0xd748_6af8_42a3_8171);
        assert!(!BCPACK_BEFORE.contains(&b'\r') && !AVX2_BEFORE.contains(&b'\r'), "line ends changed");
        let [a, b, _] = identity();
        assert_eq!(strip(&a), BCPACK_BEFORE);
        assert_eq!(strip(&b), AVX2_BEFORE);
    }

    #[test]
    fn the_line_ends_follow_the_file() {
        let kept = b"a\nb\n";
        let lf: &'static [u8] = b"x\ny\n";
        let ours = fnv(lf.iter().copied());
        assert_eq!(&*before(lf, ours, kept), b"a\nb\n");
        assert_eq!(&*before(b"x\r\ny\r\n", ours, kept), b"a\r\nb\r\n");
        assert_eq!(&*before(b"changed\n", ours, kept), b"changed\n");
    }
}
