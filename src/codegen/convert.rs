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

//! Value conversion and the ABI split/rebuild of aggregate arguments.

use super::*;

impl<'a> FnGen<'a> {
    /// Split an aggregate at `addr` into its ABI pieces — integer words,
    /// float registers, or the address itself for the indirect class.
    /// The pieces match the slots `build_sig` declares, in order.
    pub(crate) fn abi_pieces(&mut self, addr: Value, ty: &Ty) -> Result<Vec<Value>> {
        use crate::os::ArgClass;
        let f64_width = ty.hfa().map(|(_, f64)| f64).unwrap_or(true);
        let class = ty
            .abi_class()
            .ok_or_else(|| "abi_pieces: not an aggregate".to_string())?;
        Ok(match class {
            ArgClass::Indirect => vec![addr],
            ArgClass::Direct { words } => {
                let size = ty.size();
                (0..words)
                    .map(|i| {
                        let p = if i == 0 {
                            addr
                        } else {
                            self.bcx.ins().iadd_imm_s(addr, (i * 8) as i64)
                        };
                        // A full-width load is safe inside the stack slot
                        // area; the stores below truncate to the real size.
                        let _ = size;
                        self.bcx.ins().load(types::I64, MemFlagsData::trusted(), p, 0)
                    })
                    .collect()
            }
            ArgClass::Hfa { n, f64: _ } => {
                let (t, esize) = if f64_width {
                    (types::F64, 8)
                } else {
                    (types::F32, 4)
                };
                (0..n)
                    .map(|i| {
                        let p = if i == 0 {
                            addr
                        } else {
                            self.bcx.ins().iadd_imm_s(addr, (i * esize) as i64)
                        };
                        self.bcx.ins().load(t, MemFlagsData::trusted(), p, 0)
                    })
                    .collect()
            }
        })
    }

    /// Reassemble ABI return pieces into a fresh slot; returns its address.
    pub(crate) fn abi_rebuild(&mut self, pieces: &[Value], ty: &Ty) -> Result<Value> {
        use crate::os::ArgClass;
        let slot = self.new_slot(ty);
        let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
        let f64_width = ty.hfa().map(|(_, f64)| f64).unwrap_or(true);
        let class = ty
            .abi_class()
            .ok_or_else(|| "abi_rebuild: not an aggregate".to_string())?;
        match class {
            ArgClass::Indirect => {
                return Err("abi_rebuild: indirect return".into());
            }
            ArgClass::Direct { words } => {
                let size = ty.size();
                for (i, w) in pieces.iter().enumerate().take(words) {
                    let p = if i == 0 {
                        addr
                    } else {
                        self.bcx.ins().iadd_imm_s(addr, (i * 8) as i64)
                    };
                    let rem = (size - (i as u64) * 8).min(8);
                    self.store_word(p, *w, rem);
                }
            }
            ArgClass::Hfa { n, f64: _ } => {
                let esize = if f64_width { 8 } else { 4 };
                for (i, w) in pieces.iter().enumerate().take(n) {
                    let p = if i == 0 {
                        addr
                    } else {
                        self.bcx.ins().iadd_imm_s(addr, (i * esize) as i64)
                    };
                    self.bcx.ins().store(MemFlagsData::trusted(), *w, p, 0);
                }
            }
        }
        Ok(addr)
    }

    /// Store ABI pieces (as produced by `abi_pieces`) into a slot.
    pub(crate) fn abi_store_pieces(&mut self, pieces: &[Value], addr: Value, ty: &Ty) -> Result<()> {
        use crate::os::ArgClass;
        let f64_width = ty.hfa().map(|(_, f64)| f64).unwrap_or(true);
        let class = ty
            .abi_class()
            .ok_or_else(|| "abi_store_pieces: not an aggregate".to_string())?;
        match class {
            ArgClass::Indirect => {
                let src = pieces[0];
                self.memcpy_to(addr, src, ty.size())?;
            }
            ArgClass::Direct { words } => {
                let size = ty.size();
                for (i, w) in pieces.iter().enumerate().take(words) {
                    let p = if i == 0 {
                        addr
                    } else {
                        self.bcx.ins().iadd_imm_s(addr, (i * 8) as i64)
                    };
                    let rem = (size - (i as u64) * 8).min(8);
                    self.store_word(p, *w, rem);
                }
            }
            ArgClass::Hfa { n, f64: _ } => {
                let esize = if f64_width { 8 } else { 4 };
                for (i, w) in pieces.iter().enumerate().take(n) {
                    let p = if i == 0 {
                        addr
                    } else {
                        self.bcx.ins().iadd_imm_s(addr, (i * esize) as i64)
                    };
                    self.bcx.ins().store(MemFlagsData::trusted(), *w, p, 0);
                }
            }
        }
        Ok(())
    }

    /// Convert `val` from `from` to `to`.
    pub(crate) fn convert(&mut self, val: Value, from: &Ty, to: &Ty) -> Result<Value> {
        if from == to {
            return Ok(val);
        }
        if from.is_aggregate() || to.is_aggregate() {
            // A cast between aggregates is a GNU extension in this suite;
            // values of aggregate type are addresses, so it is the identity.
            if from.is_aggregate() && to.is_aggregate() {
                return Ok(val);
            }
            return Err("cannot convert struct types".into());
        }
        if *to == Ty::Void {
            // `(void)x` — value discarded.
            return Ok(val);
        }
        if let Ty::Array(elem, _) = from {
            return self.convert(val, &Ty::Pointer(elem.clone()), to);
        }
        let ft = self.vty(val);
        let tt = to.clif_type();
        if ft == tt {
            return Ok(val);
        }
        if from.is_pointer_like() && to.is_pointer_like() {
            return Ok(val);
        }
        if from.is_float() && to.is_float() {
            return Ok(match (from, to) {
                (Ty::Float, Ty::Double) => self.bcx.ins().fpromote(types::F64, val),
                (Ty::Double, Ty::Float) => self.bcx.ins().fdemote(types::F32, val),
                _ => val,
            });
        }
        if to.is_float() && from.is_integer() {
            let tt = to.clif_type();
            return Ok(if from.is_signed() {
                self.bcx.ins().fcvt_from_sint(tt, val)
            } else {
                self.bcx.ins().fcvt_from_uint(tt, val)
            });
        }
        if from.is_float() && to.is_integer() {
            let tt = to.clif_type();
            return Ok(if to.is_signed() {
                self.bcx.ins().fcvt_to_sint(tt, val)
            } else {
                self.bcx.ins().fcvt_to_uint(tt, val)
            });
        }
        if from.is_float() && to.is_pointer_like() {
            let i = self.bcx.ins().fcvt_to_sint(types::I64, val);
            return Ok(i);
        }
        if from.is_pointer_like() && to.is_float() {
            return Ok(self
                .bcx
                .ins()
                .fcvt_from_sint(to.clif_type(), val));
        }
        if to.is_pointer_like() && from.is_integer() {
            return Ok(self.extend_to(val, ft, types::I64, from.is_signed()));
        }
        if from.is_pointer_like() && to.is_integer() {
            if tt.bits() < 64 {
                return Ok(self.bcx.ins().ireduce(tt, val));
            }
            return Ok(val);
        }
        if from.is_integer() && to.is_integer() {
            if tt.bits() > ft.bits() {
                return Ok(self.extend_to(val, ft, tt, from.is_signed()));
            } else if tt.bits() < ft.bits() {
                return Ok(self.bcx.ins().ireduce(tt, val));
            }
            return Ok(val);
        }
        Err(format!("cannot convert {from:?} to {to:?}"))
    }
}
