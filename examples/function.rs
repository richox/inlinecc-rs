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

use inlinecc::InlineCCEngine;
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut engine = InlineCCEngine::new()?.with_include("./include");

    extern "C" fn a() -> i32 {
        return 2;
    }

    extern "C" fn b() -> i32 {
        return 1;
    }

    engine.register_fn::<extern "C" fn() -> i32>("a", a)?;
    engine.register_fn::<extern "C" fn() -> i32>("b", b)?;
    engine.compile(
        r#"
        #include <stdbool.h>

        extern int a(void);
        extern int b(void);

        int compute_a_plus_or_minus_b(bool is_plus) {
            if (is_plus) {
                return a() + b();
            } else {
                return a() - b();
            }
        }
        "#,
    )?;
    let compute_a_plus_or_minus_b_fn =
        engine.get_fn::<extern "C" fn(bool) -> i32>("compute_a_plus_or_minus_b")?;

    println!("2 + 1 = {}", compute_a_plus_or_minus_b_fn.call(true));
    println!("2 - 1 = {}", compute_a_plus_or_minus_b_fn.call(false));
    Ok(())
}
