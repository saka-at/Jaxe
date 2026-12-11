//! The title's screen effects that can be left out while it runs: the
//! settings' `vignette`, `film_grain` and `lens_flares` rows. Ported from
//! larp (GPL-3.0-or-later), commits b55f492 (the vignette), be515ff (film
//! grain and lens flares) and 0154d7f (the vignettes asked for put back);
//! names and the hook's table adapted (`vicity_game::hooks::ScreenEffects`).
//!
//! Once a frame the title builds its post-processing settings from the
//! frame's time-of-day values (one `f32` a variable) and the vignettes asked
//! for that frame. The one call that does it is redirected: with an effect
//! off, its values are made the ones that do nothing before it, and when it
//! returns they are put back, so nothing else the title does with them
//! changes: the values, and the vignettes asked for, which the title is not
//! known to ask for anew each frame (off and on again in one run has them
//! as they were). No shader is touched, so a change shows at once.
//!
//! Made to do nothing:
//! - the vignette: `postfx_vignette_intensity` 0 and the requested vignettes
//!   dropped; and the screen gradient (`postfx_grad_*`, the darkened top,
//!   bottom and sides) white, which is its default;
//! - the film grain: `postfx_noise` 0, which is its default;
//! - the lens flares: `postfx_lens_flares_intensity` 0.
//!
//! A variable's index is the one the title's table of variables has the
//! name's hash at, and the builder reads the value at that index itself.
//! The grain and the flares were not yet watched in game with their rows
//! off, which their rows say.
//!
//! The vignette has a second, older switch at start: the final pass's
//! replacement draws none unless `VICITY_VIGNETTE=on` or the row says on
//! (`vicity_gpu::shader_replace`). This one removes it at once in any run.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use vicity_game::hooks::ScreenEffects;
use vicity_loader::callhook::{self, Regs};

/// Variables as (first index, how many, the value that does nothing).
type Neutral = (usize, usize, f32);

const VIGNETTE: &[Neutral] = &[
    // postfx_vignette_intensity
    (0x2e5, 1, 0.0),
    // The screen gradient from top to bottom: its colours, their factors.
    (0x2af, 9, 1.0),
    (0x2bb, 6, 1.0),
    // And from side to side.
    (0x2c5, 9, 1.0),
    (0x2d1, 6, 1.0),
];

/// `postfx_noise`.
const FILM_GRAIN: &[Neutral] = &[(0x28f, 1, 0.0)];
/// `postfx_lens_flares_intensity`.
const LENS_FLARES: &[Neutral] = &[(0x33c, 1, 0.0)];

/// A screen effect of the title's with a row of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Vignette,
    FilmGrain,
    LensFlares,
}

impl Effect {
    pub const ALL: [Effect; 3] = [Effect::Vignette, Effect::FilmGrain, Effect::LensFlares];

    /// The variables that leave it out, and their values.
    const fn neutral(self) -> &'static [Neutral] {
        match self {
            Effect::Vignette => VIGNETTE,
            Effect::FilmGrain => FILM_GRAIN,
            Effect::LensFlares => LENS_FLARES,
        }
    }
}

/// Whether each effect is left out, by its place in [`Effect::ALL`].
static OFF: [AtomicBool; 3] = [AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false)];
/// The frame's values and the two vignette tables, as addresses; 0 before
/// [`install`].
static VALUES: AtomicUsize = AtomicUsize::new(0);
static TABLES: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static RETURN_STUB: AtomicUsize = AtomicUsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);

/// What [`drop_vignettes`] writes over in one vignette: whether it is
/// enabled (+0x18) and its strength (+0x30).
type Dropped = (u64, f32);

/// While the builder runs: what to put back when it returns.
struct UnderWay {
    /// Where the builder returns to.
    back: u64,
    values: Vec<(usize, f32)>,
    /// Each table's four vignettes as the title had them, if they were
    /// dropped.
    vignettes: Option<[[Dropped; 4]; 2]>,
}

thread_local! {
    static UNDER_WAY: RefCell<UnderWay> = const { RefCell::new(UnderWay { back: 0, values: Vec::new(), vignettes: None }) };
}

/// An effect's option: `off` leaves it out; else it is as the title draws
/// it.
pub fn set(effect: Effect, off: bool) {
    OFF[effect as usize].store(off, Ordering::Release);
}

/// Whether an effect is left out.
pub fn is_off(effect: Effect) -> bool {
    OFF[effect as usize].load(Ordering::Acquire)
}

/// Whether the builder's call is hooked (else the rows do nothing).
pub fn hooked() -> bool {
    HOOKED.load(Ordering::Acquire)
}

/// The effects of `off` (by their place in [`Effect::ALL`]) that are left
/// out.
fn left_out(off: [bool; 3]) -> impl Iterator<Item = Effect> {
    Effect::ALL.into_iter().filter(move |&e| off[e as usize])
}

/// Writes the values of `neutral` over `values`, keeping what was there.
///
/// # Safety
/// `values` holds every index named.
unsafe fn neutralise(values: *mut f32, neutral: &[Neutral], saved: &mut Vec<(usize, f32)>) {
    for &(first, count, to) in neutral {
        for index in first..first + count {
            // SAFETY: the caller's array.
            unsafe {
                saved.push((index, values.add(index).read()));
                values.add(index).write(to);
            }
        }
    }
}

/// # Safety
/// As [`neutralise`], with what it kept.
unsafe fn put_back(values: *mut f32, saved: &mut Vec<(usize, f32)>) {
    while let Some((index, was)) = saved.pop() {
        // SAFETY: the caller's array.
        unsafe { values.add(index).write(was) };
    }
}

/// Leaves each of a table's four vignettes as an empty one: not enabled,
/// no strength. Returns what they were, for [`restore_vignettes`].
///
/// # Safety
/// `table` is a vignette table, 0x110 bytes.
unsafe fn drop_vignettes(table: *mut u8) -> [Dropped; 4] {
    let mut were = [(0, 0.0); 4];
    for (n, was) in were.iter_mut().enumerate() {
        // SAFETY: the four entries lie inside the caller's table.
        unsafe {
            let entry = table.add(0x10 + n * 0x40);
            *was = (entry.add(0x18).cast::<u64>().read_unaligned(), entry.add(0x30).cast::<f32>().read_unaligned());
            entry.add(0x18).cast::<u64>().write_unaligned(0);
            entry.add(0x30).cast::<f32>().write_unaligned(0.0);
        }
    }
    were
}

/// A table's four vignettes as they were before [`drop_vignettes`].
///
/// # Safety
/// `table` is a vignette table, 0x110 bytes.
unsafe fn restore_vignettes(table: *mut u8, were: &[Dropped; 4]) {
    for (n, &(enabled, strength)) in were.iter().enumerate() {
        // SAFETY: the four entries lie inside the caller's table.
        unsafe {
            let entry = table.add(0x10 + n * 0x40);
            entry.add(0x18).cast::<u64>().write_unaligned(enabled);
            entry.add(0x30).cast::<f32>().write_unaligned(strength);
        }
    }
}

fn tables() -> [*mut u8; 2] {
    [0, 1].map(|i| TABLES[i].load(Ordering::Acquire) as *mut u8)
}

/// Before the builder: each effect that is off made to do nothing.
unsafe extern "C" fn building(regs: *mut Regs) {
    let off = Effect::ALL.map(is_off);
    let values = VALUES.load(Ordering::Acquire) as *mut f32;
    let stub = RETURN_STUB.load(Ordering::Acquire);
    if off == [false; 3] || stub == 0 || values.is_null() {
        return;
    }
    UNDER_WAY.with_borrow_mut(|under_way| {
        // A builder of this thread still under way (it is not known to
        // call itself): leave this one alone rather than lose its return.
        if under_way.back != 0 {
            return;
        }
        // SAFETY: the title's array and tables, of the build `install` was
        // given the table for; `regs` is `callhook`'s saved registers, whose
        // `ret` may be replaced with a stub of its own.
        unsafe {
            for effect in left_out(off) {
                neutralise(values, effect.neutral(), &mut under_way.values);
            }
            if off[Effect::Vignette as usize] {
                under_way.vignettes = Some(tables().map(|table| drop_vignettes(table)));
            }
            under_way.back = (*regs).ret;
            (*regs).ret = stub as u64;
        }
    });
}

/// The builder returned: the title's values back, and on to its caller.
unsafe extern "C" fn built(_rax: u64, back_to: *mut u64) {
    UNDER_WAY.with_borrow_mut(|under_way| {
        let values = VALUES.load(Ordering::Acquire) as *mut f32;
        // SAFETY: what `building` kept on this thread; `back_to` is the
        // stub's slot for the return address.
        unsafe {
            put_back(values, &mut under_way.values);
            if let Some(were) = under_way.vignettes.take() {
                for (table, were) in tables().into_iter().zip(&were) {
                    restore_vignettes(table, were);
                }
            }
            *back_to = std::mem::take(&mut under_way.back);
        }
    });
}

/// Redirects the call that builds the post-processing settings, with the
/// table of the build the image is (its hash, `vicity_game::hooks`): the
/// call's bytes are compared before anything is written.
///
/// # Safety
/// `base` is the mapped title image the table is for, and no title thread
/// runs yet.
pub unsafe fn install(fx: &ScreenEffects, base: usize) -> Result<(), String> {
    let site = base + fx.build_call.rva;
    // SAFETY: the caller's mapped image; five bytes of its code.
    if unsafe { std::slice::from_raw_parts(site as *const u8, 5) } != fx.build_call.bytes {
        return Err(format!("the call at title+{:#x} is not the code the table names", fx.build_call.rva));
    }
    let stub = callhook::after_stub(built).map_err(|e| format!("no return stub: {e}"))?;
    VALUES.store(base + fx.values, Ordering::Release);
    for (slot, table) in TABLES.iter().zip(fx.vignette_tables) {
        slot.store(base + table, Ordering::Release);
    }
    RETURN_STUB.store(stub, Ordering::Release);
    // SAFETY: the caller's promise; `redirect_call` checks the call's target too.
    unsafe { callhook::redirect_call(site, base + fx.builder, building) }.map_err(|e| e.to_string())?;
    HOOKED.store(true, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values() -> Vec<f32> {
        (0..0x580).map(|i| i as f32 * 0.25 + 3.0).collect()
    }

    #[test]
    fn only_the_vignettes_values_change_and_all_come_back() {
        let before = values();
        let mut now = before.clone();
        let mut saved = Vec::new();
        // SAFETY: an array holding every index named.
        unsafe { neutralise(now.as_mut_ptr(), VIGNETTE, &mut saved) };
        assert_eq!(before.iter().zip(&now).filter(|(a, b)| a != b).count(), 31);
        // SAFETY: as above.
        unsafe { put_back(now.as_mut_ptr(), &mut saved) };
        assert_eq!(now, before);
        assert!(saved.is_empty());
    }

    #[test]
    fn each_effect_changes_its_own_variables_and_no_other_effects() {
        let before = values();
        let mut changed_by_any = Vec::new();
        for effect in Effect::ALL {
            let mut now = before.clone();
            let mut saved = Vec::new();
            // SAFETY: an array holding every index named.
            unsafe { neutralise(now.as_mut_ptr(), effect.neutral(), &mut saved) };
            let changed: Vec<usize> = (0..now.len()).filter(|&i| now[i] != before[i]).collect();
            assert!(!changed.is_empty(), "{effect:?} changes nothing");
            for i in &changed {
                assert!(!changed_by_any.contains(i), "{effect:?} shares variable {i:#x}");
            }
            changed_by_any.extend(changed);
            // SAFETY: as above.
            unsafe { put_back(now.as_mut_ptr(), &mut saved) };
            assert_eq!(now, before, "{effect:?}");
        }
    }

    #[test]
    fn several_effects_off_together_all_come_back() {
        let before = values();
        let mut now = before.clone();
        let mut saved = Vec::new();
        let off = [true, false, true];
        assert_eq!(left_out(off).collect::<Vec<_>>(), [Effect::Vignette, Effect::LensFlares]);
        for effect in left_out(off) {
            // SAFETY: an array holding every index named.
            unsafe { neutralise(now.as_mut_ptr(), effect.neutral(), &mut saved) };
        }
        assert_eq!(now[0x33c], 0.0);
        assert_eq!(now[0x28f], before[0x28f], "the grain stays");
        // SAFETY: as above.
        unsafe { put_back(now.as_mut_ptr(), &mut saved) };
        assert_eq!(now, before);
        assert_eq!(left_out([false; 3]).count(), 0, "nothing is left out by default");
    }

    #[test]
    fn the_vignettes_dropped_come_back_as_the_title_had_them() {
        // Off for a frame and on again in one run: the title's vignettes
        // are there again, each its own.
        let mut table: Vec<u8> = (0..0x110u32).map(|i| (i * 7 + 1) as u8).collect();
        let before = table.clone();
        // SAFETY: a table's size.
        let were = unsafe { drop_vignettes(table.as_mut_ptr()) };
        for n in 0..4 {
            let entry = 0x10 + n * 0x40;
            assert_eq!(table[entry + 0x18..entry + 0x20], [0; 8]);
            assert_eq!(table[entry + 0x30..entry + 0x34], [0; 4]);
        }
        // SAFETY: as above.
        unsafe { restore_vignettes(table.as_mut_ptr(), &were) };
        assert_eq!(table, before);
    }
}
