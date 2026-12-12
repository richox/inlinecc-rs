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

//! x86_64 Linux (SysV): variadic arguments follow the ordinary calling
//! convention, but a variadic call must set AL to the number of SSE
//! registers used — callers that leave it at zero make `printf` skip the
//! floating-point save area and `%f` reads garbage. Cranelift cannot set
//! AL, so each variadic callee gets a tiny stub that does before tail
//! jumping. `long double` is x87 80-bit.

use super::{decode_f80, encode_f80};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;

pub const LD_SIZE: u64 = 16;
pub const LD_ALIGN: u64 = 16;

/// SysV passes variadic arguments like named ones — floats stay floats
/// and land in the SSE registers, where printf's `%f` looks.
pub const VARIADIC_STACK_SLOTS: bool = false;

pub fn variadic_padding(_named: usize) -> usize {
    0
}

pub fn ld_from_f64_bits(bits: u64) -> [u8; 16] {
    encode_f80(bits)
}

#[allow(dead_code)] // platform interface
pub fn ld_to_f64_bits(bytes: &[u8]) -> u64 {
    decode_f80(bytes).to_bits()
}


/// `mov al, 8; movabs rax, <target>; jmp rax` — 16 bytes.
///
/// `mov al` must come first: after `movabs rax, <target>` it would
/// overwrite the low byte of the jump address. AL = 8 tells a SysV
/// variadic callee that all eight SSE registers hold arguments.
fn write_stub(buf: &mut [u8; 16], target: usize) {
    buf[0] = 0xb0;
    buf[1] = 8;
    buf[2] = 0x48;
    buf[3] = 0xb8;
    buf[4..12].copy_from_slice(&(target as u64).to_le_bytes());
    buf[12] = 0xff;
    buf[13] = 0xe0;
}

/// Stubs and the bump-allocated executable page they live in.
struct StubPage {
    page: *mut u8,
    next: usize,
    stubs: HashMap<usize, *const u8>,
}

// The stub page is written once at compile time and never freed; the map
// only ever grows. Safe to share: every mutation is under the mutex.
unsafe impl Send for StubPage {}

static STUBS: Mutex<Option<StubPage>> = Mutex::new(None);

unsafe extern "C" {
    fn mmap(
        addr: *mut c_void,
        len: usize,
        prot: i32,
        flags: i32,
        fd: i32,
        off: i64,
    ) -> *mut c_void;
}

/// Address of a stub that sets AL and jumps to `target` (see write_stub).
pub fn variadic_entry(target: *const u8) -> *const u8 {
    let key = target as usize;
    let mut guard = STUBS.lock().unwrap();
    let page = guard.get_or_insert_with(|| StubPage {
        page: std::ptr::null_mut(),
        next: 0,
        stubs: HashMap::new(),
    });
    if let Some(s) = page.stubs.get(&key) {
        return *s;
    }
    const PAGE: usize = 4096;
    const STUB: usize = 16;
    if page.page.is_null() || page.next + STUB > PAGE {
        // PROT_READ|PROT_WRITE|PROT_EXEC, MAP_PRIVATE|MAP_ANONYMOUS
        let p = unsafe {
            mmap(
                std::ptr::null_mut(),
                PAGE,
                7,
                0x22,
                -1,
                0,
            )
        };
        if p.is_null() || p as isize == -1 {
            panic!("mmap for variadic stubs failed");
        }
        page.page = p as *mut u8;
        page.next = 0;
    }
    let addr = unsafe { page.page.add(page.next) };
    let mut code = [0u8; STUB];
    write_stub(&mut code, key);
    unsafe {
        std::ptr::copy_nonoverlapping(code.as_ptr(), addr, STUB);
    }
    page.next += STUB;
    page.stubs.insert(key, addr as *const u8);
    addr as *const u8
}

/// SysV has no homogeneous-float-aggregate class (that is AAPCS64): an
/// aggregate up to 16 bytes travels as integer words, larger ones by
/// hidden pointer. Both sides of a call are JIT-compiled C here, so the
/// integer-word convention is self-consistent — the one divergence from
/// real SysV is a float aggregate handed to a non-JIT callee.
pub fn classify(size: u64, _hfa: Option<(usize, bool)>) -> super::ArgClass {
    use super::ArgClass;
    if size <= 16 {
        ArgClass::Direct {
            words: ((size + 7) / 8) as usize,
        }
    } else {
        ArgClass::Indirect
    }
}
