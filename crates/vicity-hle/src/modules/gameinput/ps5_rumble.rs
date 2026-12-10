//! Single-strength rumble split between the motors as the PS5 build splits
//! it, while a PlayStation pad is connected.
//!
//! The title's pad manager has two rumble emitters: one with a level per
//! motor and one with a single strength it splits between the motors. Both
//! builds keep the first as it is; they split the single strength
//! differently. With strength `v` in 0 to 1:
//!
//! - PS5: below 0.1 only the small motor runs, at `5.8333 v + 0.41667`; from
//!   0.1 the large motor runs at `0.925 v + 0.075`, and from 0.9 the small
//!   motor also runs at full;
//! - Xbox: the small motor runs at `0.996 v + 0.004` (full from 0.9); from
//!   0.5 the large motor also runs, at `0.8 v + 0.2`.
//!
//! [`install`] replaces the Xbox emitter's table entry: while active it
//! splits the strength as the PS5 does and hands the result to the title's
//! two-motor emitter, as the Xbox emitter does with its own split; while not
//! (an Xbox pad, or none) it runs the Xbox emitter unchanged. Series
//! 1.0.2.1 offsets; another build's table is left alone.
//!
//! Ported from LarpCity (`larp-loader` `ps5_rumble.rs`), GPL-3.0-or-later
//! like this crate.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The single-strength emitter's table entry and the emitter in it.
const SLOT: usize = 0x619_4E18;
const SINGLE: usize = 0x41C_5E30;
/// The two-motor emitter and its object's table (as the Xbox emitter uses).
const DUAL: usize = 0xC1_6170;
const DUAL_TABLE: usize = 0x65B_4C68;

type Single = extern "system" fn(*const u8, usize, usize, usize);
type Dual = extern "system" fn(*mut u8, usize, usize);

static BASE: AtomicUsize = AtomicUsize::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Turns the PS5 split on or off (a PlayStation pad connected or gone).
pub(super) fn set_active(on: bool) {
    ACTIVE.store(on, Ordering::Relaxed);
}

/// The PS5's split of strength `x`: (large motor, small motor). Levels
/// above 1 are full, below 0 (and NaN) none.
pub(super) fn split(x: f32) -> (f32, f32) {
    let v = if x.is_nan() || x < 0.0 {
        0.0
    } else {
        x.min(1.0)
    };
    if v == 0.0 {
        (0.0, 0.0)
    } else if v < 0.1 {
        (0.0, v * 5.833_333_5 + 0.416_666_7)
    } else if v < 0.9 {
        (v * 0.925 + 0.075, 0.0)
    } else {
        (v * 0.925 + 0.075, 1.0)
    }
}

/// In place of the Xbox emitter. A fourth register argument, if the
/// emitter has one, is passed on as it came.
extern "system" fn single(this: *const u8, arg: usize, sink: usize, d: usize) {
    let base = BASE.load(Ordering::Relaxed);
    if !ACTIVE.load(Ordering::Relaxed) {
        // SAFETY: the Xbox emitter that [`install`] found in the entry.
        let original: Single = unsafe { std::mem::transmute(base + SINGLE) };
        original(this, arg, sink, d);
        return;
    }
    if sink == 0 || this.is_null() {
        return;
    }
    // SAFETY: `this` is the title's single-strength emitter object (its id
    // at +8, the strength at +0x10, as the Xbox emitter reads them); the
    // object built here is the one the Xbox emitter builds for the
    // two-motor emitter.
    unsafe {
        let strength = std::ptr::read_unaligned(this.add(0x10).cast::<f32>());
        let (large, small) = split(strength);
        let mut dual = [0u8; 0x18];
        dual[..8].copy_from_slice(&(base + DUAL_TABLE).to_le_bytes());
        dual[8..12].copy_from_slice(&std::ptr::read_unaligned(this.add(8).cast::<[u8; 4]>()));
        dual[0x10..0x14].copy_from_slice(&small.to_le_bytes());
        dual[0x14..0x18].copy_from_slice(&large.to_le_bytes());
        let emit: Dual = std::mem::transmute(base + DUAL);
        emit(dual.as_mut_ptr(), arg, sink);
    }
}

/// Points the single-strength emitter's table entry at [`single`], active
/// or not. Once; nothing when the entry is not this build's emitter.
///
/// # Safety
/// The image of `size` bytes at `base` stays mapped and none of its code
/// runs yet.
#[cfg(windows)]
pub(super) unsafe fn install(base: usize, size: usize, active: bool) {
    use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if SLOT + 8 > size || INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let at = (base + SLOT) as *mut usize;
    // SAFETY: inside the mapped image (checked above); nothing runs yet.
    unsafe {
        if std::ptr::read_volatile(at) != base + SINGLE {
            tracing::warn!(
                "PS5 rumble curve: not placed, the table entry is not this build's emitter"
            );
            return;
        }
        BASE.store(base, Ordering::Relaxed);
        ACTIVE.store(active, Ordering::Relaxed);
        let mut old = 0;
        if VirtualProtect(at.cast(), 8, PAGE_READWRITE, &mut old) == 0 {
            tracing::warn!("PS5 rumble curve: not placed, the table would not become writable");
            return;
        }
        std::ptr::write_volatile(at, single as *const () as usize);
        VirtualProtect(at.cast(), 8, old, &mut old);
    }
    tracing::info!(
        active,
        "PS5 rumble curve: placed (active while a PlayStation pad is connected)"
    );
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn the_ps5_split() {
        assert_eq!(split(0.0), (0.0, 0.0));
        assert_eq!(split(-1.0), (0.0, 0.0));
        assert_eq!(split(f32::NAN), (0.0, 0.0));
        let (large, small) = split(0.05);
        assert_eq!(large, 0.0);
        assert!((small - 0.708_333).abs() < 1e-4);
        let (large, small) = split(0.5);
        assert!((large - 0.5375).abs() < 1e-6);
        assert_eq!(small, 0.0);
        let (large, small) = split(2.0);
        assert!((large - 1.0).abs() < 1e-6);
        assert_eq!(small, 1.0);
    }
}
