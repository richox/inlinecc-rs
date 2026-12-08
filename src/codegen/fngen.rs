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

//! fngen — see the module docs in `codegen`.

use super::*;

pub(crate) enum Sym {
    Local { slot: StackSlot, ty: Ty },
    /// Variable-length array: `slot` holds the pointer to its heap block.
    Vla { slot: StackSlot, ty: Ty },
    /// Function-local `static`: a real data object, kept across calls.
    Data { id: cranelift_module::DataId, ty: Ty },
    Enum(i64),
}

pub(crate) struct LoopCtx {
    pub(crate) break_target: Block,
    pub(crate) continue_target: Block,
}

/// Loop or switch in nesting order. `break` targets the innermost frame;
/// `continue` targets the innermost loop, even through a switch.
pub(crate) enum Frame {
    Loop(LoopCtx),
    Switch(SwitchCtx),
}

pub(crate) struct SwitchCtx {
    pub(crate) break_target: Block,
    pub(crate) cases: HashMap<i64, Block>,
    pub(crate) default: Option<Block>,
}

/// Per-function code generator.
pub(crate) struct FnGen<'a> {
    pub(crate) bcx: FunctionBuilder<'a>,
    pub(crate) module: &'a mut JITModule,
        pub(crate) fn_sigs: &'a HashMap<String, (Ty, Vec<Ty>, bool)>,
    pub(crate) fn_ids: &'a HashMap<String, cranelift_module::FuncId>,
    pub(crate) globals: &'a HashMap<String, (cranelift_module::DataId, Ty)>,
    pub(crate) enum_consts: &'a HashMap<String, i64>,
    pub(crate) scopes: Vec<HashMap<String, Sym>>,
    pub(crate) frames: Vec<Frame>,
    /// Names defined in this unit; anything else is extern data.
    pub(crate) defined_data: &'a std::collections::HashSet<String>,
    /// label name -> block (created on first reference).
    pub(crate) labels: HashMap<String, Block>,
    pub(crate) defined_labels: std::collections::HashSet<String>,
    pub(crate) used_labels: std::collections::HashSet<String>,
    pub(crate) ret_ty: Ty,
    /// Hidden pointer for struct returns (first parameter).
    pub(crate) sret: Option<Value>,
    /// Hidden pointer to the anonymous-argument slots of a variadic
    /// definition (trailing parameter) — the value `va_start` produces.
    pub(crate) va_base: Option<Value>,
    /// Name of the function being compiled (for static-local symbols).
    pub(crate) fn_name: String,
    pub(crate) static_counter: usize,
    /// Current block already ends in a terminator.
    pub(crate) dead: bool,
}

impl<'a> FnGen<'a> {
    pub(crate) fn vty(&self, v: Value) -> types::Type {
        self.bcx.func.dfg.value_type(v)
    }

    /// Address of a file-scope object. Objects defined in this unit go
    /// through a relocation; extern ones load their dlsym'd address as an
    /// immediate — ADRP relocations cannot reach outside the JIT region.
    pub(crate) fn global_addr(&mut self, id: cranelift_module::DataId, name: &str) -> Result<Value> {
        if self.defined_data.contains(name) {
            let gv = self.module.declare_data_in_func(id, &mut self.bcx.func);
            Ok(self.bcx.ins().symbol_value(types::I64, gv))
        } else {
            let target =
                lookup_symbol(name).ok_or_else(|| format!("{name}: undefined symbol"))?;
            Ok(self.bcx.ins().iconst(types::I64, target as i64))
        }
    }

    pub(crate) fn new_slot(&mut self, ty: &Ty) -> StackSlot {
        self.new_slot_sized(ty.size().max(1) as u32)
    }

    /// Stack slot of an explicit byte size — an object whose flexible
    /// array member is initialized grows past `ty.size()` (GCC semantics).
    pub(crate) fn new_slot_sized(&mut self, size: u32) -> StackSlot {
        self.bcx.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            size,
            align_shift(size),
        ))
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<&Sym> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    pub(crate) fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    /// Drop the innermost scope, releasing its variable-length arrays
    /// (skipped on an early `return`: those leak, which is harmless here).
    pub(crate) fn pop_scope(&mut self) -> Result<()> {
        if let Some(scope) = self.scopes.pop() {
            for (_, sym) in scope {
                if let Sym::Vla { slot, .. } = sym {
                    if !self.dead {
                        let base = self.bcx.ins().stack_addr(types::I64, slot, 0);
                        let ptr = self.load_at(base, &Ty::Pointer(Box::new(Ty::Void)));
                        self.ext_call("free", &[ptr], None)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Call an external function with a fixed prototype (malloc/free).
    pub(crate) fn ext_call(
        &mut self,
        name: &str,
        args: &[Value],
        ret: Option<types::Type>,
    ) -> Result<Value> {
        let mut sig = self.module.make_signature();
        for a in args {
            sig.params.push(AbiParam::new(self.vty(*a)));
        }
        if let Some(r) = ret {
            sig.returns.push(AbiParam::new(r));
        }
        let fid = self
            .module
            .declare_function(name, Linkage::Import, &sig)
            .map_err(|e| format!("{name}: declare: {e}"))?;
        let fref = self.module.declare_func_in_func(fid, &mut self.bcx.func);
        let call = self.bcx.ins().call(fref, args);
        if ret.is_some() {
            Ok(self.bcx.inst_results(call)[0])
        } else {
            Ok(self.bcx.ins().iconst(types::I64, 0))
        }
    }

    /// Switch to `block` as the current insertion point (live).
    pub(crate) fn goto(&mut self, block: Block) {
        self.bcx.switch_to_block(block);
        self.dead = false;
    }

    /// Emit a jump to `block` unless the current block already has a
    /// terminator. Does NOT move the cursor — the caller does, since the
    /// destination may not be the right place to continue (or may already
    /// be filled).
    pub(crate) fn jump_if_live(&mut self, block: Block) {
        if !self.dead {
            self.bcx.ins().jump(block, &[] as &[BlockArg]);
        }
    }

    /// Block for a label, created on first use (forward `goto`).
    pub(crate) fn label_block(&mut self, name: &str) -> Block {
        if let Some(b) = self.labels.get(name) {
            return *b;
        }
        let b = self.bcx.create_block();
        self.labels.insert(name.to_string(), b);
        b
    }

    /// Continue unreachable code in a fresh block: C allows labels (and thus
    /// `goto` targets) inside syntactically dead regions.
    pub(crate) fn revive(&mut self) {
        if self.dead {
            let b = self.bcx.create_block();
            self.bcx.switch_to_block(b);
            self.dead = false;
        }
    }

    /// Move to `join` after branching to it from up to two arms. If every arm
    /// terminated, `join` is unreachable: give it an `unreachable` terminator.
    pub(crate) fn finish_join(&mut self, join: Block, any_live: bool) {
        if any_live {
            self.goto(join);
        } else {
            self.bcx.switch_to_block(join);
            self.bcx.ins().trap(ir::TrapCode::unwrap_user(1));
            self.dead = true;
        }
    }

    pub(crate) fn store_at(&mut self, addr: Value, val: Value, ty: &Ty) {
        let ct = ty.clif_type();
        let val = if self.vty(val) != ct {
            match (self.vty(val), ct) {
                (types::F64, types::F32) => self.bcx.ins().fdemote(types::F32, val),
                (types::F32, types::F64) => self.bcx.ins().fpromote(types::F64, val),
                (ft, tt) if ft.is_float() || tt.is_float() => {
                    panic!("store_at: mixed float/int {ft} -> {tt}")
                }
                _ => self.bcx.ins().ireduce(ct, val),
            }
        } else {
            val
        };
        self.bcx.ins().store(MemFlagsData::trusted(), val, addr, 0);
    }




    /// Store a `long double` constant into a slot.
    pub(crate) fn store_long_double_const(&mut self, addr: Value, v: f64) {
        let bytes = crate::os::ld_from_f64_bits(v.to_bits());
        let n = crate::os::LD_SIZE as usize;
        for (i, w) in bytes[0..n].chunks_exact(8).enumerate() {
            let word = i64::from_le_bytes(w.try_into().unwrap());
            let val = self.bcx.ins().iconst(types::I64, word);
            let p = if i == 0 {
                addr
            } else {
                self.bcx.ins().iadd_imm_s(addr, (i * 8) as i64)
            };
            self.bcx.ins().store(MemFlagsData::trusted(), val, p, 0);
        }
    }

    /// Store an I64 word into `bytes` bytes at `p` (8/4/2/1).
    pub(crate) fn store_word(&mut self, p: Value, w: Value, bytes: u64) {
        let (t, v) = match bytes {
            1 => (types::I8, self.bcx.ins().ireduce(types::I8, w)),
            2 => (types::I16, self.bcx.ins().ireduce(types::I16, w)),
            4 => (types::I32, self.bcx.ins().ireduce(types::I32, w)),
            _ => (types::I64, w),
        };
        let _ = t;
        self.bcx.ins().store(MemFlagsData::trusted(), v, p, 0);
    }

    /// Read a long double at `addr` as I64 words (its variadic stack
    /// representation).
    pub(crate) fn load_long_double(&mut self, addr: Value) -> Vec<Value> {
        (0..crate::os::LD_SIZE / 8)
            .map(|i| {
                let p = if i == 0 {
                    addr
                } else {
                    self.bcx.ins().iadd_imm_s(addr, (i * 8) as i64)
                };
                self.bcx.ins().load(types::I64, MemFlagsData::trusted(), p, 0)
            })
            .collect()
    }

    pub(crate) fn load_at(&mut self, addr: Value, ty: &Ty) -> Value {
        self.bcx
            .ins()
            .load(ty.clif_type(), MemFlagsData::trusted(), addr, 0)
    }

    // ---- expressions ---------------------------------------------------


    pub(crate) fn extend_to(&mut self, val: Value, ft: types::Type, tt: types::Type, signed: bool) -> Value {
        if ft == tt {
            return val;
        }
        if tt.bits() <= ft.bits() {
            return self.bcx.ins().ireduce(tt, val);
        }
        if signed {
            self.bcx.ins().sextend(tt, val)
        } else {
            self.bcx.ins().uextend(tt, val)
        }
    }

    /// Zero/one int from an i8 comparison result.
    pub(crate) fn bool_to_int(&mut self, c: Value) -> Value {
        self.bcx.ins().uextend(types::I32, c)
    }

    /// i8 boolean for branching: nonzero (NaN included) is true.
    pub(crate) fn truthy(&mut self, v: Value, ty: &Ty) -> Value {
        if ty.is_float() {
            let z = self.float_zero(self.vty(v));
            self.bcx.ins().fcmp(FloatCC::NotEqual, v, z)
        } else {
            let vt = self.vty(v);
            let z = self.bcx.ins().iconst(vt, 0);
            self.bcx.ins().icmp(IntCC::NotEqual, v, z)
        }
    }

    pub(crate) fn float_zero(&mut self, t: types::Type) -> Value {
        if t == types::F32 {
            self.bcx.ins().f32const(Ieee32::with_float(0.0))
        } else {
            self.bcx.ins().f64const(Ieee64::with_float(0.0))
        }
    }

    pub(crate) fn float_const(&mut self, t: types::Type, v: f64) -> Value {
        if t == types::F32 {
            self.bcx.ins().f32const(Ieee32::with_float(v as f32))
        } else {
            self.bcx.ins().f64const(Ieee64::with_float(v))
        }
    }

    /// Call libc memcpy: copy `n` bytes from `src` to `dst`.
    pub(crate) fn memcpy_to(&mut self, dst: Value, src: Value, n: u64) -> Result<()> {
        if n == 0 {
            return Ok(());
        }
        let mut sig = self.module.make_signature();
        sig.params.push(AbiParam::new(types::I64));
        sig.params.push(AbiParam::new(types::I64));
        sig.params.push(AbiParam::new(types::I64));
        let fid = self
            .module
            .declare_function("memcpy", Linkage::Import, &sig)
            .map_err(|e| format!("memcpy: declare: {e}"))?;
        let dst = self.extend_to(dst, self.vty(dst), types::I64, false);
        let src = self.extend_to(src, self.vty(src), types::I64, false);
        let size = self.bcx.ins().iconst(types::I64, n as i64);
        let fref = self.module.declare_func_in_func(fid, &mut self.bcx.func);
        self.bcx.ins().call(fref, &[dst, src, size]);
        Ok(())
    }

    /// Zero `n` bytes at `dst`.
    pub(crate) fn memset0(&mut self, dst: Value, n: u64) -> Result<()> {
        if n == 0 {
            return Ok(());
        }
        let dst = self.extend_to(dst, self.vty(dst), types::I64, false);
        let mut off = 0u64;
        while off + 8 <= n {
            let z = self.bcx.ins().iconst(types::I64, 0);
            let p = self.bcx.ins().iadd_imm_s(dst, off as i64);
            self.bcx.ins().store(MemFlagsData::trusted(), z, p, 0);
            off += 8;
        }
        while off < n {
            let z = self.bcx.ins().iconst(types::I8, 0);
            let p = self.bcx.ins().iadd_imm_s(dst, off as i64);
            self.bcx.ins().store(MemFlagsData::trusted(), z, p, 0);
            off += 1;
        }
        Ok(())
    }

    /// Emit a string literal as read-only data and return its address.
    pub(crate) fn string_addr(&mut self, bytes: Vec<u8>) -> Result<Value> {
        let data_id = self
            .module
            .declare_anonymous_data(false, false)
            .map_err(|e| format!("string data: {e}"))?;
        let mut data = DataDescription::new();
        data.define(bytes.into_boxed_slice());
        self.module
            .define_data(data_id, &data)
            .map_err(|e| format!("string data: {e}"))?;
        let gv = self.module.declare_data_in_func(data_id, &mut self.bcx.func);
        Ok(self.bcx.ins().symbol_value(types::I64, gv))
    }

    /// Address + type of an assignable expression.
    /// Base address and field of a `.`/`->` member access.
    pub(crate) fn member_field(
        &mut self,
        m: &Node<MemberExpression>,
    ) -> Result<(Value, crate::types::StructField)> {
        let (base_addr, base_ty) = match m.node.operator.node {
            MemberOperator::Direct => {
                let (v, t) = self.gen_expr(&m.node.expression)?;
                (v, t)
            }
            MemberOperator::Indirect => {
                let (v, t) = self.gen_expr(&m.node.expression)?;
                let pt = t.pointee();
                if !pt.is_aggregate() {
                    return Err("-> on non-struct pointer".into());
                }
                (v, pt)
            }
        };
        let f = base_ty.field(&m.node.identifier.node.name)?.clone();
        Ok((base_addr, f))
    }

    pub(crate) fn member_addr(&mut self, base: Value, f: &crate::types::StructField) -> Value {
        if f.offset == 0 {
            base
        } else {
            self.bcx.ins().iadd_imm_s(base, f.offset as i64)
        }
    }

    /// Load a bit-field: extract its bits from the storage unit and
    /// sign-/zero-extend to the field type.
    pub(crate) fn load_bitfield(
        &mut self,
        addr: Value,
        f: &crate::types::StructField,
    ) -> Result<(Value, Ty)> {
        let bit = f.bit.as_ref().expect("bit-field");
        let unit_ty = match bit.unit {
            1 => Ty::UChar,
            2 => Ty::UShort,
            4 => Ty::UInt,
            _ => Ty::ULong,
        };
        let raw = self.load_at(addr, &unit_ty);
        let mut v = self.extend_to(raw, self.vty(raw), types::I64, false);
        if bit.bit_off > 0 {
            v = self.bcx.ins().ushr_imm_s(v, bit.bit_off as i64);
        }
        let mask: u64 = if bit.width >= 64 {
            u64::MAX
        } else {
            (1u64 << bit.width) - 1
        };
        v = self.bcx.ins().band_imm_s(v, mask as i64);
        if bit.signed && bit.width < 64 {
            let sh = (64 - bit.width) as i64;
            v = self.bcx.ins().ishl_imm_s(v, sh);
            v = self.bcx.ins().sshr_imm_s(v, sh);
        }
        let ct = f.ty.clif_type();
        let v = if ct.bits() < 64 {
            self.bcx.ins().ireduce(ct, v)
        } else {
            v
        };
        Ok((v, f.ty.clone()))
    }

    /// Deposit a bit-field into its storage unit, leaving its neighbours
    /// untouched.
    pub(crate) fn store_bitfield(
        &mut self,
        addr: Value,
        f: &crate::types::StructField,
        val: Value,
    ) -> Result<()> {
        let bit = f.bit.as_ref().expect("bit-field");
        let unit_ty = match bit.unit {
            1 => Ty::UChar,
            2 => Ty::UShort,
            4 => Ty::UInt,
            _ => Ty::ULong,
        };
        let raw = self.load_at(addr, &unit_ty);
        let raw = self.extend_to(raw, self.vty(raw), types::I64, false);
        let mask: u64 = if bit.width >= 64 {
            u64::MAX
        } else {
            (1u64 << bit.width) - 1
        };
        let field_mask = mask << bit.bit_off;
        let cleared = self.bcx.ins().band_imm_s(raw, !(field_mask as i64));
        let mut v = self.extend_to(val, self.vty(val), types::I64, true);
        v = self.bcx.ins().band_imm_s(v, mask as i64);
        if bit.bit_off > 0 {
            v = self.bcx.ins().ishl_imm_s(v, bit.bit_off as i64);
        }
        let placed = self.bcx.ins().bor(cleared, v);
        let ct = unit_ty.clif_type();
        let placed = if ct.bits() < 64 {
            self.bcx.ins().ireduce(ct, placed)
        } else {
            placed
        };
        self.store_at(addr, placed, &unit_ty);
        Ok(())
    }

    pub(crate) fn gen_lvalue(&mut self, e: &Node<Expression>) -> Result<(Value, Ty)> {
        match &e.node {
            Expression::Identifier(id) => {
                let name = id.node.name.clone();
                match self.lookup(&name).map(sym_clone) {
                    Some(Sym::Local { slot, ty }) => {
                        let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
                        return Ok((addr, ty));
                    }
                    Some(Sym::Vla { slot, ty }) => {
                        let base = self.bcx.ins().stack_addr(types::I64, slot, 0);
                        let ptr = self.load_at(base, &Ty::Pointer(Box::new(Ty::Void)));
                        return Ok((ptr, ty));
                    }
                    Some(Sym::Data { id, ty }) => {
                        let gv = self.module.declare_data_in_func(id, &mut self.bcx.func);
                        let addr = self.bcx.ins().symbol_value(types::I64, gv);
                        return Ok((addr, ty));
                    }
                    _ => {}
                }
                if let Some((id, ty)) = self.globals.get(&name).cloned() {
                    let addr = self.global_addr(id, &name)?;
                    return Ok((addr, ty));
                }
                Err(format!("'{name}' is not an assignable location"))
            }
            Expression::Member(m) => {
                let (base_addr, f) = self.member_field(m)?;
                let addr = self.member_addr(base_addr, &f);
                Ok((addr, f.ty.clone()))
            }
            Expression::UnaryOperator(u)
                if matches!(u.node.operator.node, UnaryOperator::Indirection) =>
            {
                let (v, t) = self.gen_expr(&u.node.operand)?;
                Ok((v, t.pointee()))
            }
            Expression::BinaryOperator(b)
                if matches!(b.node.operator.node, BinaryOperator::Index) =>
            {
                self.gen_index_addr(&b.node.lhs, &b.node.rhs)
            }
            _ => Err("expression is not an lvalue".into()),
        }
    }

    pub(crate) fn gen_index_addr(
        &mut self,
        base: &Node<Expression>,
        idx: &Node<Expression>,
    ) -> Result<(Value, Ty)> {
        let (bval, bty) = self.gen_expr(base)?;
        let elem = bty.pointee();
        let esize = elem.size().max(1) as i64;
        let (ival, ity) = self.gen_expr(idx)?;
        let idx = self.extend_to(ival, ity.clif_type(), types::I64, ity.is_signed());
        let scaled = self.bcx.ins().imul_imm_s(idx, esize);
        let addr = self.bcx.ins().iadd(bval, scaled);
        Ok((addr, elem))
    }

    pub(crate) fn slot_addr(&mut self, slot: StackSlot) -> Value {
        self.bcx.ins().stack_addr(types::I64, slot, 0)
    }

    pub(crate) fn store_slot(&mut self, slot: StackSlot, val: Value, ty: &Ty) {
        let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
        self.store_at(addr, val, ty);
    }
}
