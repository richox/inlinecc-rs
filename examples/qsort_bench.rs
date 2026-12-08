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

//! Benchmark: sort 1M u64 with libc `qsort` through a Rust comparator
//! callback (JIT-registered), versus Rust's `sort_unstable`, 1000 rounds.
use inlinecc::InlineCCEngine;
use std::error::Error;
use std::time::{Duration, Instant};

const N: usize = 1_000_000;
const ITERS: u32 = 10;

fn main() -> Result<(), Box<dyn Error>> {
    let t = Instant::now();
    let mut engine = InlineCCEngine::new()?.with_include("./include");
    println!("engine init: {:.2}ms", t.elapsed().as_secs_f64() * 1e3);

    /// Mirror of the C `qsort_rec` in the JIT-compiled source: Lomuto
    /// partition, last-element pivot, same recursion.
    fn qsort_rust(a: &mut [u64]) {
        fn qsort_rust_rec(a: &mut [u64], lo: isize, hi: isize) {
            if lo >= hi {
                return;
            }
            let pivot = a[hi as usize];
            let mut i = lo - 1;
            for j in lo..hi {
                if a[j as usize] <= pivot {
                    i += 1;
                    a.swap(i as usize, j as usize);
                }
            }
            a.swap((i + 1) as usize, hi as usize);
            qsort_rust_rec(a, lo, i);
            qsort_rust_rec(a, i + 2, hi);
        }

        let n = a.len() as isize;
        if n > 1 {
            qsort_rust_rec(a, 0, n - 1);
        }
    }

    let t = Instant::now();
    engine.register_fn::<extern "C" fn(*const u64, *const u64) -> i32>("u64cmp", {
        extern "C" fn u64cmp(a: *const u64, b: *const u64) -> i32 {
            unsafe { (*a > *b) as i32 - (*a < *b) as i32 }
        }
        u64cmp
    })?;
    println!("register_fn: {:.2}ms", t.elapsed().as_secs_f64() * 1e3);

    let t = Instant::now();
    engine.compile(
        r#"
        #include <stdlib.h>
        #include <stdint.h>

        extern int u64cmp(const uint64_t* a, const uint64_t* b);

        void qsort_ints(uint64_t* array, size_t num_elems) {
            qsort(array, num_elems, sizeof(uint64_t), u64cmp);
        }
        "#,
    )?;

    engine.compile(
        r#"
        #include <stdint.h>

        #define SWAP_U64(x, y) do { \
            uint64_t z = x; \
            x = y; \
            y = z; \
        } while (0)

        static void qsort_rec(uint64_t* a, long lo, long hi) {
            if (lo >= hi) {
                return;
            }
            uint64_t pivot = a[hi];
            long i = lo - 1;
            for (long j = lo; j < hi; j++) {
                if (a[j] <= pivot) {
                    i++;
                    SWAP_U64(a[i], a[j]);
                }
            }
            SWAP_U64(a[i + 1], a[hi]);
            qsort_rec(a, lo, i);
            qsort_rec(a, i + 2, hi);
        }

        void qsort_c(uint64_t* array, size_t num_elems) {
            if (num_elems > 1) {
                qsort_rec(array, 0, (long) num_elems - 1);
            }
        }
        "#,
    )?;
    println!("jit compile: {:.2}ms", t.elapsed().as_secs_f64() * 1e3);

    let t = Instant::now();
    let qsort_ints = engine.get_fn::<extern "C" fn(*mut u64, usize)>("qsort_ints")?;
    let qsort_c = engine.get_fn::<extern "C" fn(*mut u64, usize)>("qsort_c")?;
    println!("link + get_fn: {:.2}ms", t.elapsed().as_secs_f64() * 1e3);

    // Fixed-seed data (LCG): the same input for both sides every round.
    let mut seed = 0x2545f4914f6cdd1du64;
    let data: Vec<u64> = (0..N)
        .map(|_| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u64
        })
        .collect();

    let mut buf = vec![0u64; N];
    let mut rbuf = vec![0u64; N];

    // Warm up the JIT and verify correctness once.
    buf.copy_from_slice(&data);
    qsort_ints.call(buf.as_mut_ptr(), N);
    assert!(buf.windows(2).all(|w| w[0] <= w[1]), "C sort failed");

    buf.copy_from_slice(&data);
    qsort_c.call(buf.as_mut_ptr(), N);
    assert!(buf.windows(2).all(|w| w[0] <= w[1]), "C quicksort failed");

    rbuf.copy_from_slice(&data);
    qsort_rust(&mut rbuf);
    assert_eq!(buf, rbuf, "rust quicksort differs from the C one");
    assert_eq!(buf, {
        let mut t = data.clone();
        t.sort_unstable();
        t
    });

    // Rounds are timed pure: restoring the input is outside the timer.
    let mut c_total = Duration::ZERO;
    for _ in 0..ITERS {
        buf.copy_from_slice(&data);
        let t = Instant::now();
        qsort_ints.call(buf.as_mut_ptr(), buf.len());
        c_total += t.elapsed();
    }

    let mut q_total = Duration::ZERO;
    for _ in 0..ITERS {
        buf.copy_from_slice(&data);
        let t = Instant::now();
        qsort_c.call(buf.as_mut_ptr(), buf.len());
        q_total += t.elapsed();
    }

    let mut r_total = Duration::ZERO;
    for _ in 0..ITERS {
        rbuf.copy_from_slice(&data);
        let t = Instant::now();
        qsort_rust(&mut rbuf);
        r_total += t.elapsed();
    }

    let ms = |d: Duration| d.as_secs_f64() * 1e3 / f64::from(ITERS);
    println!("n = {N}, rounds = {ITERS} (restore excluded from timings)");
    println!("InlineCC libc qsort + Rust cmp:  avg {:.2}ms", ms(c_total));
    println!("InlineCC C quicksort:            avg {:.2}ms", ms(q_total));
    println!("Rust quicksort (same algorithm): avg {:.2}ms", ms(r_total));
    assert!(buf.windows(2).all(|w| w[0] <= w[1]));
    Ok(())
}
