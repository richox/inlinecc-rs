// MIT License
//
// Copyright (c) 2026 Zhang Li <richox@apache.org>
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

//! Platform-dependent bits: variadic call layout, `long double`
//! representation, and dynamic-symbol handles. Everything the rest of the
//! compiler needs to know about the host lives behind this interface.

#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
#[path = "darwin_aarch64.rs"]
mod platform;

#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
#[path = "linux_aarch64.rs"]
mod platform;

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
#[path = "x86_64.rs"]
mod platform;

#[cfg(not(any(
    all(target_arch = "aarch64", target_os = "macos"),
    all(target_arch = "aarch64", target_os = "linux"),
    all(target_arch = "x86_64", target_os = "linux"),
)))]
compile_error!("unsupported target: only aarch64 macOS/Linux and x86_64 Linux");

pub use platform::*;

/// How a struct/union travels across a call boundary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ArgClass {
    /// Packed little-endian into `words` general-purpose 8-byte slots.
    Direct { words: usize },
    /// Homogeneous float aggregate: `n` values of `f64` (or f32) width,
    /// one floating-point register each.
    Hfa { n: usize, f64: bool },
    /// By hidden pointer: the caller copies in, or provides the slot a
    /// return writes through.
    Indirect,
}

/// Classify an aggregate of `size` bytes; `hfa` is `(count, is_f64)` when
/// the aggregate is a homogeneous float aggregate (see `types`).
pub fn classify(size: u64, hfa: Option<(usize, bool)>) -> ArgClass {
    platform::classify(size, hfa)
}

// Shared across targets; the one not selected by `mod platform` is dead
// on that target.
#[allow(dead_code)]
/// Encode a `double` as x87 80-bit `long double` (10 significant bytes,
/// stored in a 16-byte slot; the trailing 6 bytes are padding).
pub(crate) fn encode_f80(bits: u64) -> [u8; 16] {
    let sign = (bits >> 63) & 1;
    let exp = (bits >> 52) & 0x7ff;
    let frac = bits & 0x000f_ffff_ffff_ffff;
    let (word, mant): (u16, u64) = if exp == 0x7ff {
        // inf / NaN — keep the payload, set the integer bit.
        let mut m = 0x8000_0000_0000_0000u64 | (frac << 11);
        if frac != 0 {
            m |= 0x4000_0000_0000_0000; // quiet NaN
        }
        (((sign << 15) | 0x7fff) as u16, m)
    } else if exp == 0 {
        if frac == 0 {
            ((sign << 15) as u16, 0)
        } else {
            // Subnormal double: normalize into the 80-bit format.
            let mut f = frac;
            let mut e = 16383u64 - 1022;
            while f & (1 << 52) == 0 {
                f <<= 1;
                e -= 1;
            }
            f &= 0x000f_ffff_ffff_ffff;
            (((sign << 15) as u16 | e as u16), (1 << 63) | (f << 11))
        }
    } else {
        let e = exp as i64 - 1023 + 16383;
        (
            (((sign as i64) << 15) | e) as u16,
            0x8000_0000_0000_0000 | (frac << 11),
        )
    };
    let mut out = [0u8; 16];
    // x87 extended in memory is little-endian: significand first, then
    // the sign/exponent word — bytes 8-9, not 0-1.
    out[0..8].copy_from_slice(&mant.to_le_bytes());
    out[8..10].copy_from_slice(&word.to_le_bytes());
    out
}

/// Decode an x87 80-bit `long double` (10 significant bytes) to `double`.
#[allow(dead_code)]
pub(crate) fn decode_f80(bytes: &[u8]) -> f64 {
    // Little-endian x87 layout: significand in bytes 0-7, sign/exponent
    // in bytes 8-9.
    let mut m = [0u8; 8];
    m.copy_from_slice(&bytes[0..8]);
    let mant = u64::from_le_bytes(m);
    let mut w = [0u8; 2];
    w.copy_from_slice(&bytes[8..10]);
    let word = u16::from_le_bytes(w) as u64;
    let sign = (word >> 15) & 1;
    let exp = word & 0x7fff;
    if exp == 0 {
        return if mant == 0 {
            f64::from_bits(sign << 63)
        } else {
            // Subnormal 80-bit: normalize to a double subnormal/normal.
            let mut f = mant;
            let mut e = -16383 + 1023 + 1;
            while f & (1 << 63) == 0 {
                f <<= 1;
                e -= 1;
            }
            f &= 0x7fff_ffff_ffff_ffff;
            pack_double(sign, e, f >> 11)
        };
    }
    if exp == 0x7fff {
        let frac = mant & 0x7fff_ffff_ffff_ffff;
        return f64::from_bits(
            (sign << 63) | (0x7ff << 52) | if mant & (1 << 63) != 0 { frac >> 11 } else { 0 },
        );
    }
    let e = exp as i64 - 16383 + 1023;
    let frac = (mant & 0x7fff_ffff_ffff_ffff) >> 11;
    pack_double(sign, e, frac)
}

/// Encode a `double` as IEEE binary128 `long double`.
#[allow(dead_code)]
pub(crate) fn encode_f128(bits: u64) -> [u8; 16] {
    let sign = (bits >> 63) & 1;
    let exp = (bits >> 52) & 0x7ff;
    let frac = bits & 0x000f_ffff_ffff_ffff;
    let (e128, f128): (u32, u128) = if exp == 0x7ff {
        let mut f = (frac as u128) << 60;
        if frac != 0 {
            f |= 1u128 << 111; // quiet NaN
        }
        (0x7fff, f)
    } else if exp == 0 {
        if frac == 0 {
            (0, 0)
        } else {
            let mut f = frac;
            let mut e = 0u32;
            while f & (1 << 52) == 0 {
                f <<= 1;
                e = e.wrapping_sub(1);
            }
            f &= 0x000f_ffff_ffff_ffff;
            (e, (f as u128) << 60)
        }
    } else {
        (
            (exp as i64 - 1023 + 16383) as u32,
            (frac as u128) << 60,
        )
    };
    let v: u128 = ((sign as u128) << 127) | ((e128 as u128) << 112) | f128;
    let mut out = [0u8; 16];
    out.copy_from_slice(&v.to_le_bytes());
    out
}

/// Decode IEEE binary128 `long double` to `double`.
#[allow(dead_code)]
pub(crate) fn decode_f128(bytes: &[u8]) -> f64 {
    let mut b = [0u8; 16];
    b.copy_from_slice(&bytes[0..16]);
    let v = u128::from_le_bytes(b);
    let sign = ((v >> 127) & 1) as u64;
    let exp = ((v >> 112) & 0x7fff) as u64;
    let frac = v & 0x0000_ffff_ffff_ffff_ffff_ffff_ffff_ffff;
    if exp == 0 {
        return if frac == 0 {
            f64::from_bits(sign << 63)
        } else {
            let mut f = frac;
            let mut e = -16383 + 1023 + 1;
            while f & (1u128 << 111) == 0 {
                f <<= 1;
                e -= 1;
            }
            f &= (1u128 << 111) - 1;
            pack_double(sign, e, (f >> 60) as u64)
        };
    }
    if exp == 0x7fff {
        let quiet = (frac >> 110) & 1 != 0 || frac == 0;
        let f = if quiet {
            0x0008_0000_0000_0000 | ((frac >> 60) & 0x000f_ffff_ffff_ffff) as u64
        } else {
            ((frac >> 60) as u64) & 0x000f_ffff_ffff_ffff
        };
        return f64::from_bits((sign << 63) | (0x7ff << 52) | (f & 0x000f_ffff_ffff_ffff));
    }
    let e = exp as i64 - 16383 + 1023;
    pack_double(sign, e, (frac >> 60) as u64)
}

/// Assemble a double from sign / biased-ish exponent (1023-centered) /
/// 52-bit fraction, saturating to infinity on overflow.
fn pack_double(sign: u64, e: i64, frac: u64) -> f64 {
    if e >= 0x7ff {
        return f64::from_bits((sign << 63) | (0x7ff << 52));
    }
    if e <= 0 {
        // Subnormal or zero — truncate to zero for simplicity; long double
        // subnormals do not occur in folded constants.
        return f64::from_bits(sign << 63);
    }
    f64::from_bits((sign << 63) | ((e as u64) << 52) | (frac & 0x000f_ffff_ffff_ffff))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f80_layout_is_significand_first() {
        // x87 extended in memory: significand in bytes 0-7 (little-endian,
        // with the explicit integer bit), sign/exponent in bytes 8-9.
        let b = encode_f80(1.0f64.to_bits());
        assert_eq!(&b[0..8], &[0, 0, 0, 0, 0, 0, 0, 0x80]);
        assert_eq!(&b[8..10], &[0xff, 0x3f]);
    }

    #[test]
    fn f80_roundtrips_doubles() {
        for v in [0.0f64, -0.0, 1.0, -31.1, 12.34, 1e300, f64::MIN_POSITIVE] {
            let back = decode_f80(&encode_f80(v.to_bits()));
            assert_eq!(back, v, "{v}");
        }
    }
}
