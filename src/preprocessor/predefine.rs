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

//! Predefined macros: target, compiler and standard.
//!
//! Compiler intrinsics the codegen lowers (`__builtin_va_*`,
//! `__builtin_expect`) are deliberately **not** stubbed here: they must
//! reach the parser as calls.

use std::collections::HashMap;

/// Compiler intrinsics the codegen actually lowers — the truth for
/// `__has_builtin`, and the reason these names are *not* stubbed to
/// empty macros above.
pub const SUPPORTED_BUILTINS: &[&str] = &[
    "__builtin_va_start",
    "__builtin_va_end",
    "__builtin_va_copy",
    "__builtin_va_arg",
    "__builtin_expect",
];

/// Which host this preprocessing targets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    MacOS,
    Linux,
}

/// The predefined macro table for a target.
pub fn predefined(target: Target) -> HashMap<String, String> {
    let mut m = HashMap::new();
    let mut def = |k: &str, v: &str| {
        m.insert(k.to_string(), v.to_string());
    };

    // Standard (C11 hosted).
    def("__STDC__", "1");
    def("__STDC_HOSTED__", "1");
    def("__STDC_VERSION__", "201112L");
    def("__STDC_UTF_16__", "1");
    def("__STDC_UTF_32__", "1");

    // Compiler: clang with GNU compatibility.
    def("__clang__", "1");
    def("__clang_major__", "17");
    def("__clang_minor__", "0");
    def("__clang_patchlevel__", "0");
    def("__GNUC__", "4");
    def("__GNUC_MINOR__", "2");
    def("__GNUC_PATCHLEVEL__", "1");

    // Architecture.
    match std::env::consts::ARCH {
        "x86_64" => {
            def("__x86_64__", "1");
            def("__amd64__", "1");
        }
        "aarch64" => {
            def("__aarch64__", "1");
            def("__arm64__", "1");
        }
        other => {
            let name = format!("__{other}__");
            def(&name, "1");
        }
    }
    def("__LP64__", "1");
    def("_LP64", "1");

    match target {
        Target::MacOS => {
            def("__APPLE__", "1");
            def("__MACH__", "1");
            def("TARGET_OS_MAC", "1");
            def("__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__", "140000");
        }
        Target::Linux => {
            def("__linux__", "1");
            def("__unix__", "1");
            def("__gnu_linux__", "1");
            def("_GNU_SOURCE", "1");
        }
    }
    m
}
