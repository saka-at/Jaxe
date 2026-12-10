//! Ported from ReVIctory (GPL-3.0-or-later),
//! `crates/victory-loader/src/tint_lookup.rs`, itself from larp #553: the
//! same step, test and exit. Changed here: the check lies in a page of ours
//! near the image (as our detours' code does) and not in the title's int3
//! padding at +0x55E_824D, and it tests the group for an empty slot the way
//! the title's own insert does (`vpsignb`, true for 0x80 only) where the
//! source tested bit 7 of every tag.
//!
//! The per-object tint lookup gives up on a missing key (on by default;
//! `VICITY_TINT_LOOP_FIX=0` leaves the title's code as it is). An object still
//! in a view's draw list after its entry was removed from the title's tint
//! table makes the lookup probe group after group for a key that is not
//! there, without ever stopping at a group with an empty slot, so its render
//! worker spins for good and no frame begins again: the permanent freeze
//! when the house-repairs task completes (`vicity_game::hooks::TintLookup`).
//!
//! The probe's step now jumps to the check: it loads the probed group's 16
//! tags and looks for an empty slot (0x80). A group with one means the key
//! is not in the table: the lookup returns through its own exit and the
//! object draws without its tint for that frame. Otherwise the stock step
//! (`inc eax`) and on to the next group. Lookups of keys that are in the
//! table are unchanged: a key's probe never passes a group with an empty
//! slot, as the insert puts each key in the first group that has one.

use vicity_game::hooks::TintLookup;

/// The check placed at `at` for the lookup in the image at `base`: in the
/// registers the step has (`eax` the probed group's index, `rdx` the
/// groups), the group's tags, an empty slot among them to the function's
/// exit, else `inc eax` and the loop head. It uses `r11` and `xmm1`, which
/// the loop head sets before it reads them, and moves no stack. `None` when
/// the stub is out of a 32-bit jump's reach of the image.
fn check_code(t: &TintLookup, base: usize, at: usize) -> Option<Vec<u8>> {
    let mut code = Vec::with_capacity(48);
    // lea r11, [rax+rax*8]; shl r11, 4: the group's offset (0x90 bytes each).
    code.extend_from_slice(&[0x4C, 0x8D, 0x1C, 0xC0, 0x49, 0xC1, 0xE3, 0x04]);
    // vmovdqu xmm1, [rdx+r11]: its 16 tags.
    code.extend_from_slice(&[0xC4, 0xA1, 0x7A, 0x6F, 0x0C, 0x1A]);
    // vpsignb xmm1, xmm1, xmm1: 0x80 (empty) stays negative; a tag (bit 7
    // clear) and any other byte with bit 7 set come out with bit 7 clear.
    code.extend_from_slice(&[0xC4, 0xE2, 0x71, 0x08, 0xC9]);
    // vpmovmskb r11d, xmm1; test r11d, r11d: a bit per empty slot.
    code.extend_from_slice(&[0xC5, 0x79, 0xD7, 0xD9, 0x45, 0x85, 0xDB]);
    let rel = |code: &Vec<u8>, to: usize| -> Option<[u8; 4]> {
        let end = at + code.len() + 4;
        i32::try_from(to as i64 - end as i64)
            .ok()
            .map(i32::to_le_bytes)
    };
    // jne exit: the key is not in the table.
    code.extend_from_slice(&[0x0F, 0x85]);
    let to = rel(&code, base + t.exit.rva)?;
    code.extend_from_slice(&to);
    // inc eax; jmp loop head: the stock step.
    code.extend_from_slice(&[0xFF, 0xC0, 0xE9]);
    let to = rel(&code, base + t.loop_head.rva)?;
    code.extend_from_slice(&to);
    Some(code)
}

/// The places of `t` whose bytes `read` returns differently, as text.
fn differences(t: &TintLookup, read: impl Fn(usize, usize) -> Vec<u8>) -> Vec<String> {
    [
        ("the step", &t.step),
        ("the loop head", &t.loop_head),
        ("the exit", &t.exit),
    ]
    .into_iter()
    .filter_map(|(what, code)| {
        let got = read(code.rva, code.bytes.len());
        (got != code.bytes).then(|| {
            format!(
                "{what} at title+{:#x}: {got:02x?}, expected {:02x?}",
                code.rva, code.bytes
            )
        })
    })
    .collect()
}

/// Whether `value` (of `VICITY_TINT_LOOP_FIX`) asks to leave the title's code
/// as it is.
fn off(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "0")
}

/// Points the tint lookup's step at the check (`check_code`), in the image
/// at `base`, if it is a build we have the places for
/// (`vicity_game::hooks::TintLookup`) and `VICITY_TINT_LOOP_FIX` is not 0. The
/// step, the loop head and the exit are compared first, and nothing is
/// written, with a warning, when one differs. Call once, before the title
/// runs.
pub fn install(blake3_hex: &str, base: usize) {
    const WITHOUT: &str =
        "a tint lookup of a removed object can freeze the game for good (the house-repairs task)";
    if off(std::env::var("VICITY_TINT_LOOP_FIX").ok().as_deref()) {
        tracing::info!("hook: tint lookup left as the title has it (VICITY_TINT_LOOP_FIX=0)");
        return;
    }
    let Some(t) = vicity_game::hooks::hooks(blake3_hex).and_then(|h| h.tint_lookup) else {
        tracing::warn!("hook: none for this build (tint lookup): {WITHOUT}");
        return;
    };
    // SAFETY: the table is for this exact image (its hash), mapped at `base`;
    // reads of its code.
    let bad = differences(&t, |rva, len| {
        unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) }.to_vec()
    });
    if !bad.is_empty() {
        tracing::warn!(
            "hook: tint lookup not patched, the image differs: {}; {WITHOUT}",
            bad.join("; ")
        );
        return;
    }
    // An empty stub when out of reach: `jump_stub` refuses it, nothing written.
    let stub = |at| check_code(&t, base, at).unwrap_or_default();
    // SAFETY: the table is for this exact image (its hash), mapped at `base`,
    // and no title code runs yet; the step is two whole instructions that
    // only their first is branched to, and the check runs on the lookup's
    // frame with the step's registers.
    match unsafe { vicity_loader::jump_stub(base + t.step.rva, t.step.bytes, stub) } {
        Ok(at) => tracing::info!(
            "hook: tint lookup returns on a missing key (VICITY_TINT_LOOP_FIX=0 turns it off): the step at title+{:#x} goes through {at:#x}",
            t.step.rva
        ),
        Err(e) => tracing::warn!(
            "hook: tint lookup at title+{:#x} not patched: {e}; {WITHOUT}",
            t.step.rva
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

    const RETAIL_BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

    fn table() -> TintLookup {
        vicity_game::hooks::hooks(RETAIL_BUILD)
            .and_then(|h| h.tint_lookup)
            .expect("the build's entry")
    }

    fn decode(code: &[u8], ip: usize) -> Vec<Instruction> {
        let mut d = Decoder::with_ip(64, code, ip as u64, DecoderOptions::NONE);
        let mut out = Vec::new();
        while d.can_decode() {
            let i = d.decode();
            assert!(!i.is_invalid(), "{code:02x?} at {:#x}", i.ip());
            out.push(i);
        }
        out
    }

    #[test]
    fn the_switch_is_on_unless_zero() {
        assert!(!off(None));
        assert!(!off(Some("1")));
        assert!(off(Some("0")));
    }

    /// The stock step is `inc eax; jmp` the loop head, and the loop head is
    /// what the check relies on: it writes `rbx`, `xmm1` and `r11` before it
    /// reads them, from `eax` and `rdx`.
    #[test]
    fn the_table_is_the_lookups_step_and_loop_head() {
        let t = table();
        let step = decode(t.step.bytes, t.step.rva);
        assert_eq!(
            step.iter().map(Instruction::mnemonic).collect::<Vec<_>>(),
            [Mnemonic::Inc, Mnemonic::Jmp]
        );
        assert_eq!(step[0].op0_register(), Register::EAX);
        assert_eq!(step[1].near_branch_target(), t.loop_head.rva as u64);
        let head = decode(t.loop_head.bytes, t.loop_head.rva);
        assert_eq!(
            head.iter().map(Instruction::mnemonic).collect::<Vec<_>>(),
            [
                Mnemonic::And,
                Mnemonic::Lea,
                Mnemonic::Shl,
                Mnemonic::Vpcmpeqb,
                Mnemonic::Vpmovmskb
            ]
        );
        assert_eq!(head[3].op0_register(), Register::XMM1);
        assert_eq!(
            (head[3].memory_base(), head[3].memory_index()),
            (Register::RDX, Register::RBX)
        );
        assert_eq!(head[4].op0_register(), Register::R11D);
        let exit = decode(t.exit.bytes, t.exit.rva);
        assert_eq!(exit.first().map(Instruction::mnemonic), Some(Mnemonic::Add));
        assert_eq!(exit.last().map(Instruction::mnemonic), Some(Mnemonic::Ret));
    }

    /// The check decodes to what it says, reads the probed group at `rdx +
    /// group * 0x90`, and its two jumps land on the exit and the loop head.
    #[test]
    fn the_check_returns_on_an_empty_slot_or_steps_on() {
        let t = table();
        let base = 0x1_4000_0000;
        // A page of ours near the image, as `jump_stub` finds one.
        let at = base + 0x0B10_0000;
        let code = check_code(&t, base, at).expect("in reach");
        assert!(code.len() <= 48, "one detour slot: {}", code.len());
        let ins = decode(&code, at);
        assert_eq!(
            ins.iter().map(Instruction::mnemonic).collect::<Vec<_>>(),
            [
                Mnemonic::Lea,
                Mnemonic::Shl,
                Mnemonic::Vmovdqu,
                Mnemonic::Vpsignb,
                Mnemonic::Vpmovmskb,
                Mnemonic::Test,
                Mnemonic::Jne,
                Mnemonic::Inc,
                Mnemonic::Jmp
            ]
        );
        assert_eq!(
            (
                ins[0].op0_register(),
                ins[0].memory_base(),
                ins[0].memory_index(),
                ins[0].memory_index_scale()
            ),
            (Register::R11, Register::RAX, Register::RAX, 8)
        );
        assert_eq!(
            (
                ins[1].op0_register(),
                ins[1].op1_kind(),
                ins[1].immediate8()
            ),
            (Register::R11, OpKind::Immediate8, 4)
        );
        assert_eq!(
            (
                ins[2].op0_register(),
                ins[2].memory_base(),
                ins[2].memory_index()
            ),
            (Register::XMM1, Register::RDX, Register::R11)
        );
        assert_eq!(
            [
                ins[3].op0_register(),
                ins[3].op1_register(),
                ins[3].op2_register()
            ],
            [Register::XMM1; 3]
        );
        assert_eq!(
            (ins[4].op0_register(), ins[4].op1_register()),
            (Register::R11D, Register::XMM1)
        );
        assert_eq!(ins[6].near_branch_target(), (base + t.exit.rva) as u64);
        assert_eq!(ins[7].op0_register(), Register::EAX);
        assert_eq!(ins[8].near_branch_target(), (base + t.loop_head.rva) as u64);
        // Nothing but r11, xmm1, eax and the flags is written.
        let mut info = iced_x86::InstructionInfoFactory::new();
        for i in &ins {
            for r in info.info(i).used_registers() {
                if matches!(
                    r.access(),
                    iced_x86::OpAccess::Write
                        | iced_x86::OpAccess::ReadWrite
                        | iced_x86::OpAccess::CondWrite
                ) {
                    assert!(
                        matches!(
                            r.register().full_register(),
                            Register::R11 | Register::ZMM1 | Register::RAX
                        ),
                        "{:?} writes {:?}",
                        i.mnemonic(),
                        r.register()
                    );
                }
            }
        }
        // Out of reach: no code.
        assert_eq!(check_code(&t, base, base + 0x1_0000_0000), None);
    }

    /// The test the check makes, on the bytes it makes it on: `vpsignb` of a
    /// byte with itself keeps bit 7 for 0x80 alone.
    #[test]
    fn only_an_empty_slot_ends_the_probe() {
        let sign = |b: u8| -> u8 {
            let v = b as i8;
            (if v < 0 { v.wrapping_neg() } else { v }) as u8
        };
        for b in 0..=255u8 {
            assert_eq!(sign(b) & 0x80 != 0, b == 0x80, "{b:#x}");
        }
    }

    /// Every place is compared: one byte off at any refuses the fix.
    #[test]
    fn every_place_is_compared_before_the_patch() {
        let t = table();
        let places = [t.step, t.loop_head, t.exit];
        let stock = |rva: usize, len: usize| {
            places
                .iter()
                .find(|c| c.rva == rva)
                .map_or_else(|| vec![0xCC; len], |c| c.bytes[..len].to_vec())
        };
        assert!(differences(&t, stock).is_empty());
        for p in places {
            for i in 0..p.bytes.len() {
                let changed = |rva: usize, len: usize| {
                    let mut b = stock(rva, len);
                    if rva == p.rva {
                        b[i] ^= 0x01;
                    }
                    b
                };
                assert_eq!(
                    differences(&t, changed).len(),
                    1,
                    "title+{:#x} byte {i}",
                    p.rva
                );
            }
        }
    }
}
