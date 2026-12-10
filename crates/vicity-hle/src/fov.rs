//! The gameplay camera's field of view: the settings' four `fov_*` rows
//! (third and first person, on foot and in a vehicle). Ported from larp
//! (GPL-3.0-or-later), commit cd23ba3; the hook's addresses come from the
//! table of the build (`vicity_game::hooks::FieldOfView`), where the player
//! sits from `crate::mousehook`.
//!
//! The title keeps the frame of the camera it renders (matrix, then the
//! vertical field of view in degrees, near and far), copies it each tick
//! and makes the main viewport from the copy. The one call that does that
//! is redirected and the copy's field of view widened: the projection,
//! culling, the upscaler's and frame generation's camera all follow from
//! the viewport, and the title's own frame is not written, so nothing
//! compounds. Cutscenes and cinematic cameras are left alone.
//!
//! A value chosen is the horizontal field of view at 16:9 that the title's
//! normal view ([`TITLE_VERTICAL`]) becomes; other views are widened by the
//! same factor on the tangent of the half angle, less the more the title
//! has zoomed in (none from [`ZOOM_VERTICAL`] down, a weapon's scope). A
//! choice never narrows the title's view.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Instant;

use vicity_game::hooks::FieldOfView;
use vicity_game::settings::FovView;
use vicity_loader::callhook::{self, Regs};

/// The title's normal gameplay field of view, vertical degrees: third person
/// on foot (49.6 read in play). First person reads about 54 on foot and 43 in
/// a vehicle, so a value chosen comes out wider or narrower there.
const TITLE_VERTICAL: f32 = 50.0;
/// At and below this the title is zoomed in: not widened.
const ZOOM_VERTICAL: f32 = 20.0;
/// No view is made wider than this, vertical degrees.
const WIDEST_VERTICAL: f32 = 130.0;
/// The time constant of the change from one view's factor to another's.
const EASE_SECONDS: f32 = 0.15;

/// The horizontal degrees chosen for each view, `f32` bits; 0 the title's.
static CHOSEN: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
/// The image's base, 0 before [`install`].
static BASE: AtomicUsize = AtomicUsize::new(0);
static TABLE: OnceLock<FieldOfView> = OnceLock::new();

fn slot(view: FovView) -> usize {
    match view {
        FovView::ThirdOnFoot => 0,
        FovView::ThirdVehicle => 1,
        FovView::FirstOnFoot => 2,
        FovView::FirstVehicle => 3,
    }
}

/// The option's value for `view` (`crate::settings`); `None` the title's.
pub fn set(view: FovView, horizontal: Option<f32>) {
    CHOSEN[slot(view)].store(horizontal.filter(|h| h.is_finite()).map_or(0, f32::to_bits), Ordering::Release);
}

/// Whether the viewport's call is hooked (else the rows do nothing).
pub fn hooked() -> bool {
    BASE.load(Ordering::Acquire) != 0
}

/// The factor on the tangent of the half angle that makes the title's
/// normal view `horizontal` degrees wide at 16:9; at least 1.
fn factor_of(horizontal: f32) -> f32 {
    if horizontal <= 0.0 || !(0.0..180.0).contains(&horizontal) {
        return 1.0;
    }
    let wanted = (horizontal.to_radians() / 2.0).tan() * 9.0 / 16.0;
    (wanted / (TITLE_VERTICAL.to_radians() / 2.0).tan()).max(1.0)
}

/// The title's vertical `fov` widened by `factor`.
fn widened(fov: f32, factor: f32) -> f32 {
    if factor <= 1.0 || !(1.0..WIDEST_VERTICAL).contains(&fov) {
        return fov;
    }
    let weight = ((fov - ZOOM_VERTICAL) / (TITLE_VERTICAL - ZOOM_VERTICAL)).clamp(0.0, 1.0);
    if weight == 0.0 {
        return fov;
    }
    let factor = 1.0 + (factor - 1.0) * weight;
    let wide = 2.0 * ((fov.to_radians() / 2.0).tan() * factor).atan();
    wide.to_degrees().min(WIDEST_VERTICAL)
}

fn view_of(first_person: bool, in_vehicle: bool) -> FovView {
    match (first_person, in_vehicle) {
        (false, false) => FovView::ThirdOnFoot,
        (false, true) => FovView::ThirdVehicle,
        (true, false) => FovView::FirstOnFoot,
        (true, true) => FovView::FirstVehicle,
    }
}

struct Eased {
    /// The view in play last seen, held while a menu or pause is up.
    view: Option<FovView>,
    factor: f32,
    at: Option<Instant>,
}

impl Eased {
    /// The factor for this tick: eased from one view to another, at once
    /// into and out of a camera that is not ours (a cut).
    fn step(&mut self, view: Option<FovView>, wanted: f32, seconds: f32) -> f32 {
        let cut = self.view.is_none() || view.is_none();
        self.view = view;
        let part = if cut { 1.0 } else { 1.0 - (-seconds / EASE_SECONDS).exp() };
        self.factor += (wanted - self.factor) * part;
        if (self.factor - wanted).abs() < 0.001 {
            self.factor = wanted;
        }
        self.factor
    }
}

static EASED: Mutex<Eased> = Mutex::new(Eased { view: None, factor: 1.0, at: None });

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

/// Whether a camera director other than gameplay's renders: either
/// cinematic one rendering or blending, or another director the rendered one
/// (a cutscene's).
///
/// # Safety
/// `base` is the image the table is for (or a test arena covering the
/// director slots and what they point at).
unsafe fn other_camera_in(base: usize, t: &FieldOfView) -> bool {
    // SAFETY: the table's `.data` slots of the caller's image; each director
    // pointer-checked before its fields are read.
    unsafe {
        let read = |at: usize| ((base + at) as *const u64).read_unaligned();
        let dominant = read(t.dominant_director);
        let gameplay = read(t.gameplay_director);
        let rendering = |dir: u64| {
            ptr_ok(dir)
                && (dir == dominant
                    || (((dir as usize + t.paused_at) as *const u8).read() == 0
                        && ((dir as usize + t.render_state_at) as *const u32).read_unaligned() < 3))
        };
        t.cinematic_directors.iter().any(|&at| rendering(read(at)))
            || (ptr_ok(dominant) && ptr_ok(gameplay) && dominant != gameplay)
    }
}

/// The view the title renders now; `None` for a cutscene or cinematic
/// camera, or before the first tick in play.
fn current_view(held: Option<FovView>) -> Option<FovView> {
    let Some(in_vehicle) = crate::mousehook::in_play_in_vehicle() else {
        return held;
    };
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: `BASE` and the table are set together by `install`, for this image.
    if let Some(t) = TABLE.get()
        && unsafe { other_camera_in(base, t) }
    {
        return None;
    }
    Some(view_of(crate::firstperson::on(), in_vehicle))
}

fn adjusted(fov: f32) -> f32 {
    let mut eased = EASED.lock().unwrap_or_else(PoisonError::into_inner);
    let view = current_view(eased.view);
    let wanted = view.map_or(1.0, |v| factor_of(f32::from_bits(CHOSEN[slot(v)].load(Ordering::Acquire))));
    let now = Instant::now();
    let seconds = eased.at.replace(now).map_or(0.0, |was| now.duration_since(was).as_secs_f32());
    let factor = eased.step(view, wanted, seconds);
    widened(fov, factor)
}

/// Before the viewport is made: the camera frame's field of view widened.
unsafe extern "C" fn making_viewport(regs: *mut Regs) {
    // Nothing chosen and nothing left to ease back: the title's own, untouched.
    if CHOSEN.iter().all(|c| c.load(Ordering::Relaxed) == 0) && EASED.lock().unwrap_or_else(PoisonError::into_inner).factor == 1.0 {
        return;
    }
    let Some(t) = TABLE.get() else { return };
    // SAFETY: `callhook`'s saved registers.
    let frame = unsafe { (*regs).rdx } as usize;
    if frame == 0 {
        return;
    }
    let at = (frame + t.frame_fov_at) as *mut f32;
    // SAFETY: the call's second argument, the title's local copy of the camera frame.
    let fov = unsafe { at.read_unaligned() };
    if let Ok(made) = std::panic::catch_unwind(|| adjusted(fov))
        && made != fov
    {
        // SAFETY: as above.
        unsafe { at.write_unaligned(made) };
    }
}

/// Redirects the call that makes the main viewport, with the table of the
/// build the image is (its hash, `vicity_game::hooks`): the call's bytes are
/// compared before anything is written.
///
/// # Safety
/// `base` is the mapped title image the table is for, and no title thread
/// runs yet.
pub unsafe fn install(t: &FieldOfView, base: usize) -> Result<(), String> {
    let site = base + t.viewport_call.rva;
    // SAFETY: the caller's mapped image; five bytes of its code.
    if unsafe { std::slice::from_raw_parts(site as *const u8, 5) } != t.viewport_call.bytes {
        return Err(format!("the call at title+{:#x} is not the code the table names", t.viewport_call.rva));
    }
    if TABLE.set(*t).is_err() {
        return Err("installed once already".to_owned());
    }
    // SAFETY: the caller's promise; `redirect_call` checks the call's target too.
    unsafe { callhook::redirect_call(site, base + t.viewport_from_frame, making_viewport) }.map_err(|e| e.to_string())?;
    BASE.store(base, Ordering::Release);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn horizontal_at_16_by_9(vertical: f32) -> f32 {
        (2.0 * ((vertical.to_radians() / 2.0).tan() * 16.0 / 9.0).atan()).to_degrees()
    }

    #[test]
    fn the_titles_normal_view_becomes_the_width_chosen_from_80_to_120() {
        for chosen in vicity_game::settings::FOV.iter().map(|c| c.value as f32) {
            let made = widened(TITLE_VERTICAL, factor_of(chosen));
            assert!((horizontal_at_16_by_9(made) - chosen).abs() < 0.01, "{chosen}: {made}");
        }
    }

    #[test]
    fn the_titles_view_is_untouched_by_default_and_never_narrowed() {
        assert_eq!(widened(TITLE_VERTICAL, factor_of(0.0)), TITLE_VERTICAL);
        assert_eq!(widened(TITLE_VERTICAL, factor_of(60.0)), TITLE_VERTICAL);
        assert_eq!(factor_of(f32::NAN), 1.0);
        assert_eq!(factor_of(180.0), 1.0);
    }

    #[test]
    fn a_zoomed_view_is_widened_less_and_a_scope_not_at_all() {
        let factor = factor_of(120.0);
        assert_eq!(widened(ZOOM_VERTICAL, factor), ZOOM_VERTICAL);
        assert_eq!(widened(8.0, factor), 8.0);
        let aiming = widened(35.0, factor);
        assert!(aiming > 35.0 && aiming < widened(TITLE_VERTICAL, factor), "{aiming}");
        assert!(widened(100.0, factor) <= WIDEST_VERTICAL);
    }

    #[test]
    fn the_factor_eases_between_views_and_cuts_to_a_cutscene() {
        let mut eased = Eased { view: None, factor: 1.0, at: None };
        assert_eq!(eased.step(Some(FovView::ThirdOnFoot), 1.5, 0.0), 1.5);
        let next = eased.step(Some(FovView::ThirdVehicle), 2.0, 0.016);
        assert!(next > 1.5 && next < 2.0, "{next}");
        assert_eq!(eased.step(None, 1.0, 0.016), 1.0);
    }

    #[test]
    fn each_view_has_its_own_slot() {
        assert_eq!(view_of(false, false), FovView::ThirdOnFoot);
        assert_eq!(view_of(false, true), FovView::ThirdVehicle);
        assert_eq!(view_of(true, false), FovView::FirstOnFoot);
        assert_eq!(view_of(true, true), FovView::FirstVehicle);
        let slots = [FovView::ThirdOnFoot, FovView::ThirdVehicle, FovView::FirstOnFoot, FovView::FirstVehicle].map(slot);
        assert_eq!(slots, [0, 1, 2, 3]);
    }

    #[test]
    fn a_cinematic_or_cutscene_director_is_not_gameplay() {
        let t = FieldOfView {
            viewport_call: vicity_game::hooks::CallSite { rva: 0, bytes: [0; 5] },
            viewport_from_frame: 0,
            frame_fov_at: 0x50,
            gameplay_director: 0x00,
            cinematic_directors: [0x08, 0x10],
            dominant_director: 0x18,
            render_state_at: 0x258,
            paused_at: 0x25E,
        };
        // Two directors of 0x300 bytes, not rendering (state 3) and not paused.
        let mut dirs = vec![0u64; 0x300 / 8 * 2];
        let gameplay = dirs.as_mut_ptr() as u64;
        let cinematic = gameplay + 0x300;
        for d in [gameplay, cinematic] {
            // SAFETY: inside `dirs`.
            unsafe { ((d + 0x258) as *mut u32).write_unaligned(3) };
        }
        let mut slots = [gameplay, cinematic, 0, gameplay];
        let base = slots.as_mut_ptr() as usize;
        // SAFETY: the arena covers every slot and director read.
        assert!(!unsafe { other_camera_in(base, &t) }, "gameplay rendered");
        // SAFETY: as above.
        unsafe { ((cinematic + 0x258) as *mut u32).write_unaligned(0) };
        assert!(unsafe { other_camera_in(base, &t) }, "cinematic rendering");
        // SAFETY: as above.
        unsafe { ((cinematic + 0x258) as *mut u32).write_unaligned(3) };
        // Through the pointer the reads use, so it stays valid.
        // SAFETY: slot 3 of `slots`.
        unsafe { (base as *mut u64).add(3).write(gameplay + 0x100) };
        assert!(unsafe { other_camera_in(base, &t) }, "another director rendered");
        drop(dirs);
    }
}
