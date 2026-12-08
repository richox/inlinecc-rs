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

//! Map byte offsets in preprocessed text back to the original file and
//! line, following `# N "file"` linemarkers (as GCC and Clang emit).

/// A location in the original source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub file: String,
    pub line: usize,
}

/// Find the original file and line for `pos` in preprocessed `src`.
///
/// Linemarkers follow the GCC convention: `# N "file" [flags…]`, where
/// the next output line is line `N` of `file`. Flag `1` enters an
/// include, flag `2` returns to the enclosing file.
pub fn get_location_for_offset(src: &str, pos: usize) -> Location {
    let mut p = 0;
    let mut loc = Location {
        file: String::new(),
        line: 1,
    };
    let mut stack: Vec<Location> = Vec::new();

    while p < src.len() {
        let n = p + src[p..].find('\n').unwrap_or(src.len() - p);
        if pos <= n {
            break;
        }
        if let Some((l, flags)) = parse_line_directive(&src[p..n]) {
            if flags & 1 != 0 {
                stack.push(loc);
            }
            if flags & 2 != 0 {
                if let Some(prev) = stack.pop() {
                    // A return marker's number addresses the file we came
                    // back to; keep it as stated.
                    let _ = prev;
                }
            }
            loc = l;
        } else {
            loc.line += 1;
        }
        p = n + 1;
    }
    loc
}

/// Parse a `# N "file" [flags]` line into (location, flags).
fn parse_line_directive(s: &str) -> Option<(Location, u32)> {
    let s = s.strip_prefix("# ")?;
    let (num, rest) = s.split_once(' ')?;
    let line: usize = num.parse().ok()?;
    let rest = rest.strip_prefix('"')?;
    let (file, rest) = split_escaped_quote(rest)?;
    let flags = rest
        .bytes()
        .filter(|b| (b'1'..=b'4').contains(b))
        .fold(0u32, |a, b| a | 1 << (b - b'1'));
    Some((
        Location {
            file: file.to_string(),
            line,
        },
        flags,
    ))
}

/// Split at the closing quote of a C string body (backslash escapes).
fn split_escaped_quote(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some((&s[..i], &s[i + 1..])),
            _ => i += 1,
        }
    }
    None
}
