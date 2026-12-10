//! What a person does on host pad slot 0, written down as it happens:
//! `JAXE_INPUT_RECORD=<path>`. The file is an input script
//! ([`super::script`]): one step a line, its moment in seconds since the
//! process started, so that it plays again as it was with
//! `JAXE_INPUT_SCRIPT`, and a run nobody should have touched shows whether
//! somebody did.
//!
//! Buttons are written as they go down and up. Sticks and triggers are
//! written when they move by a step ([`STEP`]) and at rest as 0, which in a
//! script hands them back to the host: small tremors of a stick at rest
//! ([`REST`]) are not written.
//!
//! Only the host's pad is recorded, under the script's and the live file's
//! (`JAXE_INPUT_SCRIPT`, `JAXE_INPUT_LIVE`): their steps are in the log
//! already and would play twice.

use std::io::Write;
use std::time::Instant;

use super::script::BUTTONS;
use super::{PadState, Source};

/// A stick or trigger is written when it has moved this far.
const STEP: f32 = 0.05;
/// A stick nearer its middle than this is at rest.
const REST: f32 = 0.15;
/// A trigger pressed less than this is at rest.
const TRIGGER_REST: f32 = 0.05;

/// A stick's or trigger's value as it is written: at rest 0, else to the
/// nearest step.
fn level(v: f32, rest: f32) -> f32 {
    if !v.is_finite() || v.abs() < rest { 0.0 } else { (v.clamp(-1.0, 1.0) / STEP).round() * STEP }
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
    fn of(pad: &PadState) -> Written {
        let known = BUTTONS.iter().fold(0, |all, b| all | b.1);
        // A stick is at rest by its distance from the middle, not by each
        // axis: a push straight up is not written as 0 across.
        let stick = |x: f32, y: f32| if x.hypot(y) < REST { (0.0, 0.0) } else { (level(x, 0.0), level(y, 0.0)) };
        Written {
            buttons: pad.buttons & known,
            sticks: [stick(pad.left_x, pad.left_y), stick(pad.right_x, pad.right_y)],
            triggers: [level(pad.left_trigger, TRIGGER_REST), level(pad.right_trigger, TRIGGER_REST)],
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

/// The host's input, its slot 0 written down.
struct Recorded {
    host: Box<dyn Source>,
    started: Instant,
    out: std::io::BufWriter<std::fs::File>,
    last: Written,
    said: bool,
}

impl Source for Recorded {
    fn pad(&mut self, slot: usize) -> Option<PadState> {
        let pad = self.host.pad(slot);
        if slot == 0 {
            // (No pad there: everything at rest, so what was held is let go.)
            let now = Written::of(&pad.unwrap_or_default());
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

/// The host's input, written down into the file `JAXE_INPUT_RECORD` names;
/// the host's as it is when it names none or the file cannot be made.
pub(super) fn wrap(host: Box<dyn Source>, started: impl FnOnce() -> Instant) -> Box<dyn Source> {
    let Some(path) = std::env::var_os("JAXE_INPUT_RECORD").filter(|p| !p.is_empty()).map(std::path::PathBuf::from) else {
        return host;
    };
    let made = std::fs::File::create(&path).and_then(|file| {
        let mut out = std::io::BufWriter::new(file);
        writeln!(out, "# Pad slot 0 as a person used it (JAXE_INPUT_RECORD): an input script, seconds since the process started.")?;
        out.flush()?;
        Ok(out)
    });
    match made {
        Ok(out) => {
            tracing::info!(path = %path.display(), "input record: what a person does on pad slot 0 is written there, as an input script");
            Box::new(Recorded { host, started: started(), out, last: Written::default(), said: false })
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
    fn what_is_written_is_a_script() {
        let moved = Written::of(&pad(A, (-0.4, 0.7), 1.0));
        let text: String = moved.steps_from(&Written::default()).iter().map(|s| format!("1.250s {s}\n")).collect();
        let steps = crate::modules::gameinput::script::parse_for_tests(&text);
        assert_eq!(steps, Ok(3));
    }
}
