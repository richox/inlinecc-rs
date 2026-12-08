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

//! `#include` / `#include_next` resolution and processing.

use super::driver::Driver;
use super::token::Tok;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 64;

impl Driver {
    pub(crate) fn handle_include(&mut self, body: &[Tok], out: &mut String, next: bool) -> Result<(), String> {
        let (path, angled) = include_path(body)
            .ok_or_else(|| format!("{}: bad #include", self.loc()))?;
        let after = if next {
            self.include_stack.last().cloned()
        } else {
            None
        };
        let Some(full) = self.resolve(&path, angled, after.as_deref()) else {
            return Err(format!("{}: cannot find include '{}'", self.loc(), path));
        };
        if self.include_stack.len() >= MAX_DEPTH {
            return Err(format!("{}: #include nested too deeply", self.loc()));
        }
        let text = std::fs::read_to_string(&full)
            .map_err(|e| format!("{}: read {}: {e}", self.loc(), full.display()))?;
        let name = full.display().to_string();
        let saved_line = self.line;
        let sub = self.run(&text, &name)?;
        self.line = saved_line;
        out.push_str(&sub);
        // The marker names the line *after* the `#include`.
        out.push_str(&format!(
            "# {} \"{}\"\n",
            saved_line + 1,
            self.current_file()
        ));
        Ok(())
    }

    pub(crate) fn resolve(&self, path: &str, angled: bool, after: Option<&str>) -> Option<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if !angled && after.is_none() {
            if let Some(cur) = self.include_stack.last() {
                if cur != "<source>" {
                    if let Some(parent) = Path::new(cur).parent() {
                        dirs.push(parent.to_path_buf());
                    }
                }
            }
        }
        dirs.extend(self.include_dirs.iter().cloned());
        if let Some(after) = after {
            // `#include_next`: skip past the directory of the current file.
            let after_path = Path::new(after).parent().map(|p| p.to_path_buf());
            if let Some(ap) = after_path {
                if let Some(idx) = dirs.iter().position(|d| d == &ap) {
                    dirs.drain(0..=idx);
                } else if let Some(idx) = dirs.iter().position(|d| {
                    d.file_name() == ap.file_name() && d.parent() == ap.parent()
                }) {
                    dirs.drain(0..=idx);
                }
            }
        }
        dirs.into_iter()
            .map(|d| d.join(path))
            .find(|p| p.is_file())
    }
}

/// `<foo.h>` or `"foo.h"` from directive tokens.
pub(crate) fn include_path(tokens: &[Tok]) -> Option<(String, bool)> {
    let mut i = 0;
    while matches!(tokens.get(i), Some(Tok::Space | Tok::Newline | Tok::Splice)) {
        i += 1;
    }
    match tokens.get(i)? {
        Tok::Str(s) => {
            let inner = s.trim_start_matches(['u', 'U', 'L']).trim_matches('"');
            Some((inner.to_string(), false))
        }
        Tok::Punct(p) if p == "<" => {
            let mut path = String::new();
            i += 1;
            while i < tokens.len() {
                match &tokens[i] {
                    Tok::Punct(p) if p == ">" => return Some((path, true)),
                    t => path.push_str(t.text()),
                }
                i += 1;
            }
            None
        }
        // Macro-expanded form: `#include HEADER` (rare); treat as quotes.
        Tok::Ident(name) => Some((name.clone(), false)),
        _ => None,
    }
}
