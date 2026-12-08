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

//! C literal parsing: integers, floats, character constants, strings.
use super::*;


/// Parse an integer literal with base and suffix. Values above `i64::MAX`
/// are kept as bit patterns (they fit `unsigned long long`).
pub fn parse_integer(i: &Integer) -> Result<i64, String> {
    let digits: &str = &i.number;
    let (radix, digits) = match i.base {
        IntegerBase::Decimal => (10, digits),
        IntegerBase::Octal => (8, digits.trim_start_matches('0')),
        IntegerBase::Hexadecimal => (16, digits.trim_start_matches("0x").trim_start_matches("0X")),
        IntegerBase::Binary => (2, digits.trim_start_matches("0b").trim_start_matches("0B")),
    };
    let digits = if digits.is_empty() { "0" } else { digits };
    u64::from_str_radix(digits, radix)
        .map(|v| v as i64)
        .map_err(|_| format!("integer literal out of range: '{}'", i.number))
}


/// Parse a float literal (decimal only). The `f` suffix selects f32.
pub fn parse_float(f: &Float) -> Result<(f64, bool), String> {
    if matches!(f.base, FloatBase::Hexadecimal) {
        return Err("hex float literals not supported".into());
    }
    let v: f64 = f
        .number
        .parse()
        .map_err(|_| format!("bad float literal '{}'", f.number))?;
    let f32lit = matches!(f.suffix.format, FloatFormat::Float);
    Ok((v, f32lit))
}


/// Parse a character constant (`'a'`, `'\n'`, `'\062'`, `'\x2a'`).
pub fn parse_char(raw: &str) -> i64 {
    let inner = raw.trim_matches('\'');
    let bytes = unescape(inner);
    let mut v = 0i64;
    for b in bytes {
        v = (v << 8) | b as i64;
    }
    v
}


/// Parse a string literal token (including quotes) into raw bytes.
pub fn parse_string(raw: &str) -> Vec<u8> {
    let (inner, _) = strip_kind_prefix(raw);
    unescape(inner.trim_end_matches('"'))
}


/// Code points of a wide (`L`/`u`/`U`) literal piece.
pub fn parse_string_wide(raw: &str) -> Vec<u32> {
    let (inner, _) = strip_kind_prefix(raw);
    unescape_wide(inner.trim_end_matches('"'))
}


/// Whether a literal piece is a wide string (`L`, `u` or `U` prefixed).
pub fn string_is_wide(raw: &str) -> bool {
    strip_kind_prefix(raw).1
}


/// Split a literal piece's kind prefix (`u8`, `L`, `u`, `U`) from the rest.
fn strip_kind_prefix(raw: &str) -> (&str, bool) {
    for (prefix, wide) in [
        ("u8\"", false),
        ("L\"", true),
        ("u\"", true),
        ("U\"", true),
        ("\"", false),
    ] {
        if let Some(rest) = raw.strip_prefix(prefix) {
            return (rest, wide);
        }
    }
    (raw, false)
}

fn unescape(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('r') => out.push(b'\r'),
            Some('0') => out.push(0),
            Some('a') => out.push(7),
            Some('b') => out.push(8),
            Some('f') => out.push(12),
            Some('v') => out.push(11),
            Some('\\') => out.push(b'\\'),
            Some('\'') => out.push(b'\''),
            Some('"') => out.push(b'"'),
            Some('?') => out.push(b'?'),
            Some('x') => {
                let mut v = 0u32;
                while let Some(&c) = chars.peek() {
                    if let Some(d) = c.to_digit(16) {
                        v = (v << 4) | d;
                        chars.next();
                    } else {
                        break;
                    }
                }
                out.push(v as u8);
            }
            Some(c) if ('0'..='7').contains(&c) => {
                let mut v = c.to_digit(8).unwrap();
                for _ in 0..2 {
                    match chars.peek().and_then(|c| c.to_digit(8)) {
                        Some(d) => {
                            v = v * 8 + d;
                            chars.next();
                        }
                        None => break,
                    }
                }
                out.push(v as u8);
            }
            Some(other) => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
            }
            None => {}
        }
    }
    out
}


/// Like `unescape`, but yields code points: numeric escapes keep their full
/// value (C11 6.4.5p5: in a wide literal `\x4E16` is one code point).
fn unescape_wide(s: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c as u32);
            continue;
        }
        match chars.next() {
            Some('n') => out.push(b'\n' as u32),
            Some('t') => out.push(b'\t' as u32),
            Some('r') => out.push(b'\r' as u32),
            Some('0') => out.push(0),
            Some('a') => out.push(7),
            Some('b') => out.push(8),
            Some('f') => out.push(12),
            Some('v') => out.push(11),
            Some('\\') => out.push('\\' as u32),
            Some('\'') => out.push('\'' as u32),
            Some('"') => out.push('"' as u32),
            Some('?') => out.push('?' as u32),
            Some('x') => {
                let mut v = 0u32;
                while let Some(&c) = chars.peek() {
                    if let Some(d) = c.to_digit(16) {
                        v = (v << 4) | d;
                        chars.next();
                    } else {
                        break;
                    }
                }
                out.push(v);
            }
            Some('u') => out.push(hex_digits(&mut chars, 4)),
            Some('U') => out.push(hex_digits(&mut chars, 8)),
            Some(c) if ('0'..='7').contains(&c) => {
                let mut v = c.to_digit(8).unwrap();
                for _ in 0..2 {
                    match chars.peek().and_then(|c| c.to_digit(8)) {
                        Some(d) => {
                            v = v * 8 + d;
                            chars.next();
                        }
                        None => break,
                    }
                }
                out.push(v);
            }
            Some(other) => out.push(other as u32),
            None => {}
        }
    }
    out
}

fn hex_digits(chars: &mut std::iter::Peekable<std::str::Chars>, n: usize) -> u32 {
    let mut v = 0u32;
    for _ in 0..n {
        match chars.peek().and_then(|c| c.to_digit(16)) {
            Some(d) => {
                v = (v << 4) | d;
                chars.next();
            }
            None => break,
        }
    }
    v
}

