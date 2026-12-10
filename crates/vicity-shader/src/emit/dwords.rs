//! 64-bit integer compares made on the two 32-bit dwords of their operands, for AMD's D3D12
//! shader compiler, which gets some compares of 64-bit integers wrong (`lower`'s
//! [`super::lower::mad64_carry_dwords`] and [`super::lower::i64_compare_dwords`] say where and
//! switch them). The high dwords decide (signed for a signed compare); equal high dwords leave it
//! to the low dwords, compared unsigned. Exact on every host: the same answer as the 64-bit
//! compare, in 32-bit compares and `i1` logic.
//!
//! Ported from DropItLikeItsHot (GPL-3.0-or-later; its `emit::lower` `v_mad_u64_u32` carry and
//! `v_cmp_*_u64`/`_i64` with `LARP_MAD64_CARRY_DWORDS` and `LARP_I64_COMPARE_DWORDS`, there after
//! DILIH 79c0c93f9 and tomasoft/larp 1c7f13e89 by Tom Stefanou), re-implemented here.

use super::bitcode::{Bin, Cast, Module, V, pred};

/// A 64-bit value as its low and high dwords (`i32` values).
pub(super) type Dwords = (V, V);

/// The predicates of the ordering compare `op` (`lt`, `le`, `gt`, `ge`) on dwords: the one the
/// high dwords decide by (strict; signed when `signed`) and the one for the low dwords when the
/// high dwords are equal (unsigned; inclusive for `le` and `ge`). `None` for another `op`.
fn order(op: &str, signed: bool) -> Option<(u8, u8)> {
    let (hi_signed, hi_unsigned, lo) = match op {
        "lt" => (pred::SLT, pred::IULT, pred::IULT),
        "le" => (pred::SLT, pred::IULT, pred::IULE),
        "gt" => (pred::SGT, pred::IUGT, pred::IUGT),
        "ge" => (pred::SGT, pred::IUGT, pred::IUGE),
        _ => return None,
    };
    Some((if signed { hi_signed } else { hi_unsigned }, lo))
}

/// The `v_cmp` compare `op` (`eq`, `ne` or `lg`, `lt`, `le`, `gt`, `ge`) of the 64-bit values `a`
/// and `b`, signed when `signed`, made in block `c` on their dwords: an `i1`. `None` for another
/// `op` (nothing is made then).
pub(super) fn compare(
    m: &mut Module,
    c: usize,
    op: &str,
    signed: bool,
    a: Dwords,
    b: Dwords,
) -> Option<V> {
    let ((alo, ahi), (blo, bhi)) = (a, b);
    if matches!(op, "eq" | "ne" | "lg") {
        // Equal when both dwords are; signedness does not matter.
        let p = if op == "eq" { pred::EQ } else { pred::NE };
        let lo = m.cmp(c, p, alo, blo);
        let hi = m.cmp(c, p, ahi, bhi);
        return Some(m.bin(c, if op == "eq" { Bin::And } else { Bin::Or }, lo, hi));
    }
    let (hi_p, lo_p) = order(op, signed)?;
    let hi = m.cmp(c, hi_p, ahi, bhi);
    let hi_eq = m.cmp(c, pred::EQ, ahi, bhi);
    let lo = m.cmp(c, lo_p, alo, blo);
    let lo = m.bin(c, Bin::And, hi_eq, lo);
    Some(m.bin(c, Bin::Or, hi, lo))
}

/// The low and high dwords of the `i64` value `x`, made in block `c`.
fn split(m: &mut Module, c: usize, x: V) -> Dwords {
    let (i32t, i64t) = (m.int(32), m.int(64));
    let k32 = m.int_const(i64t, 32);
    let lo = m.cast(c, Cast::Trunc, x, i32t);
    let hi = m.bin(c, Bin::LShr, x, k32);
    (lo, m.cast(c, Cast::Trunc, hi, i32t))
}

/// `v_mad_u64_u32`: `a * b + x` (`a`, `b` 32 bits wide, zero-extended; `x` and the sum 64 bits
/// wide), made in block `c`, as its low and high dwords and the carry out of the sum (`r < x`
/// unsigned: an `i1`). With `carry_dwords` that carry is compared on the dwords ([`compare`]),
/// else as one 64-bit compare.
pub(super) fn mad_u64_u32(
    m: &mut Module,
    c: usize,
    a: V,
    b: V,
    x: V,
    carry_dwords: bool,
) -> (V, V, V) {
    let i64t = m.int(64);
    let a = m.cast(c, Cast::ZExt, a, i64t);
    let b = m.cast(c, Cast::ZExt, b, i64t);
    let product = m.bin(c, Bin::Mul, a, b);
    let r = m.bin(c, Bin::Add, product, x);
    // (Without `carry_dwords` in the order the lowering made it before, compare then split, so
    // that its code stays byte for byte as it was.)
    let carry = (!carry_dwords).then(|| m.cmp(c, pred::IULT, r, x));
    let (lo, hi) = split(m, c, r);
    let carry = carry.unwrap_or_else(|| {
        let x = split(m, c, x);
        compare(m, c, "lt", false, (lo, hi), x).expect("an ordering compare")
    });
    (lo, hi, carry)
}

#[cfg(test)]
mod tests {
    //! The dword forms against the 64-bit computation on the CPU: the forms are made in a module
    //! from constants and evaluated there ([`Module::eval_int`]), as the GPU runs them.

    use super::super::bitcode::Module;
    use super::{compare, mad_u64_u32};

    const OPS: [&str; 7] = ["eq", "ne", "lg", "lt", "le", "gt", "ge"];

    /// The plain 64-bit compare.
    fn reference(op: &str, signed: bool, a: u64, b: u64) -> bool {
        let (sa, sb) = (a as i64, b as i64);
        match (op, signed) {
            ("eq", _) => a == b,
            ("ne" | "lg", _) => a != b,
            ("lt", false) => a < b,
            ("le", false) => a <= b,
            ("gt", false) => a > b,
            ("ge", false) => a >= b,
            ("lt", true) => sa < sb,
            ("le", true) => sa <= sb,
            ("gt", true) => sa > sb,
            ("ge", true) => sa >= sb,
            _ => unreachable!(),
        }
    }

    /// The dword form of `op` made from constants and evaluated.
    fn lowered(op: &str, signed: bool, a: u64, b: u64) -> bool {
        let mut m = Module::default();
        let c = m.new_block();
        let mut dwords = |x: u64| (m.i32(x as u32), m.i32((x >> 32) as u32));
        let (a, b) = (dwords(a), dwords(b));
        let r = compare(&mut m, c, op, signed, a, b).expect("a compare");
        match m.eval_int(r) {
            Some(1) => true,
            Some(0) => false,
            other => panic!("{op}: an i1 evaluated to {other:?}"),
        }
    }

    /// `v_mad_u64_u32` made from constants and evaluated: the low and high dwords and the carry.
    fn mad(a: u32, b: u32, x: u64, carry_dwords: bool) -> (u32, u32, bool) {
        let mut m = Module::default();
        let c = m.new_block();
        let i64t = m.int(64);
        let (a, b, x) = (m.i32(a), m.i32(b), m.int_const(i64t, x as i64));
        let (lo, hi, carry) = mad_u64_u32(&mut m, c, a, b, x, carry_dwords);
        let eval = |v| m.eval_int(v).expect("an integer");
        (eval(lo) as u32, eval(hi) as u32, eval(carry) == 1)
    }

    /// Values at the edges: zero, one, the dword boundaries, the sign boundaries of both dwords,
    /// and pairs whose high dwords are equal or whose low dwords are equal.
    fn edges() -> Vec<u64> {
        let words = [
            0u32,
            1,
            2,
            0x7fff_ffff,
            0x8000_0000,
            0x8000_0001,
            0xffff_fffe,
            0xffff_ffff,
        ];
        let mut v: Vec<u64> = words
            .iter()
            .flat_map(|&hi| {
                words
                    .iter()
                    .map(move |&lo| u64::from(hi) << 32 | u64::from(lo))
            })
            .collect();
        v.extend([
            0x1234_5678_9abc_def0,
            0x1234_5678_0000_0000,
            0x0000_0000_1234_5678,
            0x1234_5678_1234_5678,
        ]);
        v
    }

    /// A deterministic stream of 64-bit values (SplitMix64).
    fn random(seed: u64) -> impl Iterator<Item = u64> {
        let mut s = seed;
        std::iter::repeat_with(move || {
            s = s.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = s;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        })
    }

    fn check_compare(a: u64, b: u64) {
        for op in OPS {
            for signed in [false, true] {
                assert_eq!(
                    lowered(op, signed, a, b),
                    reference(op, signed, a, b),
                    "v_cmp_{op}_{} {a:#018x}, {b:#018x}",
                    if signed { "i64" } else { "u64" }
                );
            }
        }
    }

    #[test]
    fn compares_match_64_bit_compares_at_the_edges() {
        let v = edges();
        for &a in &v {
            for &b in &v {
                check_compare(a, b);
            }
        }
    }

    #[test]
    fn compares_match_64_bit_compares_on_random_values() {
        let mut r = random(0x6a78_6573_6877_6f72);
        for _ in 0..2000 {
            let (a, b) = (r.next().unwrap(), r.next().unwrap());
            check_compare(a, b);
            // The same high dword, and the same low dword.
            check_compare(a, b & 0xffff_ffff | a & !0xffff_ffff);
            check_compare(a, b & !0xffff_ffff | a & 0xffff_ffff);
        }
    }

    #[test]
    fn other_ops_make_nothing() {
        let mut m = Module::default();
        let c = m.new_block();
        let z = (m.i32(0), m.i32(0));
        for op in ["f", "t", "class", ""] {
            assert!(compare(&mut m, c, op, false, z, z).is_none(), "{op}");
        }
    }

    fn check_mad(a: u32, b: u32, x: u64) {
        // The sum on 128 bits: its low 64 bits and whether it carried out of them.
        let wide = u128::from(a) * u128::from(b) + u128::from(x);
        let (r, carry) = (wide as u64, wide >> 64 != 0);
        for carry_dwords in [true, false] {
            assert_eq!(
                mad(a, b, x, carry_dwords),
                (r as u32, (r >> 32) as u32, carry),
                "v_mad_u64_u32 {a:#x} * {b:#x} + {x:#018x} (carry on dwords: {carry_dwords})"
            );
        }
    }

    #[test]
    fn mad_matches_the_128_bit_sum_at_the_edges() {
        let words = [
            0u32,
            1,
            2,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_fffe,
            0xffff_ffff,
        ];
        for &a in &words {
            for &b in &words {
                for &x in &edges() {
                    check_mad(a, b, x);
                }
            }
        }
        // A carry out of the low dword only, out of the sum only, and out of both; the largest
        // product with the largest addend; the sum's high dword equal to the addend's.
        check_mad(1, 1, 0x0000_0000_ffff_ffff);
        check_mad(1, 1, 0xffff_ffff_ffff_ffff);
        check_mad(0xffff_ffff, 0xffff_ffff, 0xffff_ffff_ffff_ffff);
        check_mad(0xffff_ffff, 0xffff_ffff, 0x0000_0001_ffff_ffff);
        check_mad(0xffff_ffff, 0xffff_ffff, 0x0000_0002_0000_0000);
        check_mad(2, 3, 0x1234_5678_ffff_fff0);
    }

    #[test]
    fn mad_matches_the_128_bit_sum_on_random_values() {
        let mut r = random(0x6d61_6436_3463_6172);
        for _ in 0..4000 {
            let (ab, x) = (r.next().unwrap(), r.next().unwrap());
            let (a, b) = (ab as u32, (ab >> 32) as u32);
            check_mad(a, b, x);
            // The addend in the second factor's register (as in the case AMD's compiler got
            // wrong): its low dword is the factor.
            check_mad(a, b, x & !0xffff_ffff | u64::from(b));
            // Sums near the top, where the carry is out.
            check_mad(a, b, x | 0xffff_ff00_0000_0000);
        }
    }
}

#[cfg(test)]
mod emitter_tests {
    //! Programs with a 64-bit compare or `v_mad_u64_u32` lowered with the switches off and on
    //! (`lower::DWORDS_HERE`), read back from the container they make: whether it declares 64-bit
    //! integer operations (`SFI0`) and how many `icmp` instructions its code has.

    use crate::native::{
        ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
    };
    use crate::{io, ir, resource, structure};

    const S_ENDPGM: u32 = 0xBF81_0000;
    const VCC_LO: u32 = 106;

    const fn s_mov_b32(sdst: u8, src0: u8) -> u32 {
        0xBE80_0000 | (sdst as u32) << 16 | 0x03 << 8 | src0 as u32
    }

    const fn s_load_dwordx4(dst: u8, base: u8) -> [u32; 2] {
        [
            0x3D << 26 | 0x02 << 18 | (dst as u32) << 6 | (base as u32 >> 1),
            125 << 25,
        ]
    }

    const fn vop1(op: u16, vdst: u8, src0: u16) -> u32 {
        0x7E00_0000 | (vdst as u32) << 17 | (op as u32) << 9 | (src0 as u32 & 0x1FF)
    }

    const fn vop2(op: u8, vdst: u8, vsrc1: u8, src0: u16) -> u32 {
        (op as u32) << 25 | (vdst as u32) << 17 | (vsrc1 as u32) << 9 | (src0 as u32 & 0x1FF)
    }

    /// A VOPC compare of `src0` and the VGPR `vsrc1` into VCC.
    const fn vopc(op: u16, src0: u16, vsrc1: u8) -> u32 {
        0x7C00_0000 | (op as u32) << 17 | (vsrc1 as u32) << 9 | (src0 as u32 & 0x1FF)
    }

    /// `v_mad_u64_u32 v[vdst:vdst+1], vcc_lo, src0, src1, src2` (VOP3B).
    const fn v_mad_u64_u32(vdst: u8, src0: u16, src1: u16, src2: u16) -> [u32; 2] {
        [
            0xD400_0000 | 0x176 << 16 | VCC_LO << 8 | vdst as u32,
            (src2 as u32) << 18 | (src1 as u32) << 9 | src0 as u32,
        ]
    }

    const fn buffer_store_dword(vdata: u8, srsrc: u8) -> [u32; 2] {
        [
            0x38 << 26 | 0x1C << 18,
            0x80 << 24 | ((srsrc as u32 >> 2) & 0x1F) << 16 | (vdata as u32) << 8,
        ]
    }

    /// A compute program: root constants s0..s3 to v1..v4, `body`, then VCC as 0 or 1 in v0
    /// (`v_cndmask_b32`), stored to the UAV at s[8:11]; lowered with the switches `dwords`
    /// ([`super::super::lower::mad64_carry_dwords`], [`super::super::lower::i64_compare_dwords`]).
    fn lowered(body: &[u32], dwords: (bool, bool)) -> Vec<u8> {
        let mut words = vec![s_mov_b32(5, 0x80)];
        words.extend_from_slice(&s_load_dwordx4(8, 4));
        for i in 0..4u8 {
            words.push(vop1(0x001, i + 1, u16::from(i)));
        }
        words.extend_from_slice(body);
        words.push(vop1(0x001, 9, 129));
        words.push(vop2(0x01, 0, 9, 128));
        words.extend_from_slice(&buffer_store_dword(0, 8));
        words.push(S_ENDPGM);
        let native = NativeProgram {
            stage: HwStage::Cs,
            wave64: false,
            vgprs: 12,
            layout: vec![
                RootParam {
                    root: RootType::Constants,
                    table_offset_dwords: 0,
                    sgprs: 4,
                    base_register: 0,
                    user_data: 0,
                    slot: 0,
                },
                RootParam {
                    root: RootType::Table,
                    table_offset_dwords: 0,
                    sgprs: 1,
                    base_register: 0,
                    user_data: 4,
                    slot: 1,
                },
            ],
            used: vec![UsedResource {
                kind: ResourceType::Uav,
                root: RootType::Table,
                table_offset_dwords: 0,
                lower_bound: 0,
                stride: 0,
                dwords: 4,
                user_data: 4,
                slot: 1,
            }],
            io: StageIo::Cs(ComputeIo {
                rsrc2: 5 << 1,
                threads: [1, 1, 1],
            }),
            code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
        };
        let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
        let st = structure::structure(&p).expect("structure");
        let res =
            resource::track(&p, &native.layout, native.stage, Some(&st)).expect("resource::track");
        let stage_io = io::raise(&p, &native).expect("io::raise");
        let before = super::super::lower::DWORDS_HERE.replace(Some(dwords));
        let lowered = super::super::lower::lower(&super::super::lower::Parts {
            native: &native,
            p: &p,
            st: &st,
            io: &stage_io,
            res: &res,
            inputs: Vec::new(),
            outputs: Vec::new(),
            prims: Vec::new(),
            mesh_stride: 0,
        });
        super::super::lower::DWORDS_HERE.set(before);
        lowered.expect("lower").dxil
    }

    /// What a container says: whether its `SFI0` part declares 64-bit integer operations
    /// (`Int64Ops`, 0x8000), and the number of `icmp`s in its code.
    #[derive(Debug)]
    struct Read {
        int64: bool,
        icmps: usize,
    }

    /// The bits of a bitcode stream, read from its start.
    struct Bits<'a> {
        data: &'a [u8],
        pos: usize,
    }

    impl Bits<'_> {
        fn fixed(&mut self, n: usize) -> u64 {
            let mut v = 0;
            for i in 0..n {
                v |= u64::from(self.data[(self.pos + i) / 8] >> ((self.pos + i) % 8) & 1) << i;
            }
            self.pos += n;
            v
        }

        fn vbr(&mut self, w: usize) -> u64 {
            let (mut v, mut shift) = (0, 0);
            loop {
                let chunk = self.fixed(w);
                v |= (chunk & ((1 << (w - 1)) - 1)) << shift;
                if chunk >> (w - 1) == 0 {
                    return v;
                }
                shift += w - 1;
            }
        }

        fn align32(&mut self) {
            self.pos = self.pos.div_ceil(32) * 32;
        }
    }

    /// Reads the `SFI0` part of the container `dxil` and the unabbreviated records of its bitcode
    /// (as `emit::bitcode` writes it): integer compares (`CMP2` with an integer predicate in a
    /// function block).
    fn read(dxil: &[u8]) -> Read {
        let sfi0 = dxil
            .windows(4)
            .position(|w| w == b"SFI0")
            .expect("SFI0 part")
            + 8;
        let features = u32::from_le_bytes(dxil[sfi0..sfi0 + 4].try_into().unwrap());
        let start = dxil
            .windows(4)
            .position(|w| w == b"BC\xc0\xde")
            .expect("BC magic in DXIL");
        let mut b = Bits {
            data: &dxil[start + 4..],
            pos: 0,
        };
        let mut stack = Vec::<(u64, usize)>::new();
        let mut out = Read {
            int64: features & 0x8000 != 0,
            icmps: 0,
        };
        while b.pos + 2 <= b.data.len() * 8 {
            match b.fixed(stack.last().map_or(2, |s| s.1)) {
                0 => {
                    b.align32();
                    if stack.pop().is_none() {
                        break;
                    }
                }
                1 => {
                    let id = b.vbr(8);
                    let w = b.vbr(4) as usize;
                    b.align32();
                    b.fixed(32);
                    stack.push((id, w));
                }
                3 => {
                    let code = b.vbr(6);
                    let n = b.vbr(6) as usize;
                    let ops: Vec<u64> = (0..n).map(|_| b.vbr(6)).collect();
                    let in_function = stack.last().is_some_and(|s| s.0 == 12);
                    if in_function
                        && code == 28
                        && ops.last().is_some_and(|p| (32..=41).contains(p))
                    {
                        out.icmps += 1;
                    }
                }
                _ => break,
            }
        }
        out
    }

    /// `v_cmp_lt_u64 vcc, v[1:2], v[3:4]`.
    const CMP_LT_U64: u32 = vopc(0x0e1, 256 + 1, 3);

    /// `v_cmp_gt_i64 vcc, -1, v[3:4]` (an inline constant, sign-extended).
    const CMP_GT_I64: u32 = vopc(0x0a4, 193, 3);

    #[test]
    fn compares_on_dwords_need_no_64_bit_integers() {
        for (body, extra) in [(CMP_LT_U64, 2), (CMP_GT_I64, 2)] {
            let off = read(&lowered(&[body], (false, false)));
            let on = read(&lowered(&[body], (false, true)));
            assert!(off.int64 && !on.int64, "off: {off:?}, on: {on:?}");
            // The high dwords' order and equality and the low dwords' order, for one compare.
            assert_eq!(on.icmps, off.icmps + extra, "off: {off:?}, on: {on:?}");
            // The other switch leaves a compare alone.
            assert_eq!(
                lowered(&[body], (true, false)),
                lowered(&[body], (false, false))
            );
        }
    }

    #[test]
    fn mad_carry_on_dwords_takes_three_compares_for_one() {
        let body = v_mad_u64_u32(5, 256 + 1, 256 + 2, 256 + 3);
        let off = read(&lowered(&body, (false, false)));
        let on = read(&lowered(&body, (true, false)));
        // The sum stays 64 bits wide; only its carry is compared on the dwords.
        assert!(off.int64 && on.int64, "off: {off:?}, on: {on:?}");
        assert_eq!(on.icmps, off.icmps + 2, "off: {off:?}, on: {on:?}");
        assert_eq!(
            lowered(&body, (false, true)),
            lowered(&body, (false, false))
        );
    }
}
