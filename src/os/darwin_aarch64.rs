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

//! Apple ARM64: variadic arguments travel on the stack even though
//! cranelift calls fill the argument registers first, so a variadic call
//! pads out the remaining registers with dummies to push the variadic
//! values onto the stack. `long double` is `double`.


pub const LD_SIZE: u64 = 8;
pub const LD_ALIGN: u64 = 8;

/// Apple arm64: variadic arguments ride the stack as 8-byte integer
/// slots — floats must be bitcast to integers to get them there.
pub const VARIADIC_STACK_SLOTS: bool = true;

/// Dummy parameters that soak up the argument registers after the named
/// ones, so the variadic arguments land on the stack.
pub fn variadic_padding(named: usize) -> usize {
    8 - named.min(8)
}

/// Calls go out as-is; the padding above does all the work.
pub fn variadic_entry(target: *const u8) -> *const u8 {
    target
}

/// `long double` is `double` here.
pub fn ld_from_f64_bits(bits: u64) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..8].copy_from_slice(&bits.to_le_bytes());
    out
}

#[allow(dead_code)] // platform interface
pub fn ld_to_f64_bits(bytes: &[u8]) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&bytes[0..8]);
    u64::from_le_bytes(b)
}


/// AAPCS64 (same on Darwin and Linux aarch64): HFAs of up to four floats
/// go in float registers, aggregates up to 16 bytes in integer registers,
/// larger ones by hidden pointer.
pub fn classify(size: u64, hfa: Option<(usize, bool)>) -> super::ArgClass {
    use super::ArgClass;
    if let Some((n, f64)) = hfa {
        if n >= 1 && n <= 4 {
            return ArgClass::Hfa { n, f64 };
        }
    }
    if size <= 16 {
        ArgClass::Direct {
            words: ((size + 7) / 8) as usize,
        }
    } else {
        ArgClass::Indirect
    }
}
