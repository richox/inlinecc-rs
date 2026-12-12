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

//! Directive handling: conditionals, `#define`, `#line`, `#pragma`, `#if` probes.
use super::driver::{trim_edges, Conditional, Driver};
use super::expand::Macro;
use super::include::include_path;
use super::token::Tok;

impl Driver {
    pub(crate) fn directive(&mut self, rest: &[Tok], out: &mut String) -> Result<(), String> {
        // Keep spaces: `#define` bodies need them. Only skip them to
        // find the directive name.
        let mut start = 0;
        while matches!(rest.get(start), Some(Tok::Space)) {
            start += 1;
        }
        let (name, body) = match rest.get(start) {
            Some(Tok::Ident(n)) => (n.clone(), &rest[start + 1..]),
            // Null directive `#`.
            None => return Ok(()),
            Some(t) => return Err(format!("{}: unexpected '#{}'", self.loc(), t.text())),
        };
        let name = name.as_str();
        let body = body;
        let no_ws: Vec<Tok> = body
            .iter()
            .filter(|t| !matches!(t, Tok::Space | Tok::Newline | Tok::Splice))
            .cloned()
            .collect();
        let active = self.conditionals.last().map(|c| c.active).unwrap_or(true);
        match name {
            "if" | "elif" => {
                if !active && name == "if" {
                    self.conditionals.push(Conditional {
                        active: false,
                        taken: true,
                        parent_active: false,
                    });
                    return Ok(());
                }
                if name == "elif" {
                    let Some(cond) = self.conditionals.last_mut() else {
                        return Err(format!("{}: #elif without #if", self.loc()));
                    };
                    if cond.taken || !cond.parent_active {
                        cond.active = false;
                        return Ok(());
                    }
                }
                let v = self.eval_if(body).map_err(|e| {
                    format!(
                        "{e} in `#if {}` ({})",
                        body.iter()
                            .map(|t| t.text().to_string())
                            .collect::<Vec<_>>()
                            .join(" "),
                        self.loc()
                    )
                })?;
                if name == "if" {
                    self.conditionals.push(Conditional {
                        active: v,
                        taken: v,
                        parent_active: true,
                    });
                } else if let Some(cond) = self.conditionals.last_mut() {
                    cond.active = v;
                    cond.taken = v;
                }
            }
            "ifdef" | "ifndef" => {
                let (Some(Tok::Ident(n)), _) = (no_ws.first(), &no_ws[1..]) else {
                    return Err(format!("{}: #{} needs a name", self.loc(), name));
                };
                let defined = self.macros.contains_key(n.as_str());
                let v = if name == "ifdef" { defined } else { !defined };
                let parent_active = active;
                self.conditionals.push(Conditional {
                    active: parent_active && v,
                    taken: parent_active && v,
                    parent_active,
                });
            }
            "else" => {
                let Some(cond) = self.conditionals.last_mut() else {
                    return Err(format!("{}: #else without #if", self.loc()));
                };
                cond.active = cond.parent_active && !cond.taken;
                cond.taken = true;
            }
            "endif" => {
                if self.conditionals.pop().is_none() {
                    return Err(format!("{}: #endif without #if: {:?}", self.loc(), body.iter().map(|t| t.text()).collect::<String>()));
                }
            }
            "define" | "undef" | "include" | "include_next" | "error" | "line" | "pragma"
                | "warning" =>
            {
                if !active {
                    return Ok(());
                }
        match name {
                    "define" => self.handle_define(body),
                    "undef" => {
                        if let Some(Tok::Ident(n)) = no_ws.first() {
                            self.macros.remove(n.as_str());
                        }
                    }
                    "include" => self.handle_include(&no_ws, out, false)?,
                    "include_next" => self.handle_include(&no_ws, out, true)?,
                    "error" => {
                        return Err(format!(
                            "{}: #error {}",
                            self.loc(),
                            no_ws.iter().map(|t| t.text()).collect::<String>()
                        ));
                    }
                    "line" => self.handle_line(&no_ws, out)?,
                    "warning" => {}
                    "pragma" => self.handle_pragma(&no_ws),
                    _ => {}
                }
            }
            other => {
                if active {
                    return Err(format!("{}: unknown directive #{}", self.loc(), other));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn handle_define(&mut self, body: &[Tok]) {
        let mut i = 0;
        while matches!(body.get(i), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
            i += 1;
        }
        let Some(Tok::Ident(name)) = body.get(i) else {
            return;
        };
        let name = name.clone();
        i += 1;
        // Function-like iff `(` follows the name with no space.
        let function_like = matches!(body.get(i), Some(Tok::Punct(p)) if p == "(");
        let mut params = Vec::new();
        let mut variadic = false;
        if function_like {
            i += 1;
            loop {
                while matches!(body.get(i), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                    i += 1;
                }
                match body.get(i) {
                    Some(Tok::Ident(p)) => {
                        params.push(p.clone());
                        i += 1;
                    }
                    Some(Tok::Punct(p)) if p == "..." => {
                        variadic = true;
                        i += 1;
                    }
                    _ => {}
                }
                // GNU named variadic: `name...` — handled by the two arms
                // above (`ident` then `...`).
                while matches!(body.get(i), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                    i += 1;
                }
                match body.get(i) {
                    Some(Tok::Punct(p)) if p == "," => i += 1,
                    Some(Tok::Punct(p)) if p == ")" => {
                        i += 1;
                        break;
                    }
                    _ => break,
                }
            }
        }
        // C23 / GNU `__VA_OPT__`-style unnamed `...` is the variadic marker;
        // the named parameters collected above exclude it.
        let mut body = body[i..].to_vec();
        trim_edges(&mut body);
        self.macros.insert(
            name,
            Macro {
                params: if function_like { Some(params) } else { None },
                variadic,
                body,
            },
        );
    }

    /// `#line N ["file"]` — the following line becomes line `N`
    /// (C11 6.10.4). The argument is macro-expanded first.
    pub(crate) fn handle_line(&mut self, body: &[Tok], out: &mut String) -> Result<(), String> {
        let expanded = self.expand_segment(body);
        let toks: Vec<&Tok> = expanded
            .iter()
            .filter(|t| !matches!(t, Tok::Space | Tok::Newline | Tok::Splice))
            .collect();
        let Some(Tok::Number(n)) = toks.first() else {
            return Err(format!("{}: #line needs a line number", self.loc()));
        };
        let n: usize = n
            .trim_end_matches(|c: char| c.is_ascii_alphabetic())
            .parse()
            .map_err(|_| format!("{}: bad #line number", self.loc()))?;
        if n == 0 {
            return Err(format!("{}: #line number must be positive", self.loc()));
        }
        // The directive consumes one line; the next one is line `n`.
        self.line = n - 1;
        if let Some(Tok::Str(f)) = toks.get(1) {
            self.line_file = Some(f.trim_matches('"').to_string());
        }
        out.push_str(&format!("# {} \"{}\"\n", n, self.current_file()));
        Ok(())
    }

    pub(crate) fn handle_pragma(&mut self, body: &[Tok]) {
        // `#pragma push_macro("X")` / `pop_macro("X")`
        let text: Vec<&str> = body.iter().map(|t| t.text()).collect();
        if text.len() >= 3 && text[0] == "push_macro" {
            if let Some(n) = strip_quotes(text[2]) {
                let cur = self.macros.remove(n);
                self.saved.push((n.to_string(), cur));
            }
        } else if text.len() >= 3 && text[0] == "pop_macro" {
            if let Some(n) = strip_quotes(text[2]) {
                while let Some((name, saved)) = self.saved.pop() {
                    let done = name == n;
                    match saved {
                        Some(m) => self.macros.insert(name, m),
                        None => self.macros.remove(&name),
                    };
                    if done {
                        break;
                    }
                }
            }
        }
    }

    pub(crate) fn eval_if(&mut self, body: &[Tok]) -> Result<bool, String> {
        // Fold `defined` and the `__has_*` probes before macro expansion
        // so their operands stay unexpanded (C11 6.10.1).
        let folded = self.fold_probes(body);
        let expanded = self.expand_segment(&folded);
        super::expr::eval(&expanded, self)
    }

    /// Replace `defined X`, `defined(X)` and `__has_*` with `0`/`1`.
    pub(crate) fn fold_probes(&self, body: &[Tok]) -> Vec<Tok> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < body.len() {
            match &body[i] {
                Tok::Ident(n) if n == "defined" => {
                    i += 1;
                    while matches!(body.get(i), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                        i += 1;
                    }
                    let paren = matches!(body.get(i), Some(Tok::Punct(p)) if p == "(");
                    if paren {
                        i += 1;
                        while matches!(body.get(i), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                            i += 1;
                        }
                    }
                    if let Some(Tok::Ident(name)) = body.get(i) {
                        let v = self.macros.contains_key(name.as_str()) as i64;
                        out.push(Tok::Number(v.to_string()));
                        i += 1;
                    } else {
                        // Malformed `defined`: keep it so the evaluator can
                        // report the bad expression instead of silently
                        // treating the operand as a macro call.
                        out.push(Tok::Ident("defined".into()));
                    }
                    if paren {
                        while matches!(body.get(i), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                            i += 1;
                        }
                        if matches!(body.get(i), Some(Tok::Punct(p)) if p == ")") {
                            i += 1;
                        }
                    }
                }
                Tok::Ident(n)
                    if matches!(
                        n.as_str(),
                        "__has_include" | "__has_include_next"
                            | "__has_builtin" | "__has_feature" | "__has_attribute"
                            | "__has_extension" | "__has_c_attribute" | "__has_cpp_attribute"
                            | "__has_warning"
                    ) =>
                {
                    let name = n.clone();
                    i += 1;
                    let Some((args, consumed)) = take_paren(&body[i..]) else {
                        out.push(Tok::Ident(name));
                        continue;
                    };
                    i += consumed;
                    let v = self.probe(&name, &args);
                    out.push(Tok::Number(v.to_string()));
                }
                t => {
                    out.push(t.clone());
                    i += 1;
                }
            }
        }
        out
    }

    pub(crate) fn probe(&self, name: &str, args: &[Tok]) -> i64 {
        match name {
            "__has_include" | "__has_include_next" => {
                let Some((path, angled)) = include_path(args) else {
                    return 0;
                };
                let after = if name == "__has_include_next" {
                    self.include_stack.last().cloned()
                } else {
                    None
                };
                self.resolve(&path, angled, after.as_deref()).is_some() as i64
            }
            "__has_builtin" => {
                let arg = args
                    .iter()
                    .find(|t| matches!(t, Tok::Ident(_)))
                    .map(|t| t.text().to_string())
                    .unwrap_or_default();
                super::predefine::SUPPORTED_BUILTINS.contains(&arg.as_str()) as i64
            }
            _ => 0,
        }
    }
}

/// Length of the parenthesized group starting at `tokens[0] == "("`,
/// and the tokens inside.
pub(crate) fn take_paren(tokens: &[Tok]) -> Option<(Vec<Tok>, usize)> {
    if !matches!(tokens.first(), Some(Tok::Punct(p)) if p == "(") {
        return None;
    }
    let mut depth = 0;
    let mut i = 0;
    let mut inner = Vec::new();
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Punct(p) if p == "(" => {
                depth += 1;
                if depth > 1 {
                    inner.push(tokens[i].clone());
                }
            }
            Tok::Punct(p) if p == ")" => {
                depth -= 1;
                if depth == 0 {
                    return Some((inner, i + 1));
                }
                inner.push(tokens[i].clone());
            }
            t => inner.push(t.clone()),
        }
        i += 1;
    }
    None
}

pub(crate) fn strip_quotes(s: &str) -> Option<&str> {
    s.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
}
