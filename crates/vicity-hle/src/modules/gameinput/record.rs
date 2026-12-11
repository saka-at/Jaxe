//! What a person does on the host's pads, written down as it happens:
//! `VICITY_INPUT_RECORD=<path>`. The file is an input script
//! ([`super::script`]): one step a line, its moment in seconds since the
//! process started, so that it plays again as it was with
//! `VICITY_INPUT_SCRIPT`, and a run nobody should have touched shows whether
//! somebody did.
//!
//! Buttons are written as they go down and up. Sticks and triggers are
//! written when they move by a step ([`STEP`]) and at rest as 0, which in a
//! script hands them back to the host: small tremors of a stick at rest
//! ([`REST`]) are not written, and one held near the edge of a step or of
//! rest does not flip between the two ([`Written::after`]).
//!
//! Every host pad counts, joined as the title gets them ([`super::joined`]):
//! the pad a person holds is not always the first.
//!
//! The moments are the process's, so a recording plays at the same moments
//! of the next process, not of its game: a boot that takes longer shifts it.
//!
//! Only the host's pad is recorded, under the script's and the live file's
//! (`VICITY_INPUT_SCRIPT`, `VICITY_INPUT_LIVE`): their steps are in the log
//! already and would play twice.

use std::io::Write;
use std::time::Instant;

use super::script::BUTTONS;
use super::{PADS, PadState, Source};

/// A stick or trigger is written when it has moved this far.
const STEP: f32 = 0.05;
/// A stick nearer its middle than this is at rest.
const REST: f32 = 0.15;
/// A trigger pressed less than this is at rest.
const TRIGGER_REST: f32 = 0.05;

/// A stick's or trigger's value as it is written: at rest 0, else to the
/// nearest step.
fn level(v: f32, rest: f32) -> f32 {
    // (`+ 0.0`: a small pull below the middle is 0, not the -0 that would be written as `-0.00`.)
    if !v.is_finite() || v.abs() < rest { 0.0 } else { (v.clamp(-1.0, 1.0) / STEP).round() * STEP + 0.0 }
}

/// A value as it is written after `before` was: the same until it has moved
/// most of a step, so that one held at the edge between two steps is not
/// written again with every reading.
fn moved(v: f32, before: f32) -> f32 {
    if v.is_finite() && (v - before).abs() < STEP * 0.75 { before } else { level(v, 0.0) }
}

/// What is written of a reading: the buttons a script knows, sticks (left,
/// right) and triggers (left, right) as their written values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Written {
    buttons: u32,
    sticks: [(f32, f32); 2],
    triggers: [f32; 2],
}

impl Written {
    #[cfg(test)]
    fn of(pad: &PadState) -> Written {
        Written::after(pad, &Written::default())
    }

    /// What is written of a reading when `before` was written last. A stick
    /// or trigger at rest leaves it a step further out than it comes back
    /// to it, and a value is the same until it has moved most of a step.
    fn after(pad: &PadState, before: &Written) -> Written {
        let known = BUTTONS.iter().fold(0, |all, b| all | b.1);
        // A stick is at rest by its distance from the middle, not by each
        // axis: a push straight up is not written as 0 across.
        let stick = |x: f32, y: f32, was: (f32, f32)| {
            let reach = x.hypot(y);
            let rested = was == (0.0, 0.0);
            if !reach.is_finite() || reach < REST || (rested && reach < REST + STEP) {
                (0.0, 0.0)
            } else if rested {
                (level(x, 0.0), level(y, 0.0))
            } else {
                (moved(x, was.0), moved(y, was.1))
            }
        };
        let trigger = |v: f32, was: f32| {
            if !v.is_finite() || v < TRIGGER_REST || (was == 0.0 && v < TRIGGER_REST + STEP) {
                0.0
            } else if was == 0.0 {
                level(v, 0.0)
            } else {
                moved(v, was)
            }
        };
        Written {
            buttons: pad.buttons & known,
            sticks: [stick(pad.left_x, pad.left_y, before.sticks[0]), stick(pad.right_x, pad.right_y, before.sticks[1])],
            triggers: [trigger(pad.left_trigger, before.triggers[0]), trigger(pad.right_trigger, before.triggers[1])],
        }
    }

    /// The steps that make `self` of `before`, in a script's words.
    fn steps_from(&self, before: &Written) -> Vec<String> {
        let mut out = Vec::new();
        for (name, bit) in BUTTONS {
            match (before.buttons & bit != 0, self.buttons & bit != 0) {
                (false, true) => out.push(format!("down {name}")),
                (true, false) => out.push(format!("up {name}")),
                _ => {}
            }
        }
        for (i, side) in ["l", "r"].iter().enumerate() {
            if self.sticks[i] != before.sticks[i] {
                out.push(format!("stick {side} {:.2} {:.2}", self.sticks[i].0, self.sticks[i].1));
            }
            if self.triggers[i] != before.triggers[i] {
                out.push(format!("trigger {side} {:.2}", self.triggers[i]));
            }
        }
        out
    }
}

/// The host's input, its pads written down as the one the title gets.
struct Recorded {
    host: Box<dyn Source>,
    /// Each slot as it was read last.
    seen: [Option<PadState>; PADS],
    started: Instant,
    out: std::io::BufWriter<std::fs::File>,
    last: Written,
    said: bool,
}

impl Source for Recorded {
    fn pad(&mut self, slot: usize) -> Option<PadState> {
        let pad = self.host.pad(slot);
        if let Some(seen) = self.seen.get_mut(slot) {
            *seen = pad;
        }
        // The slots are read in a row (`Hub::poll`): written once they all are.
        if slot == PADS - 1 {
            // (No pad there: everything at rest, so what was held is let go.)
            let one = super::joined(self.seen).into_iter().flatten().next().unwrap_or_default();
            let now = Written::after(&one, &self.last);
            let steps = now.steps_from(&self.last);
            if !steps.is_empty() {
                let at = self.started.elapsed().as_secs_f64();
                let wrote = steps.iter().try_for_each(|s| writeln!(self.out, "{at:.3}s {s}")).and_then(|()| self.out.flush());
                if wrote.is_err() && !self.said {
                    self.said = true;
                    tracing::warn!("input record: a step could not be written");
                }
                self.last = now;
            }
        }
        pad
    }
    fn keys(&mut self) -> Vec<super::KeyState> {
        self.host.keys()
    }
    fn rumbler(&self) -> super::Rumbler {
        self.host.rumbler()
    }
}

/// The host's input, written down into the file `VICITY_INPUT_RECORD` names;
/// the host's as it is when it names none or the file cannot be made.
pub(super) fn wrap(host: Box<dyn Source>, started: impl FnOnce() -> Instant) -> Box<dyn Source> {
    let Some(path) = std::env::var_os("VICITY_INPUT_RECORD").filter(|p| !p.is_empty()).map(std::path::PathBuf::from) else {
        return host;
    };
    let made = std::fs::File::create(&path).and_then(|file| {
        let mut out = std::io::BufWriter::new(file);
        writeln!(out, "# The pad as a person used it (VICITY_INPUT_RECORD): an input script, seconds since the process started.")?;
        out.flush()?;
        Ok(out)
    });
    match made {
        Ok(out) => {
            tracing::info!(path = %path.display(), "input record: what a person does on the pad is written there, as an input script");
            Box::new(Recorded { host, seen: [None; PADS], started: started(), out, last: Written::default(), said: false })
        }
        Err(e) => {
            tracing::warn!(path = %path.display(), %e, "input record: the file cannot be made, nothing is recorded");
            host
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::gameinput::{A, X};

    fn pad(buttons: u32, left: (f32, f32), right_trigger: f32) -> PadState {
        PadState { buttons, left_x: left.0, left_y: left.1, right_trigger, ..PadState::default() }
    }

    #[test]
    fn buttons_are_written_as_they_go_down_and_up() {
        let rest = Written::default();
        let a = Written::of(&pad(A, (0.0, 0.0), 0.0));
        assert_eq!(a.steps_from(&rest), ["down A"]);
        let x = Written::of(&pad(X, (0.0, 0.0), 0.0));
        assert_eq!(x.steps_from(&a), ["up A", "down X"]);
        assert!(x.steps_from(&x).is_empty());
    }

    #[test]
    fn a_stick_at_rest_is_zero_and_small_moves_are_not_written() {
        let rest = Written::default();
        // Tremor around the middle: nothing.
        assert!(Written::of(&pad(0, (0.08, -0.1), 0.0)).steps_from(&rest).is_empty());
        // Straight up: across stays 0, though it is under the rest distance by itself.
        let up = Written::of(&pad(0, (0.02, 0.9), 0.0));
        assert_eq!(up.steps_from(&rest), ["stick l 0.00 0.90"]);
        // Less than half a step on: the same written value.
        assert!(Written::of(&pad(0, (0.02, 0.91), 0.0)).steps_from(&up).is_empty());
        // Back to the middle: 0 0, which hands the stick back in a script.
        assert_eq!(rest.steps_from(&up), ["stick l 0.00 0.00"]);
        let trigger = Written::of(&pad(0, (0.0, 0.0), 0.52));
        assert_eq!(trigger.steps_from(&rest), ["trigger r 0.50"]);
        assert!(Written::of(&pad(0, (0.0, 0.0), 0.03)).steps_from(&rest).is_empty());
    }

    #[test]
    fn a_value_at_an_edge_is_not_written_again_and_again() {
        let rest = Written::default();
        // Leaving rest takes a step more than coming back to it.
        assert_eq!(Written::after(&pad(0, (0.17, 0.0), 0.07), &rest), rest);
        let out = Written::after(&pad(0, (0.22, 0.0), 0.12), &rest);
        assert_eq!(out.steps_from(&rest), ["stick l 0.20 0.00", "trigger r 0.10"]);
        assert_eq!(Written::after(&pad(0, (0.17, 0.0), 0.07), &out), out);
        assert_eq!(Written::after(&pad(0, (0.1, 0.0), 0.02), &out), rest);
        // Between two steps: 0.524 and 0.526 round apart, and are one value.
        let held = Written::after(&pad(0, (0.524, 0.0), 0.0), &rest);
        assert_eq!(Written::after(&pad(0, (0.526, 0.0), 0.0), &held), held);
        assert_eq!(Written::after(&pad(0, (0.6, 0.0), 0.0), &held).sticks[0], (0.6, 0.0));
        // Below the middle by a little: 0, not -0.
        let up = Written::after(&pad(0, (-0.02, 0.9), 0.0), &rest);
        assert_eq!(up.steps_from(&rest), ["stick l 0.00 0.90"]);
    }

    /// A host with a pad in the given slots only.
    struct Slots([Option<PadState>; PADS]);
    impl Source for Slots {
        fn pad(&mut self, slot: usize) -> Option<PadState> {
            self.0[slot]
        }
        fn keys(&mut self) -> Vec<crate::modules::gameinput::KeyState> {
            Vec::new()
        }
        fn rumbler(&self) -> crate::modules::gameinput::Rumbler {
            Box::new(|_, _, _| {})
        }
    }

    #[test]
    fn a_pad_in_any_slot_is_recorded() {
        let path = std::env::temp_dir().join(format!("vicity-record-test-{}.txt", std::process::id()));
        let mut slots = [None; PADS];
        slots[2] = Some(pad(A, (0.0, 0.0), 0.0));
        let mut recorded = Recorded {
            host: Box::new(Slots(slots)),
            seen: [None; PADS],
            started: Instant::now(),
            out: std::io::BufWriter::new(std::fs::File::create(&path).unwrap()),
            last: Written::default(),
            said: false,
        };
        for slot in 0..PADS {
            recorded.pad(slot);
        }
        drop(recorded);
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(text.trim_end().ends_with("s down A"), "{text}");
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn what_is_written_is_a_script() {
        let moved = Written::of(&pad(A, (-0.4, 0.7), 1.0));
        let text: String = moved.steps_from(&Written::default()).iter().map(|s| format!("1.250s {s}\n")).collect();
        let steps = crate::modules::gameinput::script::parse_for_tests(&text);
        assert_eq!(steps, Ok(3));
    }
}
