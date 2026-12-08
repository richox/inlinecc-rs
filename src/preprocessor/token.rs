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

//! Tokenizer for preprocessing: identifiers, pp-numbers, string and
//! character literals, punctuators and newlines.
//!
//! Comments are replaced by a single space (or a newline, to keep line
//! numbers, when a block comment spans lines); line splices
//! (backslash-newline) are removed before tokenization.

/// A preprocessing token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tok {
    /// A newline token: a directive and macro-invocation boundary.
    Newline,
    /// Horizontal whitespace, collapsed to one space.
    Space,
    /// Identifier or keyword.
    Ident(String),
    /// Preprocessing number: `123`, `1.5e+3`, `0x1p-2`, `123UL` …
    Number(String),
    /// String literal including quotes and any encoding prefix (`u8"…"`).
    Str(String),
    /// Character constant including quotes (`'a'`, `L'\\n'`).
    Char(String),
    /// Punctuator; longest match (`##`, `<<=`, `->`, …).
    Punct(String),
    /// A removed line splice (backslash-newline): consumes no input, but
    /// counts as a source line for error locations.
    Splice,
}

impl Tok {
    pub fn text(&self) -> &str {
        match self {
            Tok::Newline => "\n",
            Tok::Splice => "",
            Tok::Space => " ",
            Tok::Ident(s)
            | Tok::Number(s)
            | Tok::Str(s)
            | Tok::Char(s)
            | Tok::Punct(s) => s,
        }
    }
}

/// Remove line splices (backslash-newline pairs) and turn comments into
/// spaces, preserving the newline count of block comments.
fn strip_fat(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'\n') => {
                chars.next();
                out.push('\u{0}'); // splice: transparent to lexing, counts a line
            }
            '\\' if chars.peek() == Some(&'\r') => {
                chars.next();
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\u{0}');
            }
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                while let Some(&c) = chars.peek() {
                    if c == '\n' {
                        break;
                    }
                    chars.next();
                }
                out.push(' ');
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next(); // the '*' of the opener
                let mut newlines = 0;
                loop {
                    match chars.next() {
                        Some('*') if chars.peek() == Some(&'/') => {
                            chars.next();
                            break;
                        }
                        Some('\n') => newlines += 1,
                        Some(_) => {}
                        None => break,
                    }
                }
                out.push(' ');
                for _ in 0..newlines {
                    out.push('\n');
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_ascii_alphabetic() || c == '$'
}

fn is_ident_cont(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric() || c == '$'
}

/// Longest-match punctuators, C11 6.4.6 plus `##` and digraph-free set.
const PUNCTS: &[&str] = &[
    "<<=", ">>=", "...", "##",
    "->", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "*=", "/=", "%=",
    "+=", "-=", "&=", "^=", "|=", "##",
    "(", ")", "[", "]", "{", "}", ".", "&", "*", "+", "-", "~", "!", "/", "%", "<", ">", "^",
    "|", "?", ":", ";", "=", ",", "#",
];

fn lex_one(s: &str, out: &mut Vec<Tok>) -> usize {
    let mut chars = s.chars();
    let c = chars.next().unwrap();
    let rest = &s[c.len_utf8()..];

    if c == '\u{0}' {
        out.push(Tok::Splice);
        return 1;
    }
    if c == '\n' {
        out.push(Tok::Newline);
        return 1;
    }
    if c == ' ' || c == '\t' || c == '\r' || c == '\x0b' || c == '\x0c' {
        out.push(Tok::Space);
        return c.len_utf8();
    }
    if is_ident_start(c) || c == '\u{0}' {
        // Sentinels (removed splices) are transparent here: `lon\0g` is
        // the identifier `long`.
        let mut text = String::new();
        let mut i = 0;
        let bytes = s.as_bytes();
        loop {
            if i < s.len() && bytes[i] == 0 {
                i += 1;
                continue;
            }
            if i < s.len() && is_ident_cont(s[i..].chars().next().unwrap()) {
                let ch = s[i..].chars().next().unwrap();
                text.push(ch);
                i += ch.len_utf8();
                continue;
            }
            break;
        }
        if text.is_empty() {
            out.push(Tok::Splice);
            return i;
        }
        out.push(Tok::Ident(text));
        return i;
    }
    // pp-number: digit, or `.` followed by a digit
    if c.is_ascii_digit() || (c == '.' && rest.starts_with(|d: char| d.is_ascii_digit())) {
        let mut i = c.len_utf8(); // `c` is already in `text`
        let mut text = String::from(c);
        let bytes = s.as_bytes();
        let mut last = c as u8;
        while i < s.len() {
            let b = bytes[i];
            if b == 0 {
                i += 1;
                continue;
            }
            let is_num = b.is_ascii_alphanumeric()
                || b == b'.'
                || ((b == b'+' || b == b'-')
                    && matches!(last, b'e' | b'E' | b'p' | b'P'))
                || b == b'\'';
            if !is_num {
                break;
            }
            text.push(b as char);
            last = b;
            i += 1;
        }
        out.push(Tok::Number(text));
        return i;
    }
    // string / character literals with encoding prefixes
    for (prefix, quote) in [("u8\"", '"'), ("u8'", '\''), ("u\"", '"'), ("U\"", '"'),
                            ("L\"", '"'), ("u'", '\''), ("U'", '\''), ("L'", '\'')] {
        if s.starts_with(prefix) {
            let len = lex_quoted(&s[prefix.len() - 1..], quote);
            out.push(if quote == '"' {
                Tok::Str(s[..prefix.len() - 1 + len].to_string())
            } else {
                Tok::Char(s[..prefix.len() - 1 + len].to_string())
            });
            return prefix.len() - 1 + len;
        }
    }
    if c == '"' || c == '\'' {
        let len = lex_quoted(s, c);
        out.push(if c == '"' {
            Tok::Str(s[..len].to_string())
        } else {
            Tok::Char(s[..len].to_string())
        });
        return len;
    }
    for p in PUNCTS {
        if s.starts_with(p) {
            out.push(Tok::Punct((*p).to_string()));
            return p.len();
        }
    }
    // Unknown byte: keep it so the parser reports it, not us.
    out.push(Tok::Punct(c.to_string()));
    c.len_utf8()
}

/// Length of a quoted literal starting at `quote`, including both quotes
/// and escape sequences.
fn lex_quoted(s: &str, quote: char) -> usize {
    let bytes = s.as_bytes();
    let mut i = 1; // opening quote
    while i < s.len() {
        match bytes[i] {
            0 => i += 1, // splice sentinel: transparent
            b'\\' => i += 2,
            b if b as char == quote => return i + 1,
            b'\n' => return i, // unterminated; stop at the newline
            _ => i += 1,
        }
    }
    s.len()
}

/// Tokenize preprocessor input (raw source; splices and comments handled).
pub fn tokenize(source: &str) -> Vec<Tok> {
    let s = strip_fat(source);
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        i += lex_one(&s[i..], &mut out);
    }
    out
}

/// Join tokens back into text for output. Newlines are preserved; a space
/// is inserted where gluing two tokens would relex as one (`+` `+` must
/// not become `++`).
pub fn render(tokens: &[Tok]) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    let mut prev_text = String::new();
    for t in tokens {
        match t {
            Tok::Space => pending_space = !out.is_empty(),
            Tok::Newline => {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push('\n');
                pending_space = false;
                prev_text.clear();
            }
            _ => {
                let glue_merges = !prev_text.is_empty()
                    && {
                        let joined = format!("{prev_text}{}", t.text());
                        let toks = tokenize(&joined);
                        toks.len() != 2
                    };
                if (pending_space || glue_merges) && !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(t.text());
                prev_text = t.text().to_string();
                pending_space = false;
            }
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}
