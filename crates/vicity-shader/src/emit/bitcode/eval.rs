//! For tests: the value of an integer expression made in a [`Module`] from constants, computed as
//! the instructions say, so that a lowered form can be checked against a plain computation on the
//! CPU.

use super::{Bin, Cast, Const, Module, Op, TypeDef, V, pred};

impl Module {
    /// The value of `v`, an integer constant or an integer instruction (`Bin`, `Cast`, `Cmp`,
    /// `Select`) of such values, as its type's bits zero-extended to 64 (an `i1` is 0 or 1).
    /// `None` for anything else (floats, calls, divisions, ...).
    pub(crate) fn eval_int(&self, v: V) -> Option<u64> {
        let bits = self.eval_bits(v)?;
        let x = match v {
            V::Const(i) => match self.consts[i as usize].1 {
                Const::Int(x) => x as u64,
                _ => return None,
            },
            V::Inst(i) => match self.insts[i as usize].op {
                Op::Bin(op, a, b) => {
                    let (a, b) = (self.eval_int(a)?, self.eval_int(b)?);
                    let n = u32::try_from(b).ok().filter(|&n| n < bits);
                    match op {
                        Bin::Add => a.wrapping_add(b),
                        Bin::Sub => a.wrapping_sub(b),
                        Bin::Mul => a.wrapping_mul(b),
                        Bin::And => a & b,
                        Bin::Or => a | b,
                        Bin::Xor => a ^ b,
                        Bin::Shl => a << n?,
                        Bin::LShr => a >> n?,
                        Bin::AShr => (signed(a, bits) >> n?) as u64,
                        _ => return None,
                    }
                }
                Op::Cast(op, x) => {
                    let from = self.eval_bits(x)?;
                    let x = self.eval_int(x)?;
                    match op {
                        Cast::Trunc | Cast::ZExt => x,
                        Cast::SExt => signed(x, from) as u64,
                        _ => return None,
                    }
                }
                Op::Cmp(p, a, b) => {
                    let w = self.eval_bits(a)?;
                    let (a, b) = (self.eval_int(a)?, self.eval_int(b)?);
                    let (sa, sb) = (signed(a, w), signed(b, w));
                    u64::from(match p {
                        pred::EQ => a == b,
                        pred::NE => a != b,
                        pred::IUGT => a > b,
                        pred::IUGE => a >= b,
                        pred::IULT => a < b,
                        pred::IULE => a <= b,
                        pred::SGT => sa > sb,
                        pred::SGE => sa >= sb,
                        pred::SLT => sa < sb,
                        pred::SLE => sa <= sb,
                        _ => return None,
                    })
                }
                Op::Select(c, t, f) => self.eval_int(if self.eval_int(c)? != 0 { t } else { f })?,
                _ => return None,
            },
            _ => return None,
        };
        Some(if bits >= 64 { x } else { x & ((1 << bits) - 1) })
    }

    /// The width of `v`'s integer type; `None` for another type.
    fn eval_bits(&self, v: V) -> Option<u32> {
        match self.types[self.type_of(v).0 as usize] {
            TypeDef::Int(bits) if (1..=64).contains(&bits) => Some(bits),
            _ => None,
        }
    }
}

/// `x`, the bits of a `bits`-wide integer, as a signed number.
fn signed(x: u64, bits: u32) -> i64 {
    let k = 64 - bits;
    ((x << k) as i64) >> k
}

#[cfg(test)]
mod tests {
    use super::super::{Bin, Cast, Module, pred};

    #[test]
    fn evaluates_widths_and_signs() {
        let mut m = Module::default();
        let c = m.new_block();
        let (i32t, i64t) = (m.int(32), m.int(64));
        let (a, b) = (m.i32(0xffff_fffe), m.i32(3));
        let sum = m.bin(c, Bin::Add, a, b);
        assert_eq!(m.eval_int(sum), Some(1));
        let lt = m.cmp(c, pred::SLT, a, b);
        assert_eq!(m.eval_int(lt), Some(1));
        let ult = m.cmp(c, pred::IULT, a, b);
        assert_eq!(m.eval_int(ult), Some(0));
        let wide = m.cast(c, Cast::SExt, a, i64t);
        assert_eq!(m.eval_int(wide), Some(u64::MAX - 1));
        let zext = m.cast(c, Cast::ZExt, a, i64t);
        assert_eq!(m.eval_int(zext), Some(0xffff_fffe));
        let k = m.int_const(i64t, 36);
        let hi = m.bin(c, Bin::LShr, wide, k);
        let hi = m.cast(c, Cast::Trunc, hi, i32t);
        assert_eq!(m.eval_int(hi), Some(0x0fff_ffff));
        let t = m.bool(true);
        assert_eq!(m.eval_int(t), Some(1));
        let f = m.f32(0);
        assert_eq!(m.eval_int(f), None);
    }
}
