//! BCPack's lanes on AVX2: the schedule of [`super::lanes`], with the
//! lanes' flags held as bit masks (bit `j` for lane `j`). Rounds in which no
//! lane can reach the end of its fragment skip the phase checks, each
//! round's input bytes reach the lanes that asked with one shuffle, and the
//! symbols reach the records with one blend. A model's decode tables sit
//! together ([`Model`]). The result and every record byte are the scalar
//! lanes' (the tests in `super::tests` compare them on every layout);
//! `VICITY_BCPACK_AVX2=0` runs the scalar lanes.
//!
//! Ported from DropItLikeItsHot (`crates/larp-formats/src/bcpack/avx2.rs`,
//! its e4d8ad75c), which ported readmet3xt-lab/foxhound 2262afb by Texbirds
//! (`lanes_slice_avx2`, `ModelTable`, `decode_symbol_model`); GPL-3.0.
//! Written again for ViCity's lanes.

use super::{BUCKETS, Error, LOW, MODELS, ROUND_BYTES, Tables};
use std::arch::x86_64::*;
use std::sync::OnceLock;

/// A bucket's rANS terms. Bucket 0 (symbol 0, slots 1 .. f[0] - 1) is kept
/// as start 1, frequency f[0] - 1, first symbol 0 and reciprocal 0, so it
/// decodes like the others.
#[derive(Clone, Copy, Default)]
#[repr(C, align(16))]
struct Bucket {
    start: u16,
    freq: u16,
    first: u16,
    recip: u64,
}

/// One model's decode tables in one place.
#[derive(Clone, Copy)]
pub(super) struct Model {
    /// Per 256-slot window, the bucket of its first slot; bit 7 set when a
    /// later bucket starts inside the window.
    window: [u8; 256],
    buckets: [Bucket; BUCKETS],
    /// As [`Tables`]' `start`: 65536 past the model's last bucket.
    start: [u32; BUCKETS + 1],
}

/// Every model's tables, from the parsed frequencies and bucket starts.
pub(super) fn models(
    freq: &[[u32; BUCKETS]; MODELS],
    start: &[[u32; BUCKETS + 1]; MODELS],
) -> Box<[Model; MODELS]> {
    let empty = Model {
        window: [0; 256],
        buckets: [Bucket::default(); BUCKETS],
        start: [0; BUCKETS + 1],
    };
    let mut models = vec![empty; MODELS];
    for (m, model) in models.iter_mut().enumerate() {
        for b in 0..m / 16 + 2 {
            // Frequencies and starts below 2^16 (`Tables::parse_with`).
            model.buckets[b] = if b == 0 {
                Bucket {
                    start: 1,
                    freq: (freq[m][0] - 1) as u16,
                    ..Default::default()
                }
            } else {
                Bucket {
                    start: start[m][b] as u16,
                    freq: freq[m][b] as u16,
                    first: 1 << (b - 1),
                    recip: (1u64 << 32).div_ceil(u64::from(freq[m][b])),
                }
            };
        }
        model.start = start[m];
        for (window, w) in model.window.iter_mut().enumerate() {
            let first = (window as u32) << 8;
            let b = start[m][1..].iter().filter(|&&s| s <= first).count();
            let crossed = start[m][b + 1] <= first + 255;
            *w = b as u8 | if crossed { 0x80 } else { 0 };
        }
    }
    match models.into_boxed_slice().try_into() {
        Ok(models) => models,
        Err(_) => unreachable!("MODELS models were made"),
    }
}

/// One symbol of `model` from state `x`: the symbol and the next state, as
/// [`super::Lane::step`] decodes them.
#[inline(always)]
fn symbol(model: &Model, x: u32) -> (u8, u32) {
    let slot = x & 0xffff;
    let w = model.window[(slot >> 8) as usize];
    let mut b = usize::from(w & 0x7f);
    if w & 0x80 != 0 {
        while model.start[b + 1] <= slot {
            b += 1;
        }
    }
    let k = &model.buckets[b];
    let offset = slot.wrapping_sub(u32::from(k.start));
    let q = ((u64::from(offset) * k.recip) >> 32) as u32;
    // (x >> 16) * f + (offset - q * f), with one multiply.
    let next = (x >> 16)
        .wrapping_sub(q)
        .wrapping_mul(u32::from(k.freq))
        .wrapping_add(offset);
    ((u32::from(k.first) + q) as u8, next)
}

/// Whether [`super::decode`] runs these lanes: where the CPU has AVX2,
/// unless `VICITY_BCPACK_AVX2=0`. Read once.
pub(super) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::is_x86_feature_detected!("avx2")
            && std::env::var_os("VICITY_BCPACK_AVX2").is_none_or(|v| v != "0")
    })
}

/// [`super::lanes`] with the whole input at hand, for the three layouts
/// (12 lanes x 1, 12 x 2, 16 x 2).
///
/// # Safety
///
/// The CPU must have AVX2 ([`on`] or `is_x86_feature_detected!`).
pub(super) unsafe fn lanes(
    t: &Tables,
    widths: &[u8],
    per: usize,
    blocks: usize,
    src: &[u8],
    records: &mut [u8],
) -> Result<(), Error> {
    // SAFETY: `run` needs nothing but AVX2, which the caller vouches for.
    unsafe {
        match (widths.len(), per) {
            (12, 1) => run::<12, 1>(t, widths, blocks, src, records),
            (12, 2) => run::<12, 2>(t, widths, blocks, src, records),
            (16, 2) => run::<16, 2>(t, widths, blocks, src, records),
            _ => unreachable!("no BCPack layout has {} lanes x {per}", widths.len()),
        }
    }
}

/// Per 8-bit mask, the shuffle that hands the round's bytes out in lane
/// order: set bit `j` gets the byte numbered by the set bits below it, a
/// clear bit 0x80 (zero).
const SCATTER: [[u8; 8]; 256] = {
    let mut table = [[0x80u8; 8]; 256];
    let mut m = 0;
    while m < 256 {
        let (mut n, mut j) = (0, 0);
        while j < 8 {
            if m >> j & 1 != 0 {
                table[m][j] = n;
                n += 1;
            }
            j += 1;
        }
        m += 1;
    }
    table
};

/// `FIRST[k][m]`: the lowest `k` set bits of `m`.
const FIRST: [[u8; 256]; ROUND_BYTES + 1] = {
    let mut table = [[0u8; 256]; ROUND_BYTES + 1];
    let mut k = 0;
    while k <= ROUND_BYTES {
        let mut m = 0;
        while m < 256 {
            let (mut rest, mut keep, mut n) = (m as u8, 0u8, 0);
            while n < k && rest != 0 {
                let low = rest & rest.wrapping_neg();
                keep |= low;
                rest ^= low;
                n += 1;
            }
            table[k][m] = keep;
            m += 1;
        }
        k += 1;
    }
    table
};

/// A 16-bit lane mask as 16 bytes, 0xff where the bit is set.
#[target_feature(enable = "avx2")]
#[inline]
fn byte_mask(m: u32) -> __m128i {
    let spread = _mm_shuffle_epi8(
        _mm_cvtsi32_si128(m as i32),
        _mm_setr_epi8(0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1),
    );
    let bits = _mm_set1_epi64x(0x8040_2010_0804_0201_u64 as i64);
    _mm_cmpeq_epi8(_mm_and_si128(spread, bits), bits)
}

#[target_feature(enable = "avx2")]
#[inline]
fn load16(v: &[u8; 16]) -> __m128i {
    // SAFETY: reads the 16 bytes of `v`; an unaligned load has no alignment need.
    unsafe { _mm_loadu_si128(v.as_ptr().cast()) }
}

#[target_feature(enable = "avx2")]
#[inline]
fn store16(v: &mut [u8; 16], x: __m128i) {
    // SAFETY: writes the 16 bytes of `v`; an unaligned store has no alignment need.
    unsafe { _mm_storeu_si128(v.as_mut_ptr().cast(), x) }
}

/// The lanes for `N` lanes of `PER` symbols a block: [`super::lanes`] step
/// for step, with `src` read from the front.
#[target_feature(enable = "avx2")]
fn run<const N: usize, const PER: usize>(
    t: &Tables,
    widths: &[u8],
    blocks: usize,
    src: &[u8],
    records: &mut [u8],
) -> Result<(), Error> {
    assert!(N <= 16 && widths.len() == N && records.len() >= blocks * N * PER);
    let stride = N * PER;
    let full = (1u32 << N) - 1;
    // Per lane, as in `super::Lane` (`out` and `latch` without their flags).
    let mut x = [0u32; 16];
    let mut left = [0u32; 16];
    let mut latch = [0u8; 16];
    let mut out = [0u8; 16];
    let mut phase = [0u8; 16];
    let mut model = [&t.models[0]; 16];
    // `Lane`'s flags as masks: `long`, `reset`, `need`, a latched byte, a
    // symbol held in `out`, `stalled`. `fast`: in a payload with more than
    // one byte to read.
    let (mut long, mut reset, mut need, mut latched) = (0u32, 0u32, full, 0u32);
    let (mut held, mut stalled, mut fast) = (0u32, 0u32, 0u32);
    // Rounds left in which no lane can come to its fragment's end.
    let mut safe = 0u32;
    let (mut read, mut pos, mut done, mut idle) = (0, 0, 0u32, 0);
    while pos < blocks * PER {
        let active = full & !stalled;
        if fast == full && safe == 0 {
            // A lane reads at most one payload byte a round: with at least
            // `min` to read in each, `min - 1` rounds leave each one or more,
            // so no lane can end its fragment in them.
            safe = left[..N]
                .iter()
                .copied()
                .min()
                .unwrap_or(0)
                .saturating_sub(1);
        }
        if fast == full && safe > 0 {
            // Every lane is in a payload, `left` stays above 0 and `need` is
            // "no byte latched" (`Lane::step`, phase 3, without the end).
            let (mut lanes, mut refilled) = (active, 0);
            while lanes != 0 {
                let j = lanes.trailing_zeros() as usize;
                lanes &= lanes - 1;
                let bit = 1 << j;
                let mut v = x[j];
                if v < LOW && latched & bit != 0 {
                    left[j] -= 1;
                    v = v << 8 | u32::from(latch[j]);
                    refilled |= bit;
                }
                if v > LOW {
                    (out[j], v) = symbol(model[j], v);
                    held |= bit;
                }
                x[j] = v;
            }
            latched &= !refilled;
            need = (need & !active) | (active & !latched);
            safe -= 1;
            if safe == 0 {
                for j in 0..N {
                    if left[j] <= 1 {
                        fast &= !(1 << j);
                    }
                }
            }
        } else {
            safe = 0;
            let mut lanes = active;
            while lanes != 0 {
                let j = lanes.trailing_zeros() as usize;
                lanes &= lanes - 1;
                let bit = 1 << j;
                if phase[j] != 3 {
                    if latched & bit != 0 {
                        let b = latch[j];
                        latched &= !bit;
                        need |= bit;
                        match phase[j] {
                            0 => {
                                // The top two bits shrink the alphabet; width >= 3.
                                let group = widths[j] - (b >> 6);
                                model[j] = &t.models[usize::from(group * 16 + (b & 15))];
                                reset = reset & !bit | u32::from(b & 0x10 != 0) << j;
                                long = long & !bit | u32::from(b & 0x20 != 0) << j;
                                left[j] = 0;
                                phase[j] = 1;
                            }
                            1 if long & bit != 0 => {
                                left[j] = b.into();
                                phase[j] = 2;
                            }
                            1 => {
                                left[j] = u32::from(b) + 1;
                                phase[j] = 3;
                            }
                            _ => {
                                left[j] = (u32::from(b) << 8 | left[j]) + 257;
                                phase[j] = 3;
                            }
                        }
                        fast = fast & !bit | u32::from(phase[j] == 3 && left[j] > 1) << j;
                    }
                    continue;
                }
                let mut v = x[j];
                if v < LOW && latched & bit != 0 {
                    left[j] = left[j].wrapping_sub(1);
                    v = v << 8 | u32::from(latch[j]);
                    latched &= !bit;
                }
                need = need & !bit | u32::from(left[j] != 0 && latched & bit == 0) << j;
                if v > LOW {
                    (out[j], x[j]) = symbol(model[j], v);
                    held |= bit;
                } else if left[j] != 0 {
                    x[j] = v;
                } else {
                    // The fragment ends; a byte read in this step does not reach the carried state.
                    phase[j] = 0;
                    need = need & !bit | u32::from(latched & bit == 0) << j;
                    if reset & bit != 0 {
                        x[j] = 0;
                    }
                }
                fast = fast & !bit | u32::from(phase[j] == 3 && left[j] > 1) << j;
            }
        }

        // Input: the lanes that ask, in lane order, take up to 8 bytes.
        let waiting = held & done;
        let want = need & !waiting;
        let avail = src.len() - read;
        let taken = if want == 0 || avail == 0 {
            0
        } else if avail >= ROUND_BYTES {
            let lo = want & 0xff;
            let hi = FIRST[ROUND_BYTES - lo.count_ones() as usize][(want >> 8 & 0xff) as usize];
            let bytes = u64::from_le_bytes(src[read..read + ROUND_BYTES].try_into().unwrap());
            // Lanes 8-15 take the bytes after those of lanes 0-7.
            let after = bytes.checked_shr(8 * lo.count_ones()).unwrap_or(0);
            let shuffle = |m: usize| _mm_cvtsi64_si128(i64::from_le_bytes(SCATTER[m]));
            let low = _mm_shuffle_epi8(_mm_cvtsi64_si128(bytes as i64), shuffle(lo as usize));
            let high = _mm_shuffle_epi8(_mm_cvtsi64_si128(after as i64), shuffle(usize::from(hi)));
            let taken = lo | u32::from(hi) << 8;
            let bytes = _mm_unpacklo_epi64(low, high);
            let merged = _mm_blendv_epi8(load16(&latch), bytes, byte_mask(taken));
            store16(&mut latch, merged);
            taken
        } else {
            // The end of the input: one byte at a time.
            let (mut rest, mut taken) = (want, 0);
            for &b in &src[read..read + avail.min(want.count_ones() as usize)] {
                let j = rest.trailing_zeros() as usize;
                rest &= rest - 1;
                latch[j] = b;
                taken |= 1 << j;
            }
            taken
        };
        read += taken.count_ones() as usize;
        latched |= taken;
        stalled = waiting
            | if taken.count_ones() as usize == ROUND_BYTES {
                want & !taken
            } else {
                0
            };

        // Output: the lanes not stalled hand over their symbols.
        let emit = held & !stalled;
        if emit != 0 {
            let at = pos / PER * stride;
            let sub = pos % PER;
            let symbols = load16(&out);
            if PER == 1 && at + 16 <= records.len() {
                // Bytes past lane N - 1 (the next record's) are written back as they were.
                let dst: &mut [u8; 16] = (&mut records[at..at + 16]).try_into().unwrap();
                let merged = _mm_blendv_epi8(load16(dst), symbols, byte_mask(emit));
                store16(dst, merged);
            } else if PER == 2 && at + 32 <= records.len() {
                // Lane j's symbol goes to byte 2 j + sub.
                let dst: &mut [u8; 32] = (&mut records[at..at + 32]).try_into().unwrap();
                let shift = _mm_cvtsi32_si128(8 * sub as i32);
                let symbols = _mm256_sll_epi16(_mm256_cvtepu8_epi16(symbols), shift);
                let mask = _mm256_sll_epi16(_mm256_cvtepu8_epi16(byte_mask(emit)), shift);
                // SAFETY: reads and writes the 32 bytes of `dst`, unaligned.
                unsafe {
                    let old = _mm256_loadu_si256(dst.as_ptr().cast());
                    _mm256_storeu_si256(
                        dst.as_mut_ptr().cast(),
                        _mm256_blendv_epi8(old, symbols, mask),
                    );
                }
            } else {
                let mut rest = emit;
                while rest != 0 {
                    let j = rest.trailing_zeros() as usize;
                    rest &= rest - 1;
                    records[at + j * PER + sub] = out[j];
                }
            }
            held &= !emit;
            done |= emit;
        }
        let mut moved = emit != 0;
        if done == full {
            pos += 1;
            done = 0;
            moved = true;
        }
        // Nothing read and nothing delivered for a few rounds: no lane can go on.
        idle = if taken != 0 || moved { 0 } else { idle + 1 };
        if idle > 3 {
            return Err(Error("the stream ends early or is corrupt"));
        }
    }
    Ok(())
}
