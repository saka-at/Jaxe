//! Ray-tracing work that finds nothing, left out with host ray tracing off: `VICITY_RT_PRUNE=1`
//! with `VICITY_RT=off` (off by default; experimental, not seen on screen).
//!
//! With `VICITY_RT=off` the layer drops the dispatches of the programs that trace rays
//! (`vicity-gpu`'s `rt`), but the title still takes ray tracing to be on (its "is ray tracing
//! on" function, +0x4fd8550, returns 1 on Series X): every frame it still sorts the rays' hits
//! into material bins and runs a loop of indirect dispatches over the bins, none of which has
//! a hit; makes and walks the world radiance cache's ray-traced passes; and lights its tiled
//! local lights with the gather that traces their shadows (`CS_Gather_Classified_1`). Each
//! site here makes one of those places take the title's other way: its check of that function
//! returns 0 (`call` becomes `xor eax, eax` and three `nop`), the material-bin loops of the
//! screen probes and of the reflections are passed over (their rays' miss program, screen
//! space reflections and the temporal resolves stay), and the local lights take the gather
//! without ray tracing (`CS_Gather_Classified_0`).
//!
//! What it saves: by the source's comments, 0.27 to 0.33 ms a frame of the bins' offsets
//! (six dispatches) and 0.12 to 0.24 ms of the gather, plus the loops' indirect dispatches.
//!
//! Only for the 1.0.2.1 executable (the image's BLAKE3 begins `b99f876b74d4a77f`): every site
//! compares the whole window of bytes around its change before writing (each checked against
//! that executable's file), and all of them or none are changed: one whose bytes differ leaves
//! every site alone (half of the set could leave a loop over bins nothing filled), said.
//!
//! Ported from a fork of this layer (GPL-3.0-or-later): its default set of sites. Its
//! further set (the screen probes' rays traced without structures, the reflections' traces
//! after screen space) is not taken.

use crate::frame_rate::Patched;

/// A change of the title's code: `expected` at `verify_at` (image offsets), then
/// `replacement` at `patch_at`, inside that window.
pub struct Site {
    pub what: &'static str,
    pub verify_at: usize,
    pub expected: &'static [u8],
    pub patch_at: usize,
    pub replacement: &'static [u8],
}

/// `xor eax, eax ; nop ; nop ; nop`, over a 5-byte `call` of the "is ray tracing on" function.
const NOT_ON: &[u8] = &[0x31, 0xc0, 0x90, 0x90, 0x90];

/// The title's "is ray tracing on" function (image offset), which the `call`s replaced by
/// [`NOT_ON`] call.
#[cfg(test)]
const IS_ON: usize = 0x4fd8550;

/// A check of the "is ray tracing on" function before a ray-traced pass of the world radiance
/// cache: `xor ecx, ecx ; call ; test al, al ; je ...` (`expected`, the call at +2).
const fn cache(what: &'static str, verify_at: usize, expected: &'static [u8]) -> Site {
    Site {
        what,
        verify_at,
        expected,
        patch_at: verify_at + 2,
        replacement: NOT_ON,
    }
}

/// The sites (<title>.exe 1.0.2.1, image offsets).
pub const SITES: [Site; 15] = [
    // The screen probes' loop over material bins: `call ; cmp eax, 1 ; jne` (to the loop),
    // the `jne` becomes six `nop`: on to the rays' miss program.
    Site {
        what: "screen probes: the loop over material bins",
        verify_at: 0x356c28e,
        expected: &[
            0xe8, 0xfd, 0x2b, 0x05, 0x02, 0x83, 0xf8, 0x01, 0x0f, 0x85, 0x65, 0x01, 0x00, 0x00,
        ],
        patch_at: 0x356c296,
        replacement: &[0x90, 0x90, 0x90, 0x90, 0x90, 0x90],
    },
    // The reflections' loop over material bins (opaque surfaces, and water and glass): `cmp dword
    // [rip+...], 0 ; je` past the loop, the `je` becomes a `jmp` to the same place and a `nop`.
    Site {
        what: "reflections: the loop over material bins",
        verify_at: 0x3594f0c,
        expected: &[
            0x83, 0x3d, 0x41, 0xbb, 0xe8, 0x04, 0x00, 0x0f, 0x84, 0x5c, 0x02, 0x00, 0x00,
        ],
        patch_at: 0x3594f13,
        replacement: &[0xe9, 0x5d, 0x02, 0x00, 0x00, 0x90],
    },
    cache(
        "radiance cache 1: bins' pass 0",
        0xad5715,
        &[
            0x31, 0xc9, 0xe8, 0x34, 0x2e, 0x50, 0x04, 0x84, 0xc0, 0x0f, 0x84, 0x74, 0x01, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 1: the trace",
        0x3574684,
        &[
            0x31, 0xc9, 0xe8, 0xc5, 0x3e, 0xa6, 0x01, 0x84, 0xc0, 0x0f, 0x84, 0x41, 0x02, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 1: bins' offsets and pass 2",
        0x357502d,
        &[
            0x31, 0xc9, 0xe8, 0x1c, 0x35, 0xa6, 0x01, 0x84, 0xc0, 0x0f, 0x84, 0x08, 0x04, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 1: the loop over material bins",
        0x3575d34,
        &[
            0x31, 0xc9, 0xe8, 0x15, 0x28, 0xa6, 0x01, 0x84, 0xc0, 0x0f, 0x84, 0x9f, 0x04, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 2: bins' pass 0",
        0x27fd0a,
        &[
            0x31, 0xc9, 0xe8, 0x3f, 0x88, 0xd5, 0x04, 0x84, 0xc0, 0x0f, 0x84, 0x74, 0x01, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 2: the trace",
        0x357a9a6,
        &[
            0x31, 0xc9, 0xe8, 0xa3, 0xdb, 0xa5, 0x01, 0x84, 0xc0, 0x0f, 0x84, 0x98, 0x02, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 2: bins' offsets and pass 2",
        0x357af7e,
        &[
            0x31, 0xc9, 0xe8, 0xcb, 0xd5, 0xa5, 0x01, 0x84, 0xc0, 0x0f, 0x84, 0x08, 0x04, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 2: the loop over material bins",
        0x357b9b0,
        &[
            0x31, 0xc9, 0xe8, 0x99, 0xcb, 0xa5, 0x01, 0x84, 0xc0, 0x0f, 0x84, 0xa9, 0x07, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 3: bins' pass 0",
        0x202fa3d,
        &[
            0x31, 0xc9, 0xe8, 0x0c, 0x8b, 0xfa, 0x02, 0x84, 0xc0, 0x0f, 0x84, 0xba, 0x02, 0x00,
            0x00,
        ],
    ),
    cache(
        "radiance cache 3: the trace",
        0x358192c,
        &[
            0x31, 0xc9, 0xe8, 0x1d, 0x6c, 0xa5, 0x01, 0x84, 0xc0, 0x74, 0x0d,
        ],
    ),
    cache(
        "radiance cache 3: bins' offsets and pass 2",
        0x35820e5,
        &[
            0x31, 0xc9, 0xe8, 0x64, 0x64, 0xa5, 0x01, 0x84, 0xc0, 0x74, 0x09,
        ],
    ),
    cache(
        "radiance cache 3: the loop over material bins",
        0x3582bce,
        &[
            0x31, 0xc9, 0xe8, 0x7b, 0x59, 0xa5, 0x01, 0x84, 0xc0, 0x0f, 0x84, 0xf5, 0x03, 0x00,
            0x00,
        ],
    ),
    // The tiled local lights: `xor ecx, ecx ; call ; add rsp, 20h ; mov r13d, eax ; test al, al ;
    // je`: the gather without ray tracing, and no structure bound for it.
    cache(
        "local lights: the gather without ray tracing",
        0x16c9516,
        &[
            0x31, 0xc9, 0xe8, 0x33, 0xf0, 0x90, 0x03, 0x48, 0x83, 0xc4, 0x20, 0x41, 0x89, 0xc5,
            0x84, 0xc0, 0x0f, 0x84, 0x97, 0x00, 0x00, 0x00,
        ],
    ),
];

/// Whether the sites are asked for: `VICITY_RT_PRUNE=1` (or `on`) with `VICITY_RT=off` (the same
/// switch `vicity-gpu`'s `rt` reads); said when only the first is set.
pub fn asked() -> bool {
    let prune = std::env::var("VICITY_RT_PRUNE")
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on"));
    let rt_off = std::env::var("VICITY_RT").is_ok_and(|v| v.trim().eq_ignore_ascii_case("off"));
    if prune && !rt_off {
        tracing::info!(
            "VICITY_RT_PRUNE: left out, host ray tracing is on (it applies only with VICITY_RT=off)"
        );
    }
    prune && rt_off
}

/// Whether `site` can be made in the image of `size` bytes at `base`: inside it, with its
/// window's bytes the ones expected. Nothing is written.
///
/// # Safety
/// The image stays mapped.
unsafe fn check_site(base: usize, size: usize, site: &Site) -> Result<(), Patched> {
    let window = site.verify_at..site.verify_at + site.expected.len();
    let at = site.patch_at.wrapping_sub(site.verify_at);
    if window.end > size
        || site.patch_at < site.verify_at
        || at + site.replacement.len() > site.expected.len()
    {
        return Err(Patched::Failed("outside the image or its window"));
    }
    // SAFETY: inside the mapped image (checked above).
    let there = unsafe {
        std::slice::from_raw_parts((base + site.verify_at) as *const u8, site.expected.len())
    };
    if there != site.expected {
        return Err(Patched::Differs);
    }
    Ok(())
}

/// Makes `site`, checked by [`check_site`].
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
unsafe fn write_site(base: usize, site: &Site) -> Patched {
    let at = site.patch_at - site.verify_at;
    let old = &site.expected[at..at + site.replacement.len()];
    // SAFETY: the caller's promise; the bytes were compared (and `patch_bytes` compares again).
    match unsafe { crate::callhook::patch_bytes(base + site.patch_at, old, site.replacement) } {
        Ok(()) => Patched::Done,
        Err(_) => Patched::Failed("Windows would not make it writable"),
    }
}

/// Makes every site of `sites` in the image of `size` bytes at `base`, whose original BLAKE3
/// is `hash`, when every one is there as expected; none for another build or when one is not.
/// What became of each, said in the log too.
///
/// # Safety
/// The image stays mapped and no thread runs its code yet.
pub unsafe fn apply(base: usize, size: usize, hash: &blake3::Hash, sites: &[Site]) -> Vec<Patched> {
    if !hash.to_hex().starts_with(crate::hooks::BUILD_1_0_2_1) {
        tracing::warn!(
            "VICITY_RT_PRUNE: left out, the title is not the build its sites are of (1.0.2.1)"
        );
        return Vec::new();
    }
    // SAFETY: the caller's promise.
    let checked: Vec<_> = sites
        .iter()
        .map(|site| unsafe { check_site(base, size, site) })
        .collect();
    let whole = checked.iter().all(Result::is_ok);
    if !whole {
        tracing::warn!("VICITY_RT_PRUNE: left out, not every site is as expected (none changed)");
    }
    let done: Vec<Patched> = sites
        .iter()
        .zip(checked)
        .map(|(site, checked)| {
            let done = match checked {
                Err(why) => why,
                Ok(()) if !whole => return Patched::Failed("left alone with the others"),
                // SAFETY: the caller's promise; checked just above.
                Ok(()) => unsafe { write_site(base, site) },
            };
            let offset = format_args!("{:#x}", site.patch_at);
            match done {
                Patched::Done => {}
                Patched::Differs => tracing::warn!(site = %offset, what = site.what, "VICITY_RT_PRUNE: a site left alone, its bytes are not the ones expected"),
                Patched::Failed(why) => tracing::warn!(site = %offset, what = site.what, why, "VICITY_RT_PRUNE: a site not changed"),
            }
            done
        })
        .collect();
    let changed = done.iter().filter(|d| **d == Patched::Done).count();
    tracing::info!(
        changed,
        of = sites.len(),
        "VICITY_RT_PRUNE: the title's ray-tracing work that finds nothing is left out (experimental)"
    );
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each window holds its change; each `call` replaced is of the "is ray tracing on"
    /// function; the reflections' `jmp` goes where the `je` went.
    #[test]
    fn the_sites_are_what_they_say() {
        for site in &SITES {
            let at = site.patch_at - site.verify_at;
            assert!(
                site.patch_at >= site.verify_at
                    && at + site.replacement.len() <= site.expected.len(),
                "{}",
                site.what
            );
            if site.replacement == NOT_ON {
                assert_eq!(site.expected[at], 0xe8, "{}", site.what);
                let rel = i32::from_le_bytes(site.expected[at + 1..at + 5].try_into().unwrap());
                assert_eq!(
                    (site.patch_at + 5) as i64 + i64::from(rel),
                    IS_ON as i64,
                    "{}",
                    site.what
                );
            }
        }
        let jumps = &SITES[1];
        let je = i32::from_le_bytes(jumps.expected[9..13].try_into().unwrap());
        let jmp = i32::from_le_bytes(jumps.replacement[1..5].try_into().unwrap());
        assert_eq!(&jumps.expected[7..9], &[0x0f, 0x84]);
        assert_eq!(
            jumps.patch_at as i64 + 6 + i64::from(je),
            jumps.patch_at as i64 + 5 + i64::from(jmp)
        );
        let loop_ = &SITES[0];
        assert_eq!(&loop_.expected[8..10], &[0x0f, 0x85], "the jne");
        assert_eq!(loop_.patch_at - loop_.verify_at, 8);
    }

    #[cfg(windows)]
    #[test]
    fn sites_change_and_others_are_left_alone() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        let build = blake3::Hash::from_hex(
            "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93",
        )
        .unwrap();
        // SAFETY: fresh memory of our own, written inside it and never run.
        unsafe {
            let place = VirtualAlloc(
                std::ptr::null(),
                0x1000,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_EXECUTE_READWRITE,
            ) as *mut u8;
            assert!(!place.is_null());
            let s = &SITES[2];
            std::ptr::copy_nonoverlapping(s.expected.as_ptr(), place.add(0x100), s.expected.len());
            let mut other = SITES[3].expected.to_vec();
            other[3] ^= 1;
            std::ptr::copy_nonoverlapping(other.as_ptr(), place.add(0x200), other.len());
            let mine = [
                cache("here", 0x100, s.expected),
                cache("another call", 0x200, SITES[3].expected),
                cache("outside", 0xff8, s.expected),
            ];
            let base = place as usize;
            assert!(apply(base, 0x1000, &blake3::hash(b"another build"), &mine).is_empty());
            assert_eq!(
                std::slice::from_raw_parts(place.add(0x100), s.expected.len()),
                s.expected
            );
            // One site not as expected: none changed.
            let done = apply(base, 0x1000, &build, &mine);
            assert_eq!(done[0], Patched::Failed("left alone with the others"));
            assert_eq!(done[1], Patched::Differs);
            assert!(matches!(done[2], Patched::Failed(_)));
            assert_eq!(
                std::slice::from_raw_parts(place.add(0x100), s.expected.len()),
                s.expected
            );
            assert_eq!(apply(base, 0x1000, &build, &mine[..1]), [Patched::Done]);
            let after = std::slice::from_raw_parts(place.add(0x100), s.expected.len());
            assert_eq!(&after[..2], &s.expected[..2]);
            assert_eq!(&after[2..7], NOT_ON);
            assert_eq!(&after[7..], &s.expected[7..]);
            assert_eq!(
                std::slice::from_raw_parts(place.add(0x200), other.len()),
                &other[..]
            );
            // Once changed, a site's bytes are not the ones expected: not changed twice.
            assert_eq!(apply(base, 0x1000, &build, &mine[..1]), [Patched::Differs]);
            VirtualFree(place.cast(), 0, MEM_RELEASE);
        }
    }

    /// On the title's executable (`VICITY_RT_PRUNE_TEST=<game_scarlett_master.exe>`): its BLAKE3 is
    /// the build's, and every site's window is there, at the file offset of its image offset.
    #[test]
    fn the_sites_are_in_the_titles_executable() {
        let Some(path) = std::env::var_os("VICITY_RT_PRUNE_TEST") else {
            return;
        };
        let exe = std::fs::read(path).unwrap();
        assert!(
            blake3::hash(&exe)
                .to_hex()
                .starts_with(crate::hooks::BUILD_1_0_2_1)
        );
        let word = |at: usize| u32::from_le_bytes(exe[at..at + 4].try_into().unwrap()) as usize;
        let pe = word(0x3c);
        let sections = u16::from_le_bytes([exe[pe + 6], exe[pe + 7]]) as usize;
        let optional = u16::from_le_bytes([exe[pe + 20], exe[pe + 21]]) as usize;
        let file_offset = |rva: usize| {
            (0..sections).find_map(|i| {
                let s = pe + 24 + optional + 40 * i;
                let (virtual_size, va, raw_size, raw) =
                    (word(s + 8), word(s + 12), word(s + 16), word(s + 20));
                (va..va + virtual_size.max(raw_size))
                    .contains(&rva)
                    .then(|| raw + rva - va)
            })
        };
        for site in &SITES {
            let at = file_offset(site.verify_at).unwrap();
            assert_eq!(
                &exe[at..at + site.expected.len()],
                site.expected,
                "{}",
                site.what
            );
        }
    }
}
