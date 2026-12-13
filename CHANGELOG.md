# Changelog

## 0.1.0 — 2026-12-13

First release.

### Features

- **Runtime dynamic C codegen.** Emit C source at runtime, JIT-compile it
  in-process with cranelift, and run it immediately — a janino-like API for
  Rust, plus a CLI for single files.
- **Seamless Rust ↔ C interop.** Call generated C from Rust and let C call
  back into Rust with plain `extern "C"` signatures, no glue code.
- **No external toolchain dependency.** Preprocess, parse, JIT and run all
  happen in-process: no system compiler, no subprocesses, no temporary
  files. The bundled minimal libc headers (`include/`) cover the standard
  library surface, `tests/c-monolithic/bzip2.c` included.
- **Cranelift optimizations.** Generated code runs close to native while
  compile time stays a fraction of LLVM's.

### C compatibility

- All test cases of [c-testsuite](https://github.com/c-testsuite/c-testsuite)
  pass (223 cases).
- Complete real-world programs run in-process — bzip2 1.0
  (`tests/c-monolithic/bzip2.c`) passes compress/decompress round-trips.

### Platforms

- aarch64 macOS
- aarch64 Linux
- x86_64 Linux

Other targets do not compile yet; the calling-convention code lives in
`src/os/`.
