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

//! expr — see the module docs in `codegen`.

use super::*;

impl<'a> FnGen<'a> {

    /// Evaluate an expression. Recursive calls come back through here, so
    /// an error carries the offset of the innermost node involved.
    pub(crate) fn gen_expr(&mut self, e: &Node<Expression>) -> Result<(Value, Ty)> {
        self.gen_expr_inner(e).map_err(|m| {
            // Keep the innermost node's offset on the way out.
            if m.contains("(at offset ") {
                m
            } else {
                format!("{m} (at offset {})", e.span.start)
            }
        })
    }

    fn gen_expr_inner(&mut self, e: &Node<Expression>) -> Result<(Value, Ty)> {
        match &e.node {
            Expression::Constant(c) => match &c.node {
                Constant::Integer(i) => {
                    let ty = integer_type_of(i);
                    let v = ast::parse_integer(i)?;
                    Ok((self.bcx.ins().iconst(ty.clif_type(), v), ty))
                }
                Constant::Character(s) => {
                    let v = ast::parse_char(s);
                    Ok((self.bcx.ins().iconst(types::I32, v), Ty::Int))
                }
                Constant::Float(f) => {
                    let (v, is_f32) = ast::parse_float(f)?;
                    if is_f32 {
                        let c = self.bcx.ins().f32const(Ieee32::with_float(v as f32));
                        Ok((c, Ty::Float))
                    } else {
                        let c = self.bcx.ins().f64const(Ieee64::with_float(v));
                        Ok((c, Ty::Double))
                    }
                }
            },
            Expression::StringLiteral(sl) => {
                let bytes = string_bytes(&sl.node);
                let addr = self.string_addr(bytes)?;
                Ok((addr, Ty::Pointer(Box::new(Ty::Char))))
            }
            Expression::Identifier(id) => {
                let name = id.node.name.clone();
                if let Some(sym) = self.lookup(&name).map(sym_clone) {
                    return match sym {
                        Sym::Local { slot, ty } => {
                            let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
                            if ty.is_aggregate() || matches!(ty, Ty::Array(_, _)) {
                                Ok((addr, ty))
                            } else {
                                let v = self.load_at(addr, &ty);
                                Ok((v, ty))
                            }
                        }
                        Sym::Vla { slot, ty } => {
                            let base = self.bcx.ins().stack_addr(types::I64, slot, 0);
                            let ptr = self.load_at(base, &Ty::Pointer(Box::new(Ty::Void)));
                            Ok((ptr, ty))
                        }
                        Sym::Data { id, ty } => {
                            let gv = self.module.declare_data_in_func(id, &mut self.bcx.func);
                            let addr = self.bcx.ins().symbol_value(types::I64, gv);
                            if ty.is_aggregate() || matches!(ty, Ty::Array(_, _)) {
                                Ok((addr, ty))
                            } else {
                                let v = self.load_at(addr, &ty);
                                Ok((v, ty))
                            }
                        }
                        Sym::Enum(v) => {
                            Ok((self.bcx.ins().iconst(types::I32, v), Ty::Int))
                        }
                    };
                }
                if let Some(v) = self.enum_consts.get(&name).copied() {
                    return Ok((self.bcx.ins().iconst(types::I32, v), Ty::Int));
                }
                if let Some((id, ty)) = self.globals.get(&name).cloned() {
                    let addr = self.global_addr(id, &name)?;
                    return if ty.is_aggregate() || matches!(ty, Ty::Array(_, _)) {
                        Ok((addr, ty))
                    } else {
                        let v = self.load_at(addr, &ty);
                        Ok((v, ty))
                    };
                }
                if let Some(sig) = self.fn_sigs.get(&name).cloned() {
                    // Function designator: the address, typed as pointer to
                    // function. Works for externs too (`&fprintf`).
                    let fid = match self.fn_ids.get(&name).copied() {
                        Some(fid) => fid,
                        None => {
                            let fsig = build_sig(&self.module, &sig.0, &sig.1, sig.2);
                            self.module
                                .declare_function(&name, Linkage::Export, &fsig)
                                .map_err(|e| format!("{name}: declare: {e}"))?
                        }
                    };
                    // Functions outside this JIT are resolved at compile
                    // time: materializing their address with `func_addr`
                    // would be a far adrp, out of range when the JIT code
                    // lands more than ±2GB from the library.
                    if !self.fn_ids.contains_key(&name) {
                        if let Some(target) = lookup_symbol(&name) {
                            return Ok((
                                self.bcx.ins().iconst(types::I64, target as i64),
                                Ty::Pointer(Box::new(Ty::Func(Box::new(sig.0), sig.1, sig.2))),
                            ));
                        }
                    }
                    let fref = self.module.declare_func_in_func(fid, &mut self.bcx.func);
                    let addr = self.bcx.ins().func_addr(types::I64, fref);
                    return Ok((
                        addr,
                        Ty::Pointer(Box::new(Ty::Func(Box::new(sig.0), sig.1, sig.2))),
                    ));
                }
                Err(format!("unknown identifier '{name}'"))
            }
            Expression::VaArg(v) => {
                // va_arg(ap, T): load T from *ap, then advance ap one slot.
                let target = v.node.ty.clone();
                if target.is_aggregate() {
                    // In-unit convention (see gen_user_variadic_call):
                    // aggregates occupy consecutive 8-byte-aligned slots
                    // by value. Copy one out and advance past it.
                    let (ap_addr, ap_ty) = self.gen_lvalue(&v.node.va_list)?;
                    let ptr = self.load_at(ap_addr, &ap_ty);
                    let size = target.size();
                    let slot = self.new_slot(&target);
                    let dst = self.bcx.ins().stack_addr(types::I64, slot, 0);
                    self.memcpy_to(dst, ptr, size)?;
                    let nptr = self
                        .bcx
                        .ins()
                        .iadd_imm_s(ptr, align_up(size, 8) as i64);
                    self.store_at(ap_addr, nptr, &ap_ty);
                    return Ok((dst, target));
                }
                let (ap_addr, ap_ty) = self.gen_lvalue(&v.node.va_list)?;
                let ptr = self.load_at(ap_addr, &ap_ty);
                let val = if target.is_float() {
                    let d = self.bcx.ins().load(types::F64, MemFlagsData::trusted(), ptr, 0);
                    match target {
                        Ty::Float => self.bcx.ins().fdemote(types::F32, d),
                        _ => d,
                    }
                } else {
                    let raw = self.bcx.ins().load(types::I64, MemFlagsData::trusted(), ptr, 0);
                    let ct = target.clif_type();
                    if ct.bits() < 64 {
                        self.extend_to(raw, types::I64, ct, target.is_signed())
                    } else {
                        raw
                    }
                };
                let nptr = self.bcx.ins().iadd_imm_s(ptr, 8);
                self.store_at(ap_addr, nptr, &ap_ty);
                Ok((val, target))
            }
            Expression::CompoundLiteral(cl) => {
                let ty = cl.node.ty.clone();
                let slot = self.new_slot(&ty);
                let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
                self.memset0(addr, ty.size())?;
                self.gen_fill(addr, &ty, &cl.node.initializer_list)?;
                return Ok((addr, ty));
            }
            Expression::Member(m) => {
                let (base, f) = self.member_field(m)?;
                let addr = self.member_addr(base, &f);
                if f.bit.is_some() {
                    return self.load_bitfield(addr, &f);
                }
                if f.ty.is_aggregate() || matches!(f.ty, Ty::Array(_, _)) {
                    Ok((addr, f.ty.clone()))
                } else {
                    let v = self.load_at(addr, &f.ty);
                    Ok((v, f.ty.clone()))
                }
            }
            Expression::UnaryOperator(u) => self.gen_unary(&u.node),
            Expression::BinaryOperator(b) => self.gen_binary(&b.node),
            Expression::Conditional(c) => self.gen_ternary(&c.node),
            Expression::Call(c) => self.gen_call(&c.node),
            Expression::Cast(c) => {
                let to = c.node.ty.clone();
                let (val, from) = self.gen_expr(&c.node.expression)?;
                let val = self.convert(val, &from, &to)?;
                Ok((val, to))
            }
            Expression::Comma(list) => {
                let mut last = None;
                for item in list.iter() {
                    last = Some(self.gen_expr(item)?);
                }
                last.ok_or_else(|| "empty comma expression".to_string())
            }
            Expression::SizeOfTy(s) => {
                let t = s.node.0.clone();
                Ok((
                    self.bcx.ins().iconst(types::I64, t.size() as i64),
                    Ty::ULong,
                ))
            }
            Expression::SizeOfVal(s) => {
                let t = self.expr_type(&s.node.0)?;
                Ok((
                    self.bcx.ins().iconst(types::I64, t.size() as i64),
                    Ty::ULong,
                ))
            }
            Expression::GenericSelection(g) => {
                // C11 6.5.1.1: the control expression's type picks the
                // association; the control expression is not evaluated.
                let e = self.generic_pick(&g.node)?;
                self.gen_expr(e)
            }
            // GNU statement expression `({ …; value; })`: the value is that
            // of the trailing expression statement.
            Expression::Statement(s) => match &s.node {
                Statement::Compound(items) => match self.gen_block_items(items)? {
                    Some(v) => Ok(v),
                    None => {
                        // No trailing expression (e.g. a suppressed arm);
                        // the value is undefined — emit a zero, but not
                        // into a block the statement list already left dead.
                        self.revive();
                        Ok((self.bcx.ins().iconst(types::I32, 0), Ty::Int))
                    }
                },
                _ => Err("statement expression must be a compound".into()),
            },
            other => Err(format!("unsupported expression: {other:?}")),
        }
    }

    pub(crate) fn gen_unary(&mut self, u: &UnaryOperatorExpression) -> Result<(Value, Ty)> {
        match u.operator.node {
            UnaryOperator::Plus => {
                let (v, ot) = self.gen_expr(&u.operand)?;
                let t = ot.promote();
                let v = self.convert(v, &ot, &t)?;
                Ok((v, t))
            }
            UnaryOperator::Minus => {
                let (v, ot) = self.gen_expr(&u.operand)?;
                if ot.is_float() {
                    return Ok((self.bcx.ins().fneg(v), ot.promote()));
                }
                let t = ot.promote();
                let v = self.convert(v, &ot, &t)?;
                Ok((self.bcx.ins().ineg(v), t))
            }
            UnaryOperator::Complement => {
                let (v, ot) = self.gen_expr(&u.operand)?;
                if ot.is_float() {
                    return Err("invalid argument to '~'".into());
                }
                let t = ot.promote();
                let v = self.convert(v, &ot, &t)?;
                Ok((self.bcx.ins().bnot(v), t))
            }
            UnaryOperator::Negate => {
                // `!x` is 1 iff x == 0 (NaN is truthy, so !NaN == 0).
                let (v, vt2) = self.gen_expr(&u.operand)?;
                let c = if vt2.is_float() {
                    let z = self.float_zero(self.vty(v));
                    self.bcx.ins().fcmp(FloatCC::Equal, v, z)
                } else {
                    let vt = self.vty(v);
                    let z = self.bcx.ins().iconst(vt, 0);
                    self.bcx.ins().icmp(IntCC::Equal, v, z)
                };
                Ok((self.bool_to_int(c), Ty::Int))
            }
            UnaryOperator::Address => {
                // &f for a function f is the function pointer itself
                // (C11 6.5.3.2p3) — not an lvalue fetch. Objects shadow.
                if let Expression::Identifier(id) = &u.operand.node {
                    let name = id.node.name.clone();
                    if (self.fn_ids.contains_key(&name) || self.fn_sigs.contains_key(&name))
                        && self.lookup(&name).is_none()
                        && !self.globals.contains_key(&name)
                    {
                        return self.gen_expr(&u.operand);
                    }
                }
                let (addr, ty) = self.gen_lvalue(&u.operand)?;
                Ok((addr, Ty::Pointer(Box::new(ty))))
            }
            UnaryOperator::Indirection => {
                let (v, t) = self.gen_expr(&u.operand)?;
                let pointee = t.pointee();
                if pointee == Ty::Void {
                    return Err("cannot dereference void*".into());
                }
                // A function designator stays an address — `*fp` == `fp` —
                // and arrays decay to a pointer to their first element.
                if matches!(pointee, Ty::Func(..) | Ty::Array(_, _)) {
                    return Ok((v, Ty::Pointer(Box::new(pointee))));
                }
                // Dereferencing a struct pointer is the struct's address.
                if pointee.is_aggregate() {
                    return Ok((v, pointee));
                }
                let loaded = self.load_at(v, &pointee);
                Ok((loaded, pointee))
            }
            UnaryOperator::PreIncrement => self.gen_incdec(&u.operand, true, true),
            UnaryOperator::PreDecrement => self.gen_incdec(&u.operand, true, false),
            UnaryOperator::PostIncrement => self.gen_incdec(&u.operand, false, true),
            UnaryOperator::PostDecrement => self.gen_incdec(&u.operand, false, false),
        }
    }

    pub(crate) fn gen_incdec(
        &mut self,
        operand: &Node<Expression>,
        pre: bool,
        add: bool,
    ) -> Result<(Value, Ty)> {
        let (addr, ty) = self.gen_lvalue(operand)?;
        let old = self.load_at(addr, &ty);
        let new = if ty.is_float() {
            let one = self.float_const(self.vty(old), 1.0);
            if add {
                self.bcx.ins().fadd(old, one)
            } else {
                self.bcx.ins().fsub(old, one)
            }
        } else {
            let step = match &ty {
                Ty::Pointer(p) => p.size().max(1) as i64,
                _ => 1,
            };
            if add {
                self.bcx.ins().iadd_imm_s(old, step)
            } else {
                self.bcx.ins().iadd_imm_s(old, -step)
            }
        };
        self.store_at(addr, new, &ty);
        Ok(if pre { (new, ty) } else { (old, ty) })
    }

    /// C11 6.5.1.1: select the association matching the control
    /// expression's type (top-level qualifiers ignored). A string literal
    /// control has type `char *`. The chosen expression is the result.
    pub(crate) fn generic_pick<'g>(
        &mut self,
        g: &'g GenericSelection,
    ) -> Result<&'g Node<Expression>> {
        let ctrl = if matches!(&g.expression.node, Expression::StringLiteral(_)) {
            Ty::Pointer(Box::new(Ty::Char))
        } else {
            self.expr_type(&g.expression)?
        };
        let mut fallback = None;
        for a in &g.associations {
            match &a.node {
                GenericAssociation::Type(t) => {
                    let assoc = &t.node.ty;
                    if ctrl.strip_qual() == assoc.strip_qual() {
                        return Ok(&t.node.expression);
                    }
                }
                GenericAssociation::Default(d) => {
                    if fallback.is_none() {
                        fallback = Some(&**d as &Node<Expression>);
                    }
                }
            }
        }
        fallback.ok_or_else(|| "_Generic: no matching association".to_string())
    }

    pub(crate) fn gen_ternary(&mut self, c: &ConditionalExpression) -> Result<(Value, Ty)> {
        let slot_ty = self.expr_type(&c.then_expression)?;
        let slot = self.new_slot(&slot_ty);

        let (cond, cty) = self.gen_expr(&c.condition)?;
        let cond = self.truthy(cond, &cty);
        let then_b = self.bcx.create_block();
        let else_b = self.bcx.create_block();
        let join_b = self.bcx.create_block();
        self.bcx
            .ins()
            .brif(cond, then_b, &[] as &[BlockArg], else_b, &[] as &[BlockArg]);

        self.goto(then_b);
        let (tv, tty) = self.gen_expr(&c.then_expression)?;
        // The arm may have ended in dead code (statement expression with
        // goto/infinite loop); keep its value ops off terminated blocks.
        self.revive();
        if slot_ty.is_aggregate() {
            let dst = self.slot_addr(slot);
            self.memcpy_to(dst, tv, slot_ty.size())?;
        } else {
            let tv = self.convert(tv, &tty, &slot_ty)?;
            self.store_slot(slot, tv, &slot_ty);
        }
        self.jump_if_live(join_b);

        self.goto(else_b);
        let (ev, ety) = self.gen_expr(&c.else_expression)?;
        self.revive();
        if slot_ty.is_aggregate() {
            let dst = self.slot_addr(slot);
            self.memcpy_to(dst, ev, slot_ty.size())?;
        } else {
            let ev = self.convert(ev, &ety, &slot_ty)?;
            self.store_slot(slot, ev, &slot_ty);
        }
        self.jump_if_live(join_b);

        self.goto(join_b);
        let addr = self.slot_addr(slot);
        if slot_ty.is_aggregate() {
            return Ok((addr, slot_ty));
        }
        let v = self.load_at(addr, &slot_ty);
        Ok((v, slot_ty))
    }

    pub(crate) fn gen_binary(&mut self, b: &BinaryOperatorExpression) -> Result<(Value, Ty)> {
        use BinaryOperator::*;
        let op = b.operator.node.clone();
        match op {
            Assign => {
                if let Expression::Member(m) = &b.lhs.node {
                    let (base, f) = self.member_field(m)?;
                    if f.bit.is_some() {
                        let addr = self.member_addr(base, &f);
                        let (val, vty) = self.gen_expr(&b.rhs)?;
                        let val = self.convert(val, &vty, &f.ty)?;
                        self.store_bitfield(addr, &f, val)?;
                        return Ok((val, f.ty.clone()));
                    }
                }
                let (addr, ty) = self.gen_lvalue(&b.lhs)?;
                let (val, vty) = self.gen_expr(&b.rhs)?;
                if ty.is_aggregate() {
                    if !vty.is_aggregate() {
                        return Err("cannot convert to struct".into());
                    }
                    self.memcpy_to(addr, val, ty.size())?;
                    return Ok((addr, ty));
                }
                let val = self.convert(val, &vty, &ty)?;
                self.store_at(addr, val, &ty);
                return Ok((val, ty));
            }
            AssignPlus | AssignMinus | AssignMultiply | AssignDivide | AssignModulo
            | AssignShiftLeft | AssignShiftRight | AssignBitwiseAnd | AssignBitwiseXor
            | AssignBitwiseOr => {
                if let Expression::Member(m) = &b.lhs.node {
                    let (base, f) = self.member_field(m)?;
                    if f.bit.is_some() {
                        let addr = self.member_addr(base, &f);
                        let (old, _) = self.load_bitfield(addr, &f)?;
                        let (rval, rty) = self.gen_expr(&b.rhs)?;
                        let bin_op = match op {
                            AssignPlus => Plus,
                            AssignMinus => Minus,
                            AssignMultiply => Multiply,
                            AssignDivide => Divide,
                            AssignModulo => Modulo,
                            AssignShiftLeft => ShiftLeft,
                            AssignShiftRight => ShiftRight,
                            AssignBitwiseAnd => BitwiseAnd,
                            AssignBitwiseXor => BitwiseXor,
                            AssignBitwiseOr => BitwiseOr,
                            _ => unreachable!(),
                        };
                        let (val, _) =
                            self.apply_binary(bin_op, old, &f.ty, rval, &rty)?;
                        let val = self.convert(val, &rty, &f.ty)?;
                        self.store_bitfield(addr, &f, val)?;
                        return Ok((val, f.ty.clone()));
                    }
                }
                let (addr, ty) = self.gen_lvalue(&b.lhs)?;
                let old = self.load_at(addr, &ty);
                let (rval, rty) = self.gen_expr(&b.rhs)?;
                let bin_op = match op {
                    AssignPlus => Plus,
                    AssignMinus => Minus,
                    AssignMultiply => Multiply,
                    AssignDivide => Divide,
                    AssignModulo => Modulo,
                    AssignShiftLeft => ShiftLeft,
                    AssignShiftRight => ShiftRight,
                    AssignBitwiseAnd => BitwiseAnd,
                    AssignBitwiseXor => BitwiseXor,
                    AssignBitwiseOr => BitwiseOr,
                    _ => unreachable!(),
                };
                let (val, rty) = self.apply_binary(bin_op, old, &ty, rval, &rty)?;
                let val = self.convert(val, &rty, &ty)?;
                self.store_at(addr, val, &ty);
                return Ok((val, ty));
            }
            LogicalAnd | LogicalOr => return self.gen_logical(op, &b.lhs, &b.rhs),
            Index => {
                let (addr, elem) = self.gen_index_addr(&b.lhs, &b.rhs)?;
                if elem.is_aggregate() || matches!(elem, Ty::Array(_, _)) {
                    return Ok((addr, elem));
                }
                let v = self.load_at(addr, &elem);
                return Ok((v, elem));
            }
            _ => {}
        }
        let (lv, lt) = self.gen_expr(&b.lhs)?;
        let (rv, rt) = self.gen_expr(&b.rhs)?;
        self.apply_binary(op, lv, &lt, rv, &rt)
    }

    /// Floating arithmetic and comparisons.
    pub(crate) fn apply_float_binary(
        &mut self,
        op: BinaryOperator,
        lv: Value,
        lt: &Ty,
        rv: Value,
        rt: &Ty,
    ) -> Result<(Value, Ty)> {
        use BinaryOperator::*;
        if lt.is_pointer_like() || rt.is_pointer_like() {
            return Err("invalid operands to binary expression".into());
        }
        let ty = Ty::common(lt, rt)?;
        let l = self.convert(lv, lt, &ty)?;
        let r = self.convert(rv, rt, &ty)?;
        let v = match op {
            Plus => self.bcx.ins().fadd(l, r),
            Minus => self.bcx.ins().fsub(l, r),
            Multiply => self.bcx.ins().fmul(l, r),
            Divide => self.bcx.ins().fdiv(l, r),
            Modulo => return Err("invalid operands to '%'".into()),
            BitwiseAnd | BitwiseOr | BitwiseXor | ShiftLeft | ShiftRight => {
                return Err("invalid operands to binary expression".into())
            }
            Less | Greater | LessOrEqual | GreaterOrEqual | Equals | NotEquals => {
                let cc = match op {
                    Less => FloatCC::LessThan,
                    Greater => FloatCC::GreaterThan,
                    LessOrEqual => FloatCC::LessThanOrEqual,
                    GreaterOrEqual => FloatCC::GreaterThanOrEqual,
                    Equals => FloatCC::Equal,
                    _ => FloatCC::NotEqual, // C `!=` is true for NaN
                };
                let c = self.bcx.ins().fcmp(cc, l, r);
                return Ok((self.bool_to_int(c), Ty::Int));
            }
            _ => return Err(format!("unsupported binary op {op:?}")),
        };
        Ok((v, ty))
    }

    pub(crate) fn apply_binary(
        &mut self,
        op: BinaryOperator,
        lv: Value,
        lt: &Ty,
        rv: Value,
        rt: &Ty,
    ) -> Result<(Value, Ty)> {
        use BinaryOperator::*;
        if lt.is_float() || rt.is_float() {
            return self.apply_float_binary(op, lv, lt, rv, rt);
        }
        match op {
            Less | Greater | LessOrEqual | GreaterOrEqual | Equals | NotEquals => {
                if lt.is_pointer_like() || rt.is_pointer_like() {
                    let l = self.extend_to(lv, self.vty(lv), types::I64, false);
                    let r = self.extend_to(rv, self.vty(rv), types::I64, false);
                    let cc = match op {
                        Less => IntCC::UnsignedLessThan,
                        Greater => IntCC::UnsignedGreaterThan,
                        LessOrEqual => IntCC::UnsignedLessThanOrEqual,
                        GreaterOrEqual => IntCC::UnsignedGreaterThanOrEqual,
                        Equals => IntCC::Equal,
                        _ => IntCC::NotEqual,
                    };
                    let c = self.bcx.ins().icmp(cc, l, r);
                    return Ok((self.bool_to_int(c), Ty::Int));
                }
                let ty = Ty::common(lt, rt)?;
                let l = self.convert(lv, lt, &ty)?;
                let r = self.convert(rv, rt, &ty)?;
                let signed = ty.is_signed();
                let cc = match op {
                    Less if signed => IntCC::SignedLessThan,
                    Less => IntCC::UnsignedLessThan,
                    Greater if signed => IntCC::SignedGreaterThan,
                    Greater => IntCC::UnsignedGreaterThan,
                    LessOrEqual if signed => IntCC::SignedLessThanOrEqual,
                    LessOrEqual => IntCC::UnsignedLessThanOrEqual,
                    GreaterOrEqual if signed => IntCC::SignedGreaterThanOrEqual,
                    GreaterOrEqual => IntCC::UnsignedGreaterThanOrEqual,
                    Equals => IntCC::Equal,
                    _ => IntCC::NotEqual,
                };
                let c = self.bcx.ins().icmp(cc, l, r);
                Ok((self.bool_to_int(c), Ty::Int))
            }
            Plus | Minus => {
                if lt.is_pointer_like() && rt.is_integer() {
                    let esize = lt.pointee().size().max(1) as i64;
                    let idx = self.extend_to(rv, self.vty(rv), types::I64, true);
                    let scaled = self.bcx.ins().imul_imm_s(idx, esize);
                    let base = self.extend_to(lv, self.vty(lv), types::I64, false);
                    let r = if op == Plus {
                        self.bcx.ins().iadd(base, scaled)
                    } else {
                        self.bcx.ins().isub(base, scaled)
                    };
                    return Ok((r, lt.clone()));
                }
                if rt.is_pointer_like() && lt.is_integer() && op == Plus {
                    return self.apply_binary(Plus, rv, rt, lv, lt);
                }
                if lt.is_pointer_like() && rt.is_pointer_like() && op == Minus {
                    let esize = lt.pointee().size().max(1) as i64;
                    let l = self.extend_to(lv, self.vty(lv), types::I64, false);
                    let r = self.extend_to(rv, self.vty(rv), types::I64, false);
                    let diff = self.bcx.ins().isub(l, r);
                    return if esize == 1 {
                        Ok((diff, Ty::Long))
                    } else {
                        Ok((self.bcx.ins().sdiv_imm_s(diff, esize), Ty::Long))
                    };
                }
                let ty = Ty::common(lt, rt)?;
                let l = self.convert(lv, lt, &ty)?;
                let r = self.convert(rv, rt, &ty)?;
                let v = if op == Plus {
                    self.bcx.ins().iadd(l, r)
                } else {
                    self.bcx.ins().isub(l, r)
                };
                Ok((v, ty))
            }
            Multiply | Divide | Modulo | BitwiseAnd | BitwiseOr | BitwiseXor => {
                let ty = Ty::common(lt, rt)?;
                let l = self.convert(lv, lt, &ty)?;
                let r = self.convert(rv, rt, &ty)?;
                let signed = ty.is_signed();
                let v = match op {
                    Multiply => self.bcx.ins().imul(l, r),
                    Divide if signed => self.bcx.ins().sdiv(l, r),
                    Divide => self.bcx.ins().udiv(l, r),
                    Modulo if signed => self.bcx.ins().srem(l, r),
                    Modulo => self.bcx.ins().urem(l, r),
                    BitwiseAnd => self.bcx.ins().band(l, r),
                    BitwiseOr => self.bcx.ins().bor(l, r),
                    _ => self.bcx.ins().bxor(l, r),
                };
                Ok((v, ty))
            }
            ShiftLeft | ShiftRight => {
                let ty = lt.promote();
                let l = self.convert(lv, lt, &ty)?;
                let r = self.convert(rv, rt, &ty)?;
                let v = match op {
                    ShiftLeft => self.bcx.ins().ishl(l, r),
                    ShiftRight if ty.is_signed() => self.bcx.ins().sshr(l, r),
                    ShiftRight => self.bcx.ins().ushr(l, r),
                    _ => unreachable!(),
                };
                Ok((v, ty))
            }
            _ => Err(format!("unsupported binary op {op:?}")),
        }
    }

    /// Short-circuit && and || producing int 0/1.
    pub(crate) fn gen_logical(
        &mut self,
        op: BinaryOperator,
        lhs: &Node<Expression>,
        rhs: &Node<Expression>,
    ) -> Result<(Value, Ty)> {
        let slot = self.bcx.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            4,
            2,
        ));
        let rhs_b = self.bcx.create_block();
        let short_b = self.bcx.create_block();
        let join_b = self.bcx.create_block();

        let (lv, lty) = self.gen_expr(lhs)?;
        let is_nz = self.truthy(lv, &lty);

        // && : eval rhs only when lhs != 0; || : only when lhs == 0
        let (take_rhs, short_val) = if matches!(op, BinaryOperator::LogicalAnd) {
            (true, 0i64)
        } else {
            (false, 1i64)
        };
        if take_rhs {
            self.bcx
                .ins()
                .brif(is_nz, rhs_b, &[] as &[BlockArg], short_b, &[] as &[BlockArg]);
        } else {
            self.bcx
                .ins()
                .brif(is_nz, short_b, &[] as &[BlockArg], rhs_b, &[] as &[BlockArg]);
        }

        self.goto(short_b);
        let v = self.bcx.ins().iconst(types::I32, short_val);
        self.store_slot(slot, v, &Ty::Int);
        self.bcx.ins().jump(join_b, &[] as &[BlockArg]);

        self.goto(rhs_b);
        let (rv, rty) = self.gen_expr(rhs)?;
        let c = self.truthy(rv, &rty);
        let v = self.bool_to_int(c);
        self.store_slot(slot, v, &Ty::Int);
        self.bcx.ins().jump(join_b, &[] as &[BlockArg]);

        self.goto(join_b);
        let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
        let v = self.bcx.ins().load(types::I32, MemFlagsData::trusted(), addr, 0);
        Ok((v, Ty::Int))
    }
}
