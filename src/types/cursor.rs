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

//! The initializer cursor: which subobject each initializer item fills.

use super::*;

/// Member cursor for aggregate initialization (C11 6.7.9p20). A brace list
/// item initializes one member whole; a bare item hitting an aggregate
/// elides braces and enters its first member — later bare items continue
/// inside it, spanning array elements as needed. A union is satisfied by
/// its first member.
#[derive(Clone)]
pub struct InitCursor {
    /// Outermost frame first.
    frames: Vec<Frame>,
}

#[derive(Clone)]
enum Frame {
    Members {
        list: Vec<StructField>,
        is_union: bool,
        index: usize,
        base: u64,
    },
    Array {
        elem: Box<Ty>,
        count: u64,
        index: u64,
        base: u64,
    },
}

impl InitCursor {
    pub fn new(ty: &Ty) -> Result<Self, String> {
        let frame = match ty {
            Ty::Struct(s) => {
                let info = s
                    .info()
                    .ok_or_else(|| format!("incomplete type '{}'", s.name))?;
                Frame::Members {
                    list: info.members.clone(),
                    is_union: info.is_union,
                    index: 0,
                    base: 0,
                }
            }
            Ty::Array(elem, n) => Frame::Array {
                elem: elem.clone(),
                count: *n,
                index: 0,
                base: 0,
            },
            // `int x = { 5 };` — a lone scalar slot.
            other => Frame::Members {
                list: vec![StructField {
                    name: String::new(),
                    ty: other.clone(),
                    offset: 0,
                    bit: None,
                }],
                is_union: false,
                index: 0,
                base: 0,
            },
        };
        Ok(InitCursor { frames: vec![frame] })
    }

    /// Top-level slots consumed so far (for sizing `T a[]`).
    pub fn top_index(&self) -> u64 {
        match &self.frames[0] {
            Frame::Members { index, .. } => *index as u64,
            Frame::Array { index, .. } => *index,
        }
    }

    /// Position just past the slot holding `off` (after a designator).
    pub fn advance_past(&mut self, off: u64) {
        let top = self.frames.first_mut().expect("cursor underflow");
        match top {
            Frame::Members {
                list, index, base, ..
            } => {
                let rel = off.saturating_sub(*base);
                let mut i = 0;
                for (k, m) in list.iter().enumerate() {
                    if m.offset <= rel {
                        i = k + 1;
                    } else {
                        break;
                    }
                }
                *index = i;
            }
            Frame::Array {
                elem,
                index,
                base, ..
            } => {
                let rel = off.saturating_sub(*base);
                *index = rel / elem.size().max(1) + 1;
            }
        }
    }

    /// Slot a string literal initializes: descend through struct members
    /// to the first array (or scalar), but never into an array's elements —
    /// a string fills a whole character array.
    pub fn next_string_slot(&mut self) -> Result<(u64, Ty), String> {
        loop {
            let (off, ty) = self.next_target(true)?;
            if let Ty::Struct(s) = ty.strip_qual() {
                if let Some(info) = s.info() {
                    self.frames.push(Frame::Members {
                        list: info.members.clone(),
                        is_union: info.is_union,
                        index: 0,
                        base: off,
                    });
                    continue;
                }
            }
            return Ok((off, ty));
        }
    }

    /// Whether a brace group for the next slot would be superfluous: the
    /// slot is a scalar, so the group's contents continue the enclosing
    /// sequence (GCC accepts this with a warning).
    pub fn next_is_scalar(&self) -> Result<bool, String> {
        let mut probe = self.clone();
        let (_, ty) = probe.next_target(true)?;
        Ok(!matches!(ty.strip_qual(), Ty::Struct(_) | Ty::Array(_, _)))
    }

    /// Offset and type of the subobject the next item initializes.
    /// `grouped` = the item is a brace list, so it targets an aggregate
    /// as a whole instead of eliding into its first member.
    pub fn next_target(&mut self, grouped: bool) -> Result<(u64, Ty), String> {
        loop {
            let exhausted = match self.frames.last().expect("cursor underflow") {
                Frame::Members { list, index, .. } => *index >= list.len(),
                Frame::Array {
                    count, index, ..
                } => {
                    // A zero-count array is a flexible member (or an unsized
                    // array being filled): it accepts as many items as come.
                    *count > 0 && *index >= *count
                }
            };
            if exhausted {
                if self.frames.len() == 1 {
                    return Err("excess elements in initializer".into());
                }
                self.frames.pop();
                continue;
            }
            let (off, slot_ty) = match self.frames.last_mut().expect("cursor underflow") {
                Frame::Members {
                    list,
                    is_union,
                    index,
                    base,
                } => {
                    let m = list[*index].clone();
                    *index += 1;
                    if *is_union {
                        // Only the first member of a union is initializable.
                        *index = list.len();
                    }
                    (*base + m.offset, m.ty)
                }
                Frame::Array {
                    elem,
                    index,
                    base,
                    ..
                } => {
                    let off = *base + *index * elem.size().max(1);
                    *index += 1;
                    (off, (**elem).clone())
                }
            };
            if !grouped {
                match &slot_ty {
                    Ty::Struct(inner) => {
                        if let Some(info) = inner.info() {
                            self.frames.push(Frame::Members {
                                list: info.members.clone(),
                                is_union: info.is_union,
                                index: 0,
                                base: off,
                            });
                            continue;
                        }
                    }
                    Ty::Array(elem, n) => {
                        self.frames.push(Frame::Array {
                            elem: elem.clone(),
                            count: *n,
                            index: 0,
                            base: off,
                        });
                        continue;
                    }
                    _ => {}
                }
            }
            return Ok((off, slot_ty));
        }
    }
}
