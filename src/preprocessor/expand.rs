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

//! Macro definition and expansion: object-like and function-like
//! macros, parameter substitution, `#` stringizing, `##` pasting,
//! `__VA_ARGS__` (with the GNU `, ## __VA_ARGS__` comma swallow), and
//! rescanning with self-reference suppression.

use super::token::Tok;

/// A macro definition.
#[derive(Debug, Clone)]
pub struct Macro {
    /// Parameter names; `None` for object-like macros.
    pub params: Option<Vec<String>>,
    /// `true` when the last parameter is `...` and collects `__VA_ARGS__`.
    pub variadic: bool,
    /// Replacement tokens.
    pub body: Vec<Tok>,
}

/// Drop leading and trailing whitespace tokens.
fn trim_edges(tokens: &mut Vec<Tok>) {
    while matches!(tokens.first(), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
        tokens.remove(0);
    }
    while matches!(tokens.last(), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
        tokens.pop();
    }
}

/// Value of a character constant as `#if` sees it.
pub fn char_const_value(raw: &str) -> i64 {
    let inner = raw
        .trim_start_matches(['L', 'u', 'U'])
        .trim_matches('\'');
    let mut v = 0i64;
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        let b = if c == '\\' {
            match chars.next() {
                Some('n') => b'\n',
                Some('t') => b'\t',
                Some('r') => b'\r',
                Some('0') => 0,
                Some('a') => 7,
                Some('b') => 8,
                Some('f') => 12,
                Some('v') => 11,
                Some('\\') => b'\\',
                Some('\'') => b'\'',
                Some('"') => b'"',
                Some('x') => {
                    let mut n = 0u32;
                    while let Some(d) = chars.peek().and_then(|c| c.to_digit(16)) {
                        n = n * 16 + d;
                        chars.next();
                    }
                    n as u8
                }
                Some(o) if ('0'..='7').contains(&o) => {
                    let mut n = o.to_digit(8).unwrap();
                    for _ in 0..2 {
                        match chars.peek().and_then(|c| c.to_digit(8)) {
                            Some(d) => {
                                n = n * 8 + d;
                                chars.next();
                            }
                            None => break,
                        }
                    }
                    n as u8
                }
                Some(other) => other as u8,
                None => break,
            }
        } else if (c as u32) < 256 {
            c as u8
        } else {
            // Non-ASCII in a character constant: use the low byte, like
            // most implementations evaluate wide literals in `#if`.
            c as u32 as u8
        };
        v = (v << 8) | b as i64;
    }
    v
}

/// Stringize `arg` the way `#` does: one space between tokens where
/// whitespace was present, quotes and backslashes escaped.
pub fn stringize(arg: &[Tok]) -> String {
    let mut out = String::from("\"");
    let mut pending_space = false;
    for t in arg {
        match t {
            Tok::Space => pending_space = !out.is_empty() && out != "\"",
            Tok::Newline => pending_space = !out.is_empty() && out != "\"",
            _ => {
                if pending_space {
                    out.push(' ');
                }
                for c in t.text().chars() {
                    match c {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        _ => out.push(c),
                    }
                }
                pending_space = false;
            }
        }
    }
    out.push('"');
    out
}

/// Paste `a` and `b` with `##` and re-lex the result.
fn paste(a: &str, b: &str) -> Vec<Tok> {
    let joined = format!("{a}{b}");
    let toks = super::token::tokenize(&joined);
    toks.into_iter()
        .filter(|t| !matches!(t, Tok::Space | Tok::Newline | Tok::Splice))
        .collect()
}

/// Substitute parameters into `body` and apply `##` (C11 6.10.3.2–3).
/// `raw` arguments are used where the parameter is adjacent to `#` or
/// `##`; `expanded` (pre-scanned) ones everywhere else.
fn substitute(
    body: &[Tok],
    params: &[String],
    variadic: bool,
    raw: &[Vec<Tok>],
    expanded: &[Vec<Tok>],
) -> Vec<Tok> {
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        // `#` param — stringize the raw argument.
        if matches!(body[i], Tok::Punct(ref p) if p == "#") {
            if let Some(Tok::Ident(name)) = body.get(i + 1) {
                if let Some(idx) = param_index(params, variadic, name) {
                    let arg = raw.get(idx).map(|a| a.as_slice()).unwrap_or(&[]);
                    out.push(Tok::Str(stringize(arg)));
                    i += 2;
                    continue;
                }
            }
        }
        // GNU `, ## __VA_ARGS__`: drop the comma when the variadic part is
        // empty (whitespace around `##` is not significant).
        if variadic && matches!(body[i], Tok::Punct(ref p) if p == ",") {
            let mut j = i + 1;
            while matches!(body.get(j), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                j += 1;
            }
            if matches!(body.get(j), Some(Tok::Punct(p)) if p == "##") {
                j += 1;
                while matches!(body.get(j), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                    j += 1;
                }
                if matches!(body.get(j), Some(Tok::Ident(n)) if n == "__VA_ARGS__") {
                    let va = expanded.last().cloned().unwrap_or_default();
                    let has_va = va.iter().any(|t| !matches!(t, Tok::Space | Tok::Newline | Tok::Splice));
                    if has_va {
                        out.push(Tok::Punct(",".into()));
                        out.push(Tok::Space);
                        out.extend(va);
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        // `lhs ## rhs`: paste as a unit; an empty side yields the other.
        if let Some(rhs_i) = paste_partner(body, i) {
            let lhs = raw_text(&body[i], params, variadic, raw);
            let rhs = raw_text(&body[rhs_i], params, variadic, raw);
            out.extend(paste(&lhs, &rhs));
            i = rhs_i + 1;
            continue;
        }
        // Ordinary parameter (or `__VA_ARGS__`) — the expanded argument.
        if let Tok::Ident(name) = &body[i] {
            if let Some(idx) = param_index(params, variadic, name) {
                out.extend(expanded.get(idx).cloned().unwrap_or_default());
                i += 1;
                continue;
            }
        }
        out.push(body[i].clone());
        i += 1;
    }
    out
}

/// If `body[i]` is the left-hand side of a `##`, the index of its
/// right-hand side (whitespace and further `##`s skipped).
fn paste_partner(body: &[Tok], i: usize) -> Option<usize> {
    if matches!(body[i], Tok::Punct(ref p) if p == "##") {
        return None;
    }
    let mut j = i + 1;
    while matches!(body.get(j), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
        j += 1;
    }
    if !matches!(body.get(j), Some(Tok::Punct(p)) if p == "##") {
        return None;
    }
    while let Some(t) = body.get(j) {
        match t {
            Tok::Space | Tok::Newline | Tok::Splice => j += 1,
            Tok::Punct(p) if p == "##" => j += 1,
            _ => break,
        }
    }
    match body.get(j) {
        Some(Tok::Punct(p)) if p == "##" => None,
        Some(_) => Some(j),
        None => None,
    }
}

/// The paste-side text of `t`: a parameter contributes its raw argument,
/// anything else its own spelling.
fn raw_text(t: &Tok, params: &[String], variadic: bool, raw: &[Vec<Tok>]) -> String {
    if let Tok::Ident(name) = t {
        if let Some(idx) = param_index(params, variadic, name) {
            return raw
                .get(idx)
                .map(|a| a.iter().map(|t| t.text()).collect())
                .unwrap_or_default();
        }
    }
    t.text().to_string()
}

fn param_index(params: &[String], variadic: bool, name: &str) -> Option<usize> {
    if variadic && name == "__VA_ARGS__" {
        return Some(params.len());
    }
    params.iter().position(|p| p == name)
}

/// One macro's expansion: substitute arguments, then rescan the result.
/// `disabled` holds macro names hidden during the rescan (self-reference).
pub fn expand_once(
    mac: &Macro,
    name: &str,
    args: Option<&[Vec<Tok>]>,
    disabled: &mut Vec<String>,
    table: &dyn Fn(&str) -> Option<Macro>,
    depth: usize,
) -> Vec<Tok> {
    let substituted = if let Some(params) = &mac.params {
        let args = args.unwrap_or(&[]);
        // C11 6.10.3.1: arguments are fully expanded before substitution,
        // except where `#` or `##` uses them (those take the raw text). The
        // expansion happens without the macro being expanded hidden, so
        // `f(f(1))` works.
        let outer: Vec<String> = disabled.iter().filter(|d| d.as_str() != name).cloned().collect();
        let expanded: Vec<Vec<Tok>> = args
            .iter()
            .map(|a| {
                let mut hide = outer.clone();
                rescan(a.clone(), &mut hide, table, depth + 1)
            })
            .collect();
        substitute(&mac.body, params, mac.variadic, args, &expanded)
    } else {
        mac.body.clone()
    };
    let mut disabled = disabled.clone();
    rescan(substituted, &mut disabled, table, depth)
}

/// Rescan an expansion: expand macros in `tokens`, honouring `disabled`.
pub fn rescan(
    tokens: Vec<Tok>,
    disabled: &mut Vec<String>,
    table: &dyn Fn(&str) -> Option<Macro>,
    depth: usize,
) -> Vec<Tok> {
    if depth > 64 {
        return tokens;
    }
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let Tok::Ident(name) = &tokens[i] else {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        };
        if disabled.iter().any(|d| d == name) {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        }
        let Some(mac) = table(name) else {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        };
        if mac.params.is_some() {
            // Function-like: needs `(` as the next non-space token.
            let mut j = i + 1;
            while matches!(tokens.get(j), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                j += 1;
            }
            if !matches!(tokens.get(j), Some(Tok::Punct(p)) if p == "(") {
                out.push(tokens[i].clone());
                i += 1;
                continue;
            }
            match collect_args(tokens.get(j..).unwrap_or(&[])) {
                Some((mut args, consumed)) => {
                    if mac.variadic {
                        // `__VA_ARGS__` is everything past the named
                        // parameters, commas restored.
                        let named = mac.params.as_ref().map(|p| p.len()).unwrap_or(0);
                        let extra = args.split_off(named.min(args.len()));
                        let mut va: Vec<Tok> = Vec::new();
                        for (n, a) in extra.iter().enumerate() {
                            if n > 0 {
                                va.push(Tok::Punct(",".into()));
                                va.push(Tok::Space);
                            }
                            va.extend(a.iter().cloned());
                        }
                        args.push(va);
                    }
                    let mut hide = disabled.clone();
                    hide.push(name.clone());
                    let exp = expand_once(&mac, name, Some(&args), &mut hide, table, depth + 1);
                    out.extend(exp);
                    i = j + consumed;
                }
                None => {
                    // Unclosed call: leave the name, keep the rest.
                    out.push(tokens[i].clone());
                    i += 1;
                }
            }
        } else {
            let mut hide = disabled.clone();
            hide.push(name.clone());
            let exp = expand_once(&mac, name, None, &mut hide, table, depth + 1);
            out.extend(exp);
            i += 1;
        }
    }
    out
}

/// Collect macro arguments from `tokens` starting at `(`.
/// Returns the arguments and the number of tokens consumed (the
/// closing paren included).
fn collect_args(tokens: &[Tok]) -> Option<(Vec<Vec<Tok>>, usize)> {
    debug_assert!(matches!(tokens[0], Tok::Punct(ref p) if p == "("));
    let mut args: Vec<Vec<Tok>> = vec![Vec::new()];
    let mut depth = 0usize;
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Punct(p) if p == "(" => {
                depth += 1;
                if depth > 1 {
                    args.last_mut().unwrap().push(tokens[i].clone());
                }
            }
            Tok::Punct(p) if p == ")" => {
                depth -= 1;
                if depth == 0 {
                    i += 1;
                    // Argument edge whitespace is not significant.
                    for a in &mut args {
                        trim_edges(a);
                    }
                    return Some((args, i));
                }
                args.last_mut().unwrap().push(tokens[i].clone());
            }
            Tok::Punct(p) if p == "," && depth == 1 => {
                args.push(Vec::new());
            }
            Tok::Newline | Tok::Splice => {
                // Arguments may span lines; newlines act as spaces.
                args.last_mut().unwrap().push(Tok::Space);
            }
            t => args.last_mut().unwrap().push(t.clone()),
        }
        i += 1;
    }
    None
}
