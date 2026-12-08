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

//! C parser: preprocessed C11 source to [`ast::TranslationUnit`].
//!
//! The input is the text produced by a C preprocessor: macros expanded,
//! `#include`s inlined. `#` linemarkers are accepted and skipped as
//! whitespace, and locations in [`SyntaxError`] refer to the
//! preprocessed text.

pub mod ast;
pub mod span;

mod astutil;
pub mod loc;
mod env;
mod grammar;
mod strings;

/// Result of a successful parse.
#[derive(Clone, Debug)]
pub struct Parse {
    /// Pre-processed source text
    pub source: String,
    /// Root of the abstract syntax tree
    pub unit: ast::TranslationUnit,
}

/// Syntax error during parsing.
#[derive(Debug, Clone)]
pub struct SyntaxError {
    /// Original source file (from linemarkers)
    pub file: String,
    /// Line number in the original source
    pub line: usize,
    /// Column number in the line
    pub column: usize,
    /// Tokens expected at the error location
    pub expected: Vec<&'static str>,
    /// Type-checking failure recorded by a lowering action, if the parse
    /// died on one (`expected` then holds its label).
    pub message: Option<String>,
}

/// Parse preprocessed C source (C11 with GNU and Clang extensions).
pub fn parse_preprocessed(source: String) -> Result<Parse, SyntaxError> {
    let env = env::Env::with_clang();
    match grammar::translation_unit(&source, &env) {
        Ok(unit) => Ok(Parse { source, unit }),
        Err(err) => Err(SyntaxError {
            file: loc::get_location_for_offset(&source, err.location.offset).file,
            line: loc::get_location_for_offset(&source, err.location.offset).line,
            column: err.location.column,
            expected: err.expected.tokens().collect(),
            message: env.error.borrow_mut().take(),
        }),
    }
}
