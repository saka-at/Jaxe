//! The title's adaptive-trigger effects as its PS5 build describes them, and
//! the DualSense's eleven bytes for each. The effect kinds and their values
//! (bytes from the effect object's +0x10) are the PS5 build's pad handler's;
//! the encodings are the pad's own (the zone forms Linux's `hid-playstation`
//! users and Sony's SDK name Feedback 0x21, Weapon 0x25, Vibration 0x26, and
//! 0x05 for off).
//!
//! Ported from LarpCity (`larp-hle` `gameinput/ps5_trigger.rs`, itself from
//! lobomfz/VIctory-xmem#273, `pad_effects.rs` and `dualsense.rs`),
//! GPL-3.0-or-later like this crate.

use super::playstation::Trigger as Bytes;

/// How strongly the title's effects are passed on
/// (`VICITY_DS_TRIGGER_STRENGTH`: `strong`, the default, `medium`, `weak` or
/// `off`). Scaling keeps every active zone at strength 1 or more, so a weak
/// effect never turns into "no effect" by rounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Intensity {
    Strong,
    Medium,
    Weak,
    Off,
}

impl Intensity {
    pub(super) fn parse(raw: Option<&str>) -> Self {
        let Some(value) = raw.map(str::trim) else {
            return Self::Strong;
        };
        let is = |word: &str| value.eq_ignore_ascii_case(word);
        if value == "0" || is("off") || is("false") || is("none") {
            Self::Off
        } else if is("weak") || is("low") {
            Self::Weak
        } else if is("medium") || is("mid") {
            Self::Medium
        } else {
            Self::Strong
        }
    }

    /// A zone's strength (1 to 8) at this intensity.
    fn scale(self, strength: u8) -> u8 {
        let s = u16::from(strength.clamp(1, 8));
        match self {
            Self::Strong => s as u8,
            Self::Medium => ((s * 2 + 1) / 3).clamp(1, 8) as u8,
            Self::Weak => ((s + 1) / 3).clamp(1, 8) as u8,
            Self::Off => 0,
        }
    }
}

/// `effect` (an encoded Feedback, Weapon or Vibration) at `intensity`.
/// `Off` gives no effect, which the pad loop turns into a release.
pub(super) fn scale_encoded(mut effect: Bytes, intensity: Intensity) -> Bytes {
    if intensity == Intensity::Strong || effect[0] == 0 {
        return effect;
    }
    if intensity == Intensity::Off {
        return [0; 11];
    }
    match effect[0] {
        0x21 | 0x26 => {
            let active = u16::from_le_bytes([effect[1], effect[2]]);
            let packed = u32::from_le_bytes([effect[3], effect[4], effect[5], effect[6]]);
            let mut scaled = 0u32;
            for zone in 0..10 {
                if active & (1 << zone) != 0 {
                    let strength = ((packed >> (3 * zone)) & 7) as u8 + 1;
                    let next = intensity.scale(strength);
                    scaled |= u32::from(next.saturating_sub(1) & 7) << (3 * zone);
                }
            }
            effect[3..7].copy_from_slice(&scaled.to_le_bytes());
        }
        0x25 => {
            let strength = (effect[3] & 7) + 1;
            effect[3] = intensity.scale(strength).saturating_sub(1) & 7;
        }
        _ => {}
    }
    effect
}

/// A trigger effect as the title describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    Off,
    /// Resistance from `position` (zone 0 to 9) on, `strength` 1 to 8.
    Feedback {
        position: u8,
        strength: u8,
    },
    /// Resistance between `start` (2 to 7) and `end` (start + 1 to 8) that
    /// gives way, as a gun's trigger does.
    Weapon {
        start: u8,
        end: u8,
        strength: u8,
    },
    /// Vibration from `position` (zone 0 to 9) on.
    Vibration {
        position: u8,
        amplitude: u8,
        frequency: u8,
    },
    /// Resistance per zone, 0 to 8 each.
    MultiFeedback([u8; 10]),
    /// Vibration per zone, amplitude 0 to 8 each, at `frequency` Hz.
    MultiVibration {
        frequency: u8,
        amplitudes: [u8; 10],
    },
    /// Resistance rising (or falling) from `start` to `end`.
    Slope {
        start: u8,
        end: u8,
        start_strength: u8,
        end_strength: u8,
    },
}

/// The pad's eleven bytes for `effect`. Off, and an effect with no active
/// zone, is mode 0x05.
pub(super) fn encode(effect: Effect) -> Bytes {
    let mut out = [0u8; 11];
    let zones = |out: &mut Bytes, mode: u8, strengths: &[u8; 10]| {
        let (mut active, mut force) = (0u16, 0u32);
        for (zone, &strength) in strengths.iter().enumerate() {
            if strength > 0 {
                active |= 1 << zone;
                force |= u32::from((strength.min(8) - 1) & 7) << (3 * zone);
            }
        }
        if active == 0 {
            out[0] = 0x05;
            return;
        }
        out[0] = mode;
        out[1..3].copy_from_slice(&active.to_le_bytes());
        out[3..7].copy_from_slice(&force.to_le_bytes());
    };
    let from = |position: u8, strength: u8| {
        let mut s = [0u8; 10];
        for zone in s.iter_mut().skip(usize::from(position.min(9))) {
            *zone = strength;
        }
        s
    };
    match effect {
        Effect::Off => out[0] = 0x05,
        Effect::Feedback { position, strength } => zones(&mut out, 0x21, &from(position, strength)),
        Effect::Weapon {
            start,
            end,
            strength,
        } => {
            let start = start.clamp(2, 7);
            let end = end.clamp(start + 1, 8);
            if strength == 0 {
                out[0] = 0x05;
            } else {
                let mask: u16 = (1 << start) | (1 << end);
                out[0] = 0x25;
                out[1..3].copy_from_slice(&mask.to_le_bytes());
                out[3] = (strength.min(8) - 1) & 7;
            }
        }
        Effect::Vibration {
            position,
            amplitude,
            frequency,
        } => vibration(&mut out, frequency, &from(position, amplitude), zones),
        Effect::MultiFeedback(strengths) => zones(&mut out, 0x21, &strengths),
        Effect::MultiVibration {
            frequency,
            amplitudes,
        } => vibration(&mut out, frequency, &amplitudes, zones),
        Effect::Slope {
            start,
            end,
            start_strength,
            end_strength,
        } => {
            let start = start.min(8);
            let end = end.clamp(start + 1, 9);
            let slope =
                (f32::from(end_strength) - f32::from(start_strength)) / f32::from(end - start);
            let mut s = [0u8; 10];
            for (zone, strength) in (0u8..).zip(s.iter_mut()) {
                if zone >= start {
                    *strength = if zone <= end {
                        (f32::from(start_strength) + slope * f32::from(zone - start)).round() as u8
                    } else {
                        end_strength
                    };
                }
            }
            zones(&mut out, 0x21, &s);
        }
    }
    out
}

/// A vibration: mode 0x26 with the frequency at byte 9; no frequency is off.
fn vibration(
    out: &mut Bytes,
    frequency: u8,
    amplitudes: &[u8; 10],
    zones: impl Fn(&mut Bytes, u8, &[u8; 10]),
) {
    if frequency == 0 {
        out[0] = 0x05;
        return;
    }
    zones(out, 0x26, amplitudes);
    if out[0] == 0x26 {
        out[9] = frequency;
    }
}

/// The effect of the title's `kind` with the values `v` (the object's bytes
/// from +0x10), `None` for a kind that is not a trigger effect.
pub(super) fn decode(kind: i32, v: &[u8; 16]) -> Option<Effect> {
    let ten = |at: usize| -> [u8; 10] { v[at..at + 10].try_into().unwrap_or([0; 10]) };
    Some(match kind {
        2 => Effect::Off,
        3 => Effect::Feedback {
            position: v[0],
            strength: v[1],
        },
        4 => Effect::Weapon {
            start: v[0],
            end: v[1],
            strength: v[2],
        },
        5 => Effect::Vibration {
            position: v[0],
            amplitude: v[1],
            frequency: v[2],
        },
        7 => Effect::MultiFeedback(ten(0)),
        8 => Effect::Slope {
            start: v[0],
            end: v[1],
            start_strength: v[2],
            end_strength: v[3],
        },
        9 => Effect::MultiVibration {
            frequency: v[0],
            amplitudes: ten(1),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference's own expectations (LarpCity `ps5_trigger.rs` tests),
    /// the weapon bytes among them noted there as tested on a pad.
    #[test]
    fn effects_encode_as_the_reference_does() {
        assert_eq!(encode(Effect::Off), [5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            encode(Effect::Weapon {
                start: 2,
                end: 6,
                strength: 8
            }),
            [0x25, 0x44, 0x00, 0x07, 0, 0, 0, 0, 0, 0, 0]
        );
        let v = encode(Effect::Vibration {
            position: 4,
            amplitude: 8,
            frequency: 30,
        });
        let force: u32 = (4..10).map(|z| 7u32 << (3 * z)).sum();
        assert_eq!(v[..3], [0x26, 0xF0, 0x03]);
        assert_eq!(u32::from_le_bytes(v[3..7].try_into().unwrap()), force);
        assert_eq!(v[9], 30);
        let f = encode(Effect::Feedback {
            position: 5,
            strength: 3,
        });
        assert_eq!(f[0], 0x21);
        assert_eq!(u16::from_le_bytes([f[1], f[2]]), 0b11_1110_0000);
        assert_eq!(
            u32::from_le_bytes(f[3..7].try_into().unwrap()),
            (5..10).map(|z| 2u32 << (3 * z)).sum()
        );
        let m = encode(Effect::MultiFeedback([0, 0, 0, 0, 0, 0, 2, 3, 2, 2]));
        assert_eq!(u16::from_le_bytes([m[1], m[2]]), 0b11_1100_0000);
        assert_eq!(encode(Effect::MultiFeedback([0; 10]))[0], 0x05);
        let mv = encode(Effect::MultiVibration {
            frequency: 40,
            amplitudes: [0, 0, 0, 0, 0, 0, 0, 2, 8, 0],
        });
        assert_eq!(mv[..3], [0x26, 0x80, 0x01]);
        assert_eq!(
            u32::from_le_bytes(mv[3..7].try_into().unwrap()),
            (1 << 21) | (7 << 24)
        );
        assert_eq!(mv[9], 40);
        assert_eq!(
            encode(Effect::MultiVibration {
                frequency: 0,
                amplitudes: [8; 10]
            })[0],
            0x05
        );
        let s = encode(Effect::Slope {
            start: 0,
            end: 7,
            start_strength: 1,
            end_strength: 8,
        });
        assert_eq!(u16::from_le_bytes([s[1], s[2]]), 0x3FF);
        assert_eq!(s[3] & 7, 0);
    }

    #[test]
    fn the_title_kinds_decode() {
        let mut v = [0u8; 16];
        v[..3].copy_from_slice(&[2, 6, 8]);
        assert_eq!(
            decode(4, &v),
            Some(Effect::Weapon {
                start: 2,
                end: 6,
                strength: 8
            })
        );
        let mut mv = [0u8; 16];
        mv[0] = 30;
        mv[8] = 4;
        mv[9] = 8;
        assert_eq!(
            decode(9, &mv),
            Some(Effect::MultiVibration {
                frequency: 30,
                amplitudes: [0, 0, 0, 0, 0, 0, 0, 4, 8, 0]
            })
        );
        assert_eq!(decode(2, &v), Some(Effect::Off));
        // 0 and 1 are the rumble motors' kinds, 6 the light bar's: not a
        // trigger's.
        assert_eq!(decode(0, &v), None);
        assert_eq!(decode(6, &v), None);
    }

    #[test]
    fn intensity_scales_without_losing_an_active_zone() {
        assert_eq!(Intensity::parse(None), Intensity::Strong);
        assert_eq!(Intensity::parse(Some(" Medium ")), Intensity::Medium);
        assert_eq!(Intensity::parse(Some("LOW")), Intensity::Weak);
        assert_eq!(Intensity::parse(Some("0 ")), Intensity::Off);
        assert_eq!(Intensity::parse(Some("whatever")), Intensity::Strong);

        let weapon = encode(Effect::Weapon {
            start: 2,
            end: 6,
            strength: 8,
        });
        assert_eq!(scale_encoded(weapon, Intensity::Strong), weapon);
        assert_eq!(scale_encoded(weapon, Intensity::Medium)[3], 4);
        assert_eq!(scale_encoded(weapon, Intensity::Weak)[3], 2);
        assert_eq!(scale_encoded(weapon, Intensity::Off), [0; 11]);

        let vibration = encode(Effect::MultiVibration {
            frequency: 42,
            amplitudes: [0, 0, 0, 0, 0, 0, 0, 2, 8, 0],
        });
        let medium = scale_encoded(vibration, Intensity::Medium);
        assert_eq!(medium[..3], vibration[..3]);
        assert_eq!(medium[9], 42);
        let packed = u32::from_le_bytes(medium[3..7].try_into().unwrap());
        assert_eq!((packed >> 21) & 7, 0); // 2 -> 1
        assert_eq!((packed >> 24) & 7, 4); // 8 -> 5
        let weak = scale_encoded(vibration, Intensity::Weak);
        let packed = u32::from_le_bytes(weak[3..7].try_into().unwrap());
        assert_eq!((packed >> 21) & 7, 0); // stays at 1
        assert_eq!((packed >> 24) & 7, 2); // 8 -> 3
    }
}
