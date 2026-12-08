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

    #[repr(C)]
    #[derive(Debug)]
    struct Demo {
        a: i32,
        b: i32,
    }

    engine.compile(r#"
        typedef struct Demo {
            int a;
            int b;
        } Demo;

        Demo merge_demos(Demo demo1, Demo demo2) {
            Demo new_demo;
            new_demo.a = demo1.a * 1000 + demo2.a;
            new_demo.b = demo1.b * 1000 + demo2.b;
            return new_demo;
        }
        "#)?;
    let merge_demos_fn = engine.get_fn::<extern "C" fn(Demo, Demo) -> Demo>("merge_demos")?;

    let demo1 = Demo {
        a: 114,
        b: 1919,
    };
    let demo2 = Demo {
        a: 514,
        b: 810,
    };
    println!("input demo: {:?} {:?}", demo1, demo2);
    println!("merged demo: {:?}", merge_demos_fn.call(demo1, demo2));
    Ok(())
}

