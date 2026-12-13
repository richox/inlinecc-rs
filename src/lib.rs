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

//! inlinecc — a small C compiler: `crate::parser` parses the source, cranelift
//! JIT-compiles it, and the result runs in-process.
//!
//! Every C function — `main` included — is just a function: compile a
//! source string and call it through a typed handle.
//!
//! ```
//! let mut engine = inlinecc::InlineCCEngine::new().unwrap();
//! engine.compile("int add(int a, int b) { return a + b; }").unwrap();
//! let add = engine.get_fn::<extern "C" fn(i32, i32) -> i32>("add").unwrap();
//! assert_eq!(add.call(2, 3), 5);
//! ```

mod codegen;
mod os;
mod parser;
mod preprocessor;
mod types;


use std::path::PathBuf;

/// Library error.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Source-level error: syntax or semantics, with its location in the
    /// C source.
    #[error("{message} (line {line}, column {column})")]
    Syntax {
        message: String,
        line: usize,
        column: usize,
    },
    /// Runtime failure (JIT setup, linking, lookups).
    #[error("{message}")]
    Runtime { message: String },
    /// Filesystem or subprocess failure.
    #[error("io: {error}")]
    IO {
        #[from]
        error: std::io::Error,
    },
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Error::Runtime { message }
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Error::Runtime {
            message: message.to_string(),
        }
    }
}

/// Structure a parser syntax error for reporting.
fn syntax_error(se: crate::parser::SyntaxError) -> Error {
    let message = match se.message {
        Some(m) => format!("type error: {m}"),
        None => format!(
            "syntax error: unexpected token (expected {})",
            se.expected
                .iter()
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    Error::Syntax {
        message: format!("{}: {message}", se.file),
        line: se.line,
        column: se.column,
    }
}

/// Best-effort localization of a codegen error: `gen_expr` and friends
/// append `(at offset N)` with the byte offset in the preprocessed source;
/// turn that into a line/column against the source text.
fn localize(message: String, source: &str) -> Error {
    let tail = " (at offset ";
    if let Some(pos) = message.rfind(tail) {
        if let Some(end) = message[pos + tail.len()..].find(')') {
            if let Ok(offset) =
                message[pos + tail.len()..pos + tail.len() + end].parse::<usize>()
            {
                let loc = crate::parser::loc::get_location_for_offset(source, offset);
                let line = loc.line;
                let mut column = 1;
                for (i, ch) in source.char_indices() {
                    if i >= offset {
                        break;
                    }
                    if ch == '\n' {
                        column = 1;
                    } else {
                        column += 1;
                    }
                }
                return Error::Syntax {
                    message: format!("{}: {}", loc.file, &message[..pos]),
                    line,
                    column,
                };
            }
        }
    }
    Error::Runtime { message }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Signature summary of a compiled function.
#[derive(Debug, Clone)]
pub struct FnSig {
    /// Parameter count.
    pub params: usize,
    /// True for `void` returns.
    pub returns_void: bool,
}

/// Handle to a compiled C function. `F` is an `extern "C" fn` pointer type
/// matching the C signature; `call` is available for functions of up to
/// four parameters, anything else goes through `into_inner`.
pub struct JittedFn<F: Copy> {
    f: F,
}

impl<F: Copy> JittedFn<F> {
    /// The raw function pointer.
    pub fn into_inner(self) -> F {
        self.f
    }
}

impl<R> JittedFn<extern "C" fn() -> R> {
    pub fn call(&self) -> R {
        (self.f)()
    }
}

impl<A, R> JittedFn<extern "C" fn(A) -> R> {
    pub fn call(&self, a: A) -> R {
        (self.f)(a)
    }
}

impl<A, B, R> JittedFn<extern "C" fn(A, B) -> R> {
    pub fn call(&self, a: A, b: B) -> R {
        (self.f)(a, b)
    }
}

impl<A, B, C, R> JittedFn<extern "C" fn(A, B, C) -> R> {
    pub fn call(&self, a: A, b: B, c: C) -> R {
        (self.f)(a, b, c)
    }
}

impl<A, B, C, D, R> JittedFn<extern "C" fn(A, B, C, D) -> R> {
    pub fn call(&self, a: A, b: B, c: C, d: D) -> R {
        (self.f)(a, b, c, d)
    }
}

/// JIT compiler engine: compiles C translation units and hands out
/// callable handles to the functions they define.
pub struct InlineCCEngine {
    compiler: codegen::Compiler,
    includes: Vec<PathBuf>,
    units: u64,
}


impl InlineCCEngine {
    /// New engine, with cranelift's optimizations on. The bundled
    /// `include/` directory is always searched first so the minimal libc
    /// headers shadow the system ones.
    pub fn new() -> Result<Self> {
        Ok(InlineCCEngine {
            compiler: codegen::Compiler::new()?,
            includes: vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("include")],
            units: 0,
        })
    }

    /// Add a directory to the include search path (`-I`).
    pub fn with_include(mut self, dir: impl Into<PathBuf>) -> Self {
        self.includes.push(dir.into());
        self
    }

    /// Compile a C source string. May be called repeatedly; functions
    /// accumulate in the engine.
    /// Compile a C source string. May be called repeatedly; functions
    /// accumulate in the engine. The source goes through the built-in C
    /// preprocessor so `#include` and macros work.
    pub fn compile(&mut self, source: &str) -> Result<()> {
        self.compile_from(source, "<source>")
    }

    /// Like [`InlineCCEngine::compile`], with a file name for the source: `#include "…"`
    /// resolves relative to that file's directory.
    pub fn compile_from(&mut self, source: &str, name: &str) -> Result<()> {
        let preprocessed = self.preprocess(source, name)?;
        let parsed = crate::parser::parse_preprocessed(preprocessed)
            .map_err(|se| syntax_error(se))?;
        self.compiler
            .compile_unit(&parsed.unit)
            .map_err(|e| localize(e, &parsed.source))?;
        self.units += 1;
        Ok(())
    }

    /// Expand the source with the built-in C preprocessor:
    /// macros, conditionals and `#include` against the search path.
    fn preprocess(&self, source: &str, name: &str) -> Result<String> {
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        compile_error!("unsupported target: only macOS and Linux");
        let config = preprocessor::PreprocessorConfig::for_host();
        let config = config
            .with_include_dirs(self.includes.iter().map(|d| d.display().to_string()));
        preprocessor::process_named(source, name, &config).map_err(|e| Error::Runtime {
            message: format!("preprocessor: {e}"),
        })
    }

    /// Look up a compiled function. `F` must be an `extern "C" fn` pointer
    /// type matching the C signature.
    ///
    /// # Safety contract
    /// `F` is trusted, not checked: a signature that disagrees with the C
    /// prototype is undefined behavior. Use [`InlineCCEngine::sig`] to
    /// inspect the C side first if in doubt.
    pub fn get_fn<F: Copy>(&mut self, name: &str) -> Result<JittedFn<F>> {
        assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<*const u8>());
        let ptr = self
            .compiler
            .fn_ptr(name)?
            .ok_or_else(|| format!("no compiled function '{name}'"))?;
        let f: F = unsafe { std::mem::transmute_copy(&ptr) };
        Ok(JittedFn { f })
    }

    /// Signature summary of a compiled function.
    pub fn sig(&self, name: &str) -> Result<FnSig> {
        self.compiler
            .fn_sig(name)
            .map(|(params, returns_void)| FnSig {
                params,
                returns_void,
            })
.ok_or_else(|| Error::Runtime {
                message: format!("no compiled function '{name}'"),
            })
    }

    /// Register a Rust function so compiled C code can call it as an
    /// extern. `F` is an `extern "C" fn` pointer type; the C side must
    /// declare a matching prototype. Call this before `compile` — the JIT
    /// links extern names at compile time.
    ///
    /// # Safety contract
    /// The C declaration and `F` must agree on the ABI — a mismatch is
    /// undefined behavior, same as any other FFI boundary.
    pub fn register_fn<F: Copy>(&mut self, name: &str, f: F) -> Result<()> {
        if std::mem::size_of::<F>() != std::mem::size_of::<*const u8>() {
            return Err(Error::Runtime {
                message: format!(
                    "register_fn({name}): pass a function pointer, not a function item (cast it: f as extern \"C\" fn(..) -> ..)"
                ),
            });
        }
        if self.has_symbol(name) {
            return Err(Error::Runtime {
                message: format!("'{name}' is already compiled in this engine"),
            });
        }
        let ptr = unsafe { std::mem::transmute_copy::<F, *const u8>(&f) };
        codegen::register_symbol(name, ptr);
        Ok(())
    }

    /// Whether `name` was compiled in this engine.
    pub fn has_symbol(&self, name: &str) -> bool {
        self.compiler.has_fn(name)
    }

    /// Number of translation units compiled so far.
    pub fn units_compiled(&self) -> u64 {
        self.units
    }
}

