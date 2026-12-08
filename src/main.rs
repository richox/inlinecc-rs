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

//! CLI for the inlinecc library: read a C file, compile it, run `main` —
//! an ordinary compiled function — forward it the remaining arguments,
//! and forward its exit status.

use inlinecc::InlineCCEngine;
use std::error::Error;
use std::ffi::CString;
use std::path::Path;
use std::process::exit;

fn main() -> Result<(), Box<dyn Error>> {
    let mut includes = Vec::new();
    let mut source = None::<String>;
    let mut prog_args = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if source.is_none() && a == "-I" {
            includes.push(it.next().ok_or("-I needs a directory")?);
        } else if source.is_none() {
            source = Some(a);
        } else {
            // Everything after the source file is for the C program's
            // `main(argc, argv)`.
            prog_args.push(a);
        }
    }
    let path = source.ok_or("usage: inlinecc [-I dir] <file.c> [args…]")?;

    let text = std::fs::read_to_string(&path)?;
    let mut engine = InlineCCEngine::new()?;
    for dir in &includes {
        engine = engine.with_include(dir);
    }
    engine.compile_from(&text, &path)?;

    // `main` is an ordinary function; adapt to whichever of the three C
    // signatures it has and run it.
    let sig = engine.sig("main")?;
    let code = if sig.params >= 2 {
        let f = engine.get_fn::<extern "C" fn(i32, *const *const u8) -> i32>("main")?;
        // argv[0] is the program name: the source file's stem.
        let name = Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "a.out".to_string());
        let cstrs = std::iter::once(name)
            .chain(prog_args)
            .map(CString::new)
            .collect::<Result<Vec<_>, _>>()?;
        let mut argv: Vec<*const u8> = cstrs.iter().map(|c| c.as_ptr() as *const u8).collect();
        let argc = argv.len() as i32;
        argv.push(std::ptr::null());
        f.call(argc, argv.as_mut_ptr())
    } else if sig.returns_void {
        engine.get_fn::<extern "C" fn()>("main")?.call();
        0
    } else {
        engine.get_fn::<extern "C" fn() -> i32>("main")?.call()
    };
    exit(code)
}
