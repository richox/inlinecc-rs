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

//! A C preprocessor: macros, conditionals and includes.
//!
//! Behaviour follows the C11 translation phases 3–4 (with the GNU
//! extensions `#include_next`, `, ## __VA_ARGS__` and named variadic
//! parameters). Compiler intrinsics the codegen lowers
//! (`__builtin_va_start`, `__builtin_va_arg`, …) are left untouched so
//! they reach the parser as calls.
//!
//! Preprocess `source` with [`process`]; `#include <file.h>` searches
//! the configured [`PreprocessorConfig::include_dirs`] in order (the
//! compiler driver puts its bundled `include/` there), and
//! `#include "file.h"` additionally searches the directory of the
//! including file.

mod driver;
mod include;
mod directives;
mod expand;
mod expr;
mod predefine;
mod token;

pub use predefine::Target;

use std::fmt;

/// Preprocessing failure: what was wrong, and where.
#[derive(Debug, Clone)]
pub struct PreprocessError {
    pub message: String,
}

impl fmt::Display for PreprocessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PreprocessError {}

/// Which host and dialect to preprocess for.
#[derive(Debug, Clone)]
pub struct PreprocessorConfig {
    pub target: Target,
    /// `#include <…>` / `#include "…"` search path, in order.
    pub include_dirs: Vec<String>,
}

impl PreprocessorConfig {
    /// Configuration for the host this binary runs on (macOS or Linux).
    #[must_use]
    pub const fn for_host() -> Self {
        let target = if cfg!(target_os = "linux") {
            Target::Linux
        } else {
            Target::MacOS
        };
        Self {
            target,
            include_dirs: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_include_dirs<I, S>(mut self, dirs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.include_dirs.extend(dirs.into_iter().map(Into::into));
        self
    }
}

/// Preprocess `source` and return the expanded text.
///
/// # Errors
/// Returns [`PreprocessError`] for an unknown directive, a failed
/// `#if` expression, a missing include, or an unterminated conditional.
#[allow(dead_code)] // used by tests and kept as the plain entry
pub fn process(source: impl AsRef<str>, config: &PreprocessorConfig) -> Result<String, PreprocessError> {
    process_named(source, "<source>", config)
}

/// Like [`process`], but the source has a file name: `#include "…"`
/// resolves relative to its directory, and `__FILE__` reports it.
pub fn process_named(
    source: impl AsRef<str>,
    name: &str,
    config: &PreprocessorConfig,
) -> Result<String, PreprocessError> {
    let mut driver = driver::Driver::new(config);
    driver
        .run(source.as_ref(), name)
        .map_err(|message| PreprocessError { message })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pp(src: &str) -> String {
        // Strip linemarkers: these tests are about expansion, not locations.
        process(src, &PreprocessorConfig::for_host())
            .unwrap()
            .lines()
            .filter(|l| !l.starts_with("# "))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn object_macro() {
        assert_eq!(pp("#define N 42\nint x = N;\n").trim(), "int x = 42;");
    }

    #[test]
    fn empty_comment_does_not_eat_following_lines() {
        let out = pp("#define C(x, y) x /**/ y\n#define D 1\nint v = D;\n");
        assert!(out.contains("int v = 1;"), "{out}");
    }

    #[test]
    fn line_markers_map_locations() {
        let out = process("x\ny\n", &PreprocessorConfig::for_host()).unwrap();
        assert!(out.starts_with("# 1 \"<source>\"\n"), "{out}");
    }

    #[test]
    fn function_macro_and_paste_stringize() {
        let out = pp("#define CAT(a, b) a##b\n#define STR(x) #x\nint CAT(f, oo) = STR(bar);\n");
        assert!(out.contains("int foo"), "{out}");
        assert!(out.contains("\"bar\""), "{out}");
    }

    #[test]
    fn variadic_and_comma_swallow() {
        let out = pp("#define F(a, ...) g(a, ##__VA_ARGS__)\nF(1)\nF(1, 2, 3)\n");
        assert!(out.contains("g(1)"), "{out}");
        assert!(out.contains("g(1, 2, 3)"), "{out}");
    }

    #[test]
    fn conditionals() {
        let out = pp("#define A\n#if defined(A) && !defined(B)\nyes\n#else\nno\n#endif\n");
        assert!(out.contains("yes"), "{out}");
    }

    #[test]
    fn defined_with_spaces_and_multi_token_macro() {
        // `defined X` / `defined ( X )` must not expand X, even when X is a
        // macro that expands to several tokens (glibc's features.h relies on
        // `defined __extern_inline` in a long `&&` chain).
        let out = pp(
            "#define __extern_inline extern __inline\n\
             #if defined __extern_inline && ! defined __NO_INLINE__\n\
             yes\n\
             #else\n\
             no\n\
             #endif\n\
             #if defined ( __extern_inline )\n\
             paren\n\
             #endif\n",
        );
        assert!(out.contains("yes"), "{out}");
        assert!(out.contains("paren"), "{out}");
    }

    #[test]
    fn builtins_survive() {
        let out = pp("#define va_arg(ap, t) __builtin_va_arg(ap, t)\nx = va_arg(ap, int);\n");
        assert!(out.contains("__builtin_va_arg(ap, int)"), "{out}");
    }

    #[test]
    fn line_file() {
        let out = pp("x = __LINE__;\ny = __FILE__;\n");
        assert!(out.contains("x = 1;"), "{out}");
        assert!(out.contains("\"<source>\""), "{out}");
    }
}











