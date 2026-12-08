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

//! The preprocessing driver: directives, conditionals, includes and
//! macro expansion over a token stream.

use std::collections::HashMap;
use std::path::PathBuf;

use super::expand::{expand_once, rescan, Macro};
use super::predefine::predefined;
use super::token::{render, tokenize, Tok};
use super::PreprocessorConfig;


pub(crate) struct Conditional {
    /// Whether this branch is active (parent taken and this arm selected).
    pub(crate) active: bool,
    /// Whether any arm of this `#if` chain has been taken.
    pub(crate) taken: bool,
    /// Whether the parent chain is active.
    pub(crate) parent_active: bool,
}

pub struct Driver {
    pub(crate) macros: HashMap<String, Macro>,
    /// Macro stack pushed by `#pragma push_macro`.
    pub(crate) saved: Vec<(String, Option<Macro>)>,
    pub(crate) include_dirs: Vec<PathBuf>,
    /// Files currently being processed (outermost first).
    pub(crate) include_stack: Vec<String>,
    pub(crate) conditionals: Vec<Conditional>,
    pub(crate) line: usize,
    /// File name set by `#line "file"`, for `__FILE__` and diagnostics.
    pub(crate) line_file: Option<String>,
    pub(crate) counter: u32,
}

impl Driver {
    pub fn new(config: &PreprocessorConfig) -> Self {
        let macros = predefined(config.target)
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    Macro {
                        params: None,
                        variadic: false,
                        body: tokenize(&v)
                            .into_iter()
                            .filter(|t| !matches!(t, Tok::Space | Tok::Newline | Tok::Splice))
                            .collect(),
                    },
                )
            })
            .collect();
        Driver {
            macros,
            saved: Vec::new(),
            include_dirs: config.include_dirs.iter().map(PathBuf::from).collect(),
            include_stack: vec!["<source>".to_string()],
            conditionals: Vec::new(),
            line: 1,
            line_file: None,
            counter: 0,
        }
    }

    /// Preprocess one source text; `name` is its file name for `__FILE__`.
    pub fn run(&mut self, source: &str, name: &str) -> Result<String, String> {
        self.include_stack.push(name.to_string());
        self.line = 1;
        let tokens = tokenize(source);
        let mut out = format!("# 1 \"{name}\"\n");
        out.push_str(&self.run_tokens(&tokens)?);
        self.include_stack.pop();
        Ok(out)
    }

    pub(crate) fn run_tokens(&mut self, tokens: &[Tok]) -> Result<String, String> {
        let mut out = String::new();
        let mut i = 0;
        let mut line_start = true;
        while i < tokens.len() {
            if line_start {
                let mut j = i;
                while matches!(tokens.get(j), Some(Tok::Space | Tok::Splice)) {
                    j += 1;
                }
                if matches!(tokens.get(j), Some(Tok::Punct(p)) if p == "#") {
                    let end = line_end(tokens, j);
                    self.directive(&tokens[j + 1..end], &mut out)?;
                    // A directive still occupies its source line(s).
                    let advance = 1 + tokens[j..end]
                        .iter()
                        .filter(|t| matches!(t, Tok::Splice))
                        .count();
                    self.line += advance;
                    out.push('\n');
                    if advance > 1 {
                        out.push_str(&format!("# {} \"{}\"\n", self.line, self.current_file()));
                    }
                    i = end + 1;
                    line_start = true;
                    continue;
                }
            }
            // Text: one logical line (paren-unclosed invocations span
            // lines). A line starting with `#` always ends the segment,
            // at any paren depth: directives nest even inside skipped
            // regions and multi-line invocations.
            let mut depth = 0i32;
            let mut end = i;
            while end < tokens.len() {
                match &tokens[end] {
                    Tok::Punct(p) if p == "(" => depth += 1,
                    Tok::Punct(p) if p == ")" => depth -= 1,
                    Tok::Newline => {
                        let mut k = end + 1;
                        while matches!(tokens.get(k), Some(Tok::Space | Tok::Splice)) {
                            k += 1;
                        }
                        if matches!(tokens.get(k), Some(Tok::Punct(p)) if p == "#") {
                            break;
                        }
                        if depth <= 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                end += 1;
            }
            // Inactive conditional branch: drop the line but keep its
            // newline so line numbers survive.
            if !self.conditionals.last().map(|c| c.active).unwrap_or(true) {
                out.push('\n');
                let advance = 1 + tokens[i..end]
                    .iter()
                    .filter(|t| matches!(t, Tok::Splice))
                    .count();
                self.line += advance;
                if end < tokens.len() {
                    i = end + 1;
                } else {
                    i = end;
                }
                if advance > 1 {
                    out.push_str(&format!("# {} \"{}\"\n", self.line, self.current_file()));
                }
                line_start = true;
                continue;
            }
            let seg = normalize(&tokens[i..end]);
            let expanded = self.expand_segment(&seg);
            out.push_str(&render(&expanded));
            // A paren-spanning invocation consumes several physical lines
            // but prints as one; resync the line map afterwards.
            let lines = 1 + tokens[i..end]
                .iter()
                .filter(|t| matches!(t, Tok::Newline | Tok::Splice))
                .count();
            if end < tokens.len() {
                out.push('\n');
                self.line += lines;
                i = end + 1;
                if lines > 1 {
                    out.push_str(&format!("# {} \"{}\"\n", self.line, self.current_file()));
                }
            } else {
                self.line += lines - 1;
                i = end;
            }
            line_start = true;
        }
        Ok(out)
    }

    pub(crate) fn expand_segment(&mut self, tokens: &[Tok]) -> Vec<Tok> {
        let macros = &self.macros;
        let counter = std::cell::Cell::new(self.counter);
        let file = self
            .line_file
            .clone()
            .or_else(|| self.include_stack.last().cloned())
            .unwrap_or_default();
        let line = self.line;
        let table = |name: &str| -> Option<Macro> {
            if name == "__LINE__" {
                return Some(Macro {
                    params: None,
                    variadic: false,
                    body: vec![Tok::Number(line.to_string())],
                });
            }
            if name == "__FILE__" {
                return Some(Macro {
                    params: None,
                    variadic: false,
                    body: vec![Tok::Str(format!("\"{file}\""))],
                });
            }
            if name == "__COUNTER__" {
                let n = counter.get();
                counter.set(n + 1);
                return Some(Macro {
                    params: None,
                    variadic: false,
                    body: vec![Tok::Number(n.to_string())],
                });
            }
            macros.get(name).cloned()
        };
        // Object-like and function-like macros both go through `rescan`,
        // which handles the `(` check for function-like ones.
        let mut disabled = Vec::new();
        let mut out = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            if let Tok::Ident(name) = &tokens[i] {
                if let Some(mac) = table(name) {
                    if mac.params.is_some() {
                        let mut j = i + 1;
                        while matches!(tokens.get(j), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
                            j += 1;
                        }
                        if matches!(tokens.get(j), Some(Tok::Punct(p)) if p == "(") {
                            // gather args across the segment
                            let mut depth = 0i32;
                            let mut k = j;
                            let mut args: Vec<Vec<Tok>> = vec![Vec::new()];
                            while k < tokens.len() {
                                match &tokens[k] {
                                    Tok::Punct(p) if p == "(" => {
                                        depth += 1;
                                        if depth > 1 {
                                            args.last_mut().unwrap().push(tokens[k].clone());
                                        }
                                    }
                                    Tok::Punct(p) if p == ")" => {
                                        depth -= 1;
                                        if depth == 0 {
                                            k += 1;
                                            break;
                                        }
                                        args.last_mut().unwrap().push(tokens[k].clone());
                                    }
                                    Tok::Punct(p) if p == "," && depth == 1 => {
                                        args.push(Vec::new());
                                    }
                                    t => args.last_mut().unwrap().push(t.clone()),
                                }
                                k += 1;
                            }
                            for a in &mut args {
                                trim_edges(a);
                            }
                            if mac.variadic {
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
                            let mut hide = vec![name.clone()];
                            let exp = expand_once(&mac, name, Some(&args), &mut hide, &table, 1);
                            out.extend(exp);
                            i = k;
                            continue;
                        }
                    } else {
                        let mut hide = vec![name.clone()];
                        let exp = expand_once(&mac, name, None, &mut hide, &table, 1);
                        out.extend(exp);
                        i += 1;
                        continue;
                    }
                }
            }
            out.push(tokens[i].clone());
            i += 1;
        }
        self.counter = counter.get();
        rescan(out, &mut disabled, &table, 1)
    }

    // ---- directives -------------------------------------------------










    pub(crate) fn current_file(&self) -> String {
        self.line_file
            .clone()
            .or_else(|| self.include_stack.last().cloned())
            .unwrap_or_default()
    }

    pub(crate) fn loc(&self) -> String {
        let file = self
            .line_file
            .clone()
            .or_else(|| self.include_stack.last().cloned())
            .unwrap_or_default();
        format!("{file}:{}", self.line)
    }
}

impl super::expr::EvalCtx for Driver {
    fn is_defined(&self, name: &str) -> bool {
        self.macros.contains_key(name)
    }
    fn has_include(&self, path: &str, angled: bool) -> bool {
        self.resolve(path, angled, None).is_some()
    }
    fn has_include_next(&self, path: &str, angled: bool) -> bool {
        let after = self.include_stack.last().cloned();
        self.resolve(path, angled, after.as_deref()).is_some()
    }
}




/// Drop leading and trailing whitespace: the replacement list's edges are
/// not significant (C11 6.10.3).
pub(crate) fn trim_edges(tokens: &mut Vec<Tok>) {
    while matches!(tokens.first(), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
        tokens.remove(0);
    }
    while matches!(tokens.last(), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
        tokens.pop();
    }
}

/// Newlines inside the line become spaces (paren-spanning invocations).
pub(crate) fn normalize(tokens: &[Tok]) -> Vec<Tok> {
    tokens
        .iter()
        .map(|t| if matches!(t, Tok::Newline | Tok::Splice) { Tok::Space } else { t.clone() })
        .collect()
}

pub(crate) fn line_end(tokens: &[Tok], from: usize) -> usize {
    let mut i = from;
    while i < tokens.len() && !matches!(tokens[i], Tok::Newline) {
        i += 1;
    }
    i
}
