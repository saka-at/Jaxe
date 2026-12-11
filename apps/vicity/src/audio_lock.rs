//! Ported from Darner (GPL-3.0-or-later), `apps/darner/src/audio_lock.rs`,
//! itself from CNF-Larp as carried by Gimzzy-Larp 2.0.0
//! (`apps/larp/src/hooks.rs` `audio_mix_unlock`): the same sites and
//! mechanism; names and logging adapted.
//!
//! The title's audio mixer gives its stream lock back when it has no output
//! (on by default; `VICITY_AUDIO_LOCK_FIX=0` leaves the title's code as it
//! is). Without a usable playback device the title's setup of its output
//! fails and the engine runs in its mode without an output; the mix then
//! returns early holding the stream manager's lock, the audio thread waits
//! for it for good, and the title breaks about 15 s in once an effect command
//! buffer is full. The early return is pointed at the function's own
//! unlocking exit (`vicity_game::hooks::AudioMixUnlock`), and the mode is
//! watched to say when the title runs without sound.

use std::sync::atomic::{AtomicBool, Ordering};

use vicity_game::hooks::AudioMixUnlock;

/// Whether the title is in its mode without an audio output, as the last
/// [`audio_output_mode`] saw it.
static NO_OUTPUT: AtomicBool = AtomicBool::new(false);

/// Entered at `aud_engine_set_no_output_q(engine, on)`: says when the title
/// gives up on an audio output, and when it has one again after that.
unsafe extern "C" fn audio_output_mode(regs: *mut vicity_loader::callhook::Regs) {
    // SAFETY: the thunk passes its saved registers.
    let on = unsafe { (*regs).rdx } & 0xFF != 0;
    let was = NO_OUTPUT.swap(on, Ordering::Relaxed);
    if on && !was {
        tracing::warn!(
            "audio: the title found no audio output it could use and runs without sound (it may stay silent until the playback device changes or the game restarts)"
        );
    } else if !on && was {
        tracing::info!("audio: the title has an output again");
    }
}

/// Whether `value` (of `VICITY_AUDIO_LOCK_FIX`) asks to leave the title's code
/// as it is.
fn off(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "0")
}

/// Why the early return cannot be patched, given the bytes `read` returns
/// at the unlocking exit; else the `je` to write over [`AudioMixUnlock::bytes`].
fn patch_for(
    p: &AudioMixUnlock,
    read: impl Fn(usize, usize) -> Vec<u8>,
) -> Result<[u8; 6], String> {
    let tail = read(p.tail, p.tail_bytes.len());
    if tail != p.tail_bytes {
        return Err(format!(
            "the unlocking exit at title+{:#x} is {tail:02x?}, expected {:02x?}",
            p.tail, p.tail_bytes
        ));
    }
    p.patched()
        .ok_or_else(|| "the unlocking exit is out of a jump's reach".to_owned())
}

/// Points the early return of the title's audio mix, taken when it has no
/// output stream, at the function's own exit that gives the stream manager's
/// lock back, and says when the title runs without an output, in the image at
/// `base`, if it is a build we have them for and `VICITY_AUDIO_LOCK_FIX` is not
/// 0. Each part compares the bytes it replaces (and the exit's) first and is
/// left out alone, with a warning, when they differ. Call once, before the
/// title runs.
pub fn install(blake3_hex: &str, base: usize) {
    const WITHOUT: &str = "without a usable playback device the title's audio stalls and it breaks";
    if off(std::env::var("VICITY_AUDIO_LOCK_FIX").ok().as_deref()) {
        tracing::info!("hook: audio mix lock left as the title has it (VICITY_AUDIO_LOCK_FIX=0)");
        return;
    }
    let Some(p) = vicity_game::hooks::hooks(blake3_hex).and_then(|h| h.audio_mix_unlock.as_ref())
    else {
        tracing::warn!("hook: none for this build (audio mix lock): {WITHOUT}");
        return;
    };
    let f = &p.no_output;
    // SAFETY: the table is for this exact image (its hash), mapped at `base`,
    // and no title code runs yet; `hook_entry` compares the prologue, which is
    // whole instructions without a relative operand.
    let watched = match unsafe {
        vicity_loader::callhook::hook_entry(base + f.rva, f.entry, audio_output_mode)
    } {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(
                "hook: audio output mode at title+{:#x} not watched: {e}",
                f.rva
            );
            false
        }
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`;
    // reads of its code.
    let read = |rva: usize, len: usize| {
        unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) }.to_vec()
    };
    let patched = match patch_for(p, read) {
        Err(why) => {
            tracing::warn!("hook: audio mix lock not patched: {why}; {WITHOUT}");
            false
        }
        // SAFETY: as above, and no title code runs yet; a `je rel32` becomes
        // one of the same length to another exit of the same function, its
        // old bytes compared first.
        Ok(new) => match unsafe { vicity_loader::patch(base + p.rva, &p.bytes, &new) } {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(
                    "hook: audio mix lock at title+{:#x} not patched: {e}; {WITHOUT}",
                    p.rva
                );
                false
            }
        },
    };
    tracing::info!(
        "hook: audio mix lock fix on (VICITY_AUDIO_LOCK_FIX=0 turns it off): the mix without an output stream gives its lock back {}, the no-output mode {}",
        if patched { "patched" } else { "NOT patched" },
        if watched { "watched" } else { "NOT watched" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> AudioMixUnlock {
        vicity_game::hooks::hooks(RETAIL_BUILD)
            .and_then(|h| h.audio_mix_unlock)
            .expect("the build's entry")
    }

    #[test]
    fn the_switch_is_on_unless_zero() {
        assert!(!off(None));
        assert!(!off(Some("1")));
        assert!(off(Some("0")));
    }

    /// The `je` is only made when the exit holds its known bytes; a byte off
    /// anywhere in it refuses the patch.
    #[test]
    fn the_exit_is_compared_before_the_patch() {
        let p = table();
        let stock = |rva: usize, len: usize| {
            if rva == p.tail {
                p.tail_bytes[..len].to_vec()
            } else {
                vec![0xCC; len]
            }
        };
        assert_eq!(
            patch_for(&p, stock),
            Ok([0x0F, 0x84, 0x32, 0x05, 0x00, 0x00])
        );
        for i in 0..p.tail_bytes.len() {
            let changed = |rva: usize, len: usize| {
                let mut b = stock(rva, len);
                b[i] ^= 0x01;
                b
            };
            assert!(patch_for(&p, changed).is_err(), "byte {i}");
        }
    }

    /// A buffer laid out as the function's bytes at the two places: the patch
    /// writes only over the stock `je`, and only once.
    #[test]
    fn the_patch_replaces_only_the_stock_je() {
        let p = table();
        let new = p.patched().unwrap();
        let mut code = p.bytes.to_vec();
        let at = code.as_mut_ptr() as usize;
        // SAFETY: our own writable buffer of the patch's length.
        unsafe { vicity_loader::patch(at, &p.bytes, &new) }.expect("over the stock bytes");
        assert_eq!(code, new);
        // SAFETY: as above.
        assert!(
            unsafe { vicity_loader::patch(at, &p.bytes, &new) }.is_err(),
            "not over its own bytes"
        );
        assert_eq!(code, new);
    }
}
