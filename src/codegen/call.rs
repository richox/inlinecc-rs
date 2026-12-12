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

//! Function calls: direct, indirect, user-variadic and the `va_*` builtins.

use super::*;

impl<'a> FnGen<'a> {
    pub(crate) fn gen_call(&mut self, c: &CallExpression) -> Result<(Value, Ty)> {
        // Named callees go through the direct path (in-unit definitions,
        // prototypes, dlsym'd externs). Anything else is an indirect call
        // through a function pointer.
        let name = match &c.callee.node {
            Expression::Identifier(id) => Some(id.node.name.clone()),
            _ => None,
        };

        // <stdarg.h> builtins — magic, not ordinary calls.
        if let Some(n) = name.as_deref() {
            if matches!(
                n,
                "__builtin_va_start" | "__builtin_va_end" | "__builtin_va_copy"
            ) {
                return self.gen_va_builtin(n, c);
            }
            // GCC: __builtin_expect(exp, expected) evaluates to `exp`
            // (the second argument is only a branch hint).
            if n == "__builtin_expect" {
                if c.arguments.is_empty() {
                    return Err("__builtin_expect takes (exp, expected)".into());
                }
                return self.gen_expr(&c.arguments[0]);
            }
        }

        let is_function = match &name {
            Some(n) => self.fn_ids.contains_key(n) || self.fn_sigs.contains_key(n),
            None => false,
        };
        if !is_function {
            return self.gen_indirect_call(c);
        }
        let name = name.unwrap();

        let mut args = Vec::new();
        let mut arg_tys = Vec::new();
        for a in &c.arguments {
            let (v, t) = self.gen_expr(a)?;
            args.push(v);
            arg_tys.push(t);
        }

        let (ret_ty, plist, is_variadic) = match self.fn_sigs.get(&name) {
            Some((ret, plist, v)) => (ret.clone(), plist.clone(), *v),
            None => {
                let plist = arg_tys.iter().map(|t| t.promote()).collect();
                (Ty::Int, plist, false)
            }
        };

        // A variadic function *defined in this unit* uses the internal
        // convention: anonymous arguments in a slot array passed by pointer.
        if is_variadic && self.fn_ids.contains_key(&name) {
            return self.gen_user_variadic_call(&name, &args, &arg_tys, &plist, &ret_ty);
        }

        // Extern functions with struct parameters/returns would need the
        // platform's real ABI; we only promise the hidden-pointer convention
        // inside this unit.
        if self.fn_ids.get(&name).is_none() {
            // long double rides its own variadic slot; real aggregates
        }

        // External variadic functions (printf &co.) assemble their own
        // argument list: see gen_variadic_call_on for the platform layout.
        if self.fn_ids.get(&name).is_none()
            && self.fn_sigs.get(&name).map(|(_, _, v)| *v).unwrap_or(false)
        {
            return self.gen_variadic_extern_call(&name, &args, &arg_tys, &ret_ty);
        }

        let mut converted = Vec::new();
        let mut call_tys = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let target = plist
                .get(i)
                .cloned()
                .unwrap_or_else(|| arg_tys[i].promote());
            if target.is_aggregate() {
                // Private copy (C argument semantics), then split into the
                // platform ABI pieces: register words/floats, or the
                // pointer for the indirect class.
                if !arg_tys[i].is_aggregate() {
                    return Err("cannot convert to struct".into());
                }
                let tmp = self.new_slot(&target);
                let dst = self.bcx.ins().stack_addr(types::I64, tmp, 0);
                self.memcpy_to(dst, *a, target.size())?;
                let pieces = self.abi_pieces(dst, &target)?;
                for v in pieces {
                    call_tys.push(self.vty(v));
                    converted.push(v);
                }
            } else {
                let v = self.convert(*a, &arg_tys[i], &target)?;
                call_tys.push(abi_type(&target));
                converted.push(v);
            }
        }

        // Aggregate return: hidden pointer first for the indirect class,
        // register pieces otherwise.
        let sret_slot = if ret_ty.is_aggregate() {
            match ret_ty.abi_class() {
                Some(crate::os::ArgClass::Indirect) => {
                    let tmp = self.new_slot(&ret_ty);
                    let dst = self.bcx.ins().stack_addr(types::I64, tmp, 0);
                    call_tys.insert(0, types::I64);
                    converted.insert(0, dst);
                    Some(tmp)
                }
                _ => None,
            }
        } else {
            None
        };

        let mut sig = self.module.make_signature();
        for t in &call_tys {
            sig.params.push(AbiParam::new(*t));
        }
        match ret_ty.abi_class() {
            Some(class) => {
                if !matches!(class, crate::os::ArgClass::Indirect) {
                    let f64_width = ret_ty.hfa().map(|(_, f64)| f64).unwrap_or(true);
                    for t in abi_slots(class, f64_width) {
                        sig.returns.push(AbiParam::new(t));
                    }
                }
            }
            None => {
                if ret_ty != Ty::Void {
                    sig.returns.push(AbiParam::new(ret_ty.clif_type()));
                }
            }
        }

        let fref = if let Some(fid) = self.fn_ids.get(&name).copied() {
            self.module.declare_func_in_func(fid, &mut self.bcx.func)
        } else {
            // Plain extern (malloc, abs, ...) or a function another unit of
            // this engine defines later: declare under the plain name so a
            // later definition and this import share one symbol.
            let fid = self
                .module
                .declare_function(&name, Linkage::Import, &sig)
                .map_err(|e| format!("{name}: declare import: {e}"))?;
            self.module.declare_func_in_func(fid, &mut self.bcx.func)
        };

        let call = self.bcx.ins().call(fref, &converted);
        if let Some(slot) = sret_slot {
            let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
            return Ok((addr, ret_ty));
        }
        if ret_ty == Ty::Void {
            return Ok((self.bcx.ins().iconst(types::I32, 0), Ty::Int));
        }
        let results = self.bcx.inst_results(call).to_vec();
        if ret_ty.is_aggregate() {
            let addr = self.abi_rebuild(&results, &ret_ty)?;
            return Ok((addr, ret_ty));
        }
        Ok((results[0], ret_ty))
    }
    /// Call through a function pointer: `(fn)(args)` or `(*fn)(args)`.
    pub(crate) fn gen_indirect_call(&mut self, c: &CallExpression) -> Result<(Value, Ty)> {
        let (fptr, fty) = self.gen_expr(&c.callee)?;
        let fptr = self.extend_to(fptr, self.vty(fptr), types::I64, false);

        let mut args = Vec::new();
        let mut arg_tys = Vec::new();
        for a in &c.arguments {
            let (v, t) = self.gen_expr(a)?;
            args.push(v);
            arg_tys.push(t);
        }

        // Signature from the pointer's function type, else from the call site.
        let sig_info = match &fty {
            Ty::Func(ret, params, varargs) => {
                Some(((**ret).clone(), params.clone(), *varargs))
            }
            Ty::Pointer(inner) => match &**inner {
                Ty::Func(ret, params, varargs) => {
                    Some(((**ret).clone(), params.clone(), *varargs))
                }
                _ => None,
            },
            _ => None,
        };
        let (ret_ty, plist, varargs) = match sig_info {
            Some(s) => s,
            None => (
                Ty::Int,
                arg_tys.iter().map(|t| t.promote()).collect::<Vec<_>>(),
                true,
            ),
        };

        if varargs {
            let named = plist.len().min(8);
            return self.gen_variadic_call_on(fptr, &args, &arg_tys, &ret_ty, named);
        }

        let mut converted = Vec::new();
        for (i, a) in args.iter().enumerate() {
            let target = plist
                .get(i)
                .cloned()
                .unwrap_or_else(|| arg_tys[i].promote());
            if target.is_aggregate() {
                if !arg_tys[i].is_aggregate() {
                    return Err("cannot convert to struct".into());
                }
                let tmp = self.new_slot(&target);
                let dst = self.bcx.ins().stack_addr(types::I64, tmp, 0);
                self.memcpy_to(dst, *a, target.size())?;
                let pieces = self.abi_pieces(dst, &target)?;
                converted.extend(pieces);
            } else {
                let v = self.convert(*a, &arg_tys[i], &target)?;
                converted.push(v);
            }
        }

        // Unprototyped callees accept whatever the call site passes: the
        // signature comes from the actual values.
        let sret_slot = if ret_ty.is_aggregate()
            && matches!(ret_ty.abi_class(), Some(crate::os::ArgClass::Indirect))
        {
            let tmp = self.new_slot(&ret_ty);
            let dst = self.bcx.ins().stack_addr(types::I64, tmp, 0);
            converted.insert(0, dst);
            Some(tmp)
        } else {
            None
        };

        let mut sig = self.module.make_signature();
        for v in converted.iter() {
            sig.params.push(AbiParam::new(self.vty(*v)));
        }
        match ret_ty.abi_class() {
            Some(class) => {
                if !matches!(class, crate::os::ArgClass::Indirect) {
                    let f64_width = ret_ty.hfa().map(|(_, f64)| f64).unwrap_or(true);
                    for t in abi_slots(class, f64_width) {
                        sig.returns.push(AbiParam::new(t));
                    }
                }
            }
            None => {
                if ret_ty != Ty::Void {
                    sig.returns.push(AbiParam::new(ret_ty.clif_type()));
                }
            }
        }
        let sig_ref = self.bcx.func.import_signature(sig);
        let call = self.bcx.ins().call_indirect(sig_ref, fptr, &converted);
        if let Some(slot) = sret_slot {
            let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
            return Ok((addr, ret_ty));
        }
        if ret_ty == Ty::Void {
            return Ok((self.bcx.ins().iconst(types::I32, 0), Ty::Int));
        }
        let results = self.bcx.inst_results(call).to_vec();
        if ret_ty.is_aggregate() {
            let addr = self.abi_rebuild(&results, &ret_ty)?;
            return Ok((addr, ret_ty));
        }
        Ok((results[0], ret_ty))
    }

    /// Call a variadic function defined in this unit. Anonymous arguments
    /// go into an 8-byte-slot array whose address is passed as a hidden
    /// trailing parameter — this is what `va_start` hands out. On Darwin
    /// ARM64 the slot layout matches libc's `va_list`, so the result is also
    /// readable by `vprintf` and friends.
    pub(crate) fn gen_user_variadic_call(
        &mut self,
        name: &str,
        args: &[Value],
        arg_tys: &[Ty],
        plist: &[Ty],
        ret_ty: &Ty,
    ) -> Result<(Value, Ty)> {
        let named = plist.len();
        if args.len() < named {
            return Err(format!("{name}: too few arguments"));
        }

        // Named arguments: aggregates travel per the platform ABI (from a
        // private copy).
        let mut converted = Vec::new();
        let mut named_tys = Vec::new();
        for (i, a) in args.iter().enumerate().take(named) {
            if arg_tys[i].is_aggregate() || plist[i].is_aggregate() {
                let tmp = self.new_slot(&plist[i]);
                let dst = self.bcx.ins().stack_addr(types::I64, tmp, 0);
                self.memcpy_to(dst, *a, plist[i].size())?;
                let pieces = self.abi_pieces(dst, &plist[i])?;
                for v in pieces {
                    named_tys.push(self.vty(v));
                    converted.push(v);
                }
            } else {
                let v = self.convert(*a, &arg_tys[i], &plist[i])?;
                named_tys.push(self.vty(v));
                converted.push(v);
            }
        }

        // Anonymous arguments: default promotions into 8-byte slots;
        // aggregates occupy consecutive slots by value.
        let mut call_tys: Vec<types::Type> = named_tys;
        call_tys.push(types::I64); // hidden va pointer
        if ret_ty.is_aggregate() {
            call_tys.insert(0, types::I64);
        }

        enum Anon {
            Scalar(Value, Ty),
            Agg(Value, u64),
        }
        let mut anon_vals = Vec::new();
        for (i, a) in args.iter().enumerate().skip(named) {
            if arg_tys[i].is_aggregate() {
                anon_vals.push(Anon::Agg(*a, arg_tys[i].size()));
            } else {
                let promoted = arg_tys[i].promote();
                let v = self.convert(*a, &arg_tys[i], &promoted)?;
                anon_vals.push(Anon::Scalar(v, promoted));
            }
        }

        let sret_slot = if ret_ty.is_aggregate() {
            Some(self.new_slot(ret_ty))
        } else {
            None
        };

        let va_ptr = if !anon_vals.is_empty() {
            let mut size = 0u64;
            for a in &anon_vals {
                size += match a {
                    Anon::Scalar(..) => 8,
                    Anon::Agg(_, sz) => align_up(*sz, 8),
                };
            }
            let slot = self.bcx.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                size as u32,
                align_shift(size as u32),
            ));
            let base = self.bcx.ins().stack_addr(types::I64, slot, 0);
            let mut off = 0i64;
            for a in &anon_vals {
                match a {
                    Anon::Scalar(v, ty) => {
                        let bits = if ty.is_float() {
                            match self.vty(*v) {
                                types::F64 => {
                                    self.bcx.ins().bitcast(types::I64, bc_flags(), *v)
                                }
                                _ => {
                                    let w = self.bcx.ins().bitcast(types::I32, bc_flags(), *v);
                                    self.bcx.ins().uextend(types::I64, w)
                                }
                            }
                        } else {
                            self.extend_to(*v, self.vty(*v), types::I64, ty.is_signed())
                        };
                        let p = self.bcx.ins().iadd_imm_s(base, off);
                        self.bcx.ins().store(MemFlagsData::trusted(), bits, p, 0);
                        off += 8;
                    }
                    Anon::Agg(src, sz) => {
                        let dst = self.bcx.ins().iadd_imm_s(base, off);
                        self.memcpy_to(dst, *src, *sz)?;
                        off += align_up(*sz, 8) as i64;
                    }
                }
            }
            base
        } else {
            self.bcx.ins().iconst(types::I64, 0)
        };

        if let Some(slot) = sret_slot {
            let dst = self.bcx.ins().stack_addr(types::I64, slot, 0);
            converted.insert(0, dst);
        }
        converted.push(va_ptr);

        let mut sig = self.module.make_signature();
        for t in &call_tys {
            sig.params.push(AbiParam::new(*t));
        }
        if !ret_ty.is_aggregate() && *ret_ty != Ty::Void {
            sig.returns.push(AbiParam::new(ret_ty.clif_type()));
        }

        let fid = *self
            .fn_ids
            .get(name)
            .ok_or_else(|| format!("{name}: not defined"))?;
        let fref = self.module.declare_func_in_func(fid, &mut self.bcx.func);
        let call = self.bcx.ins().call(fref, &converted);
        if let Some(slot) = sret_slot {
            let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
            return Ok((addr, ret_ty.clone()));
        }
        if *ret_ty == Ty::Void {
            return Ok((self.bcx.ins().iconst(types::I32, 0), Ty::Int));
        }
        let results = self.bcx.inst_results(call);
        Ok((results[0], ret_ty.clone()))
    }

    /// `__builtin_va_start` / `__builtin_va_end` / `__builtin_va_copy`.
    pub(crate) fn gen_va_builtin(&mut self, name: &str, c: &CallExpression) -> Result<(Value, Ty)> {
        match name {
            "__builtin_va_start" => {
                if c.arguments.len() != 2 {
                    return Err("__builtin_va_start takes (va_list, last_named)".into());
                }
                let (ap_addr, ap_ty) = self.gen_lvalue(&c.arguments[0])?;
                let base = self
                    .va_base
                    .ok_or("va_start outside a variadic function definition")?;
                self.store_at(ap_addr, base, &ap_ty);
                Ok((self.bcx.ins().iconst(types::I32, 0), Ty::Int))
            }
            "__builtin_va_end" => {
                if c.arguments.len() != 1 {
                    return Err("__builtin_va_end takes (va_list)".into());
                }
                let (ap_addr, ap_ty) = self.gen_lvalue(&c.arguments[0])?;
                let z = self.bcx.ins().iconst(types::I64, 0);
                self.store_at(ap_addr, z, &ap_ty);
                Ok((self.bcx.ins().iconst(types::I32, 0), Ty::Int))
            }
            "__builtin_va_copy" => {
                if c.arguments.len() != 2 {
                    return Err("__builtin_va_copy takes (dst, src)".into());
                }
                let (dst_addr, dst_ty) = self.gen_lvalue(&c.arguments[0])?;
                let (src_val, src_ty) = self.gen_expr(&c.arguments[1])?;
                let src_val = self.convert(src_val, &src_ty, &dst_ty)?;
                self.store_at(dst_addr, src_val, &dst_ty);
                Ok((self.bcx.ins().iconst(types::I32, 0), Ty::Int))
            }
            _ => unreachable!(),
        }
    }

    /// Call an external variadic function through a shim.c trampoline.
    pub(crate) fn gen_variadic_extern_call(
        &mut self,
        name: &str,
        args: &[Value],
        arg_tys: &[Ty],
        ret_ty: &Ty,
    ) -> Result<(Value, Ty)> {
        let named = self
            .fn_sigs
            .get(name)
            .map(|(_, plist, _)| plist.len().min(8))
            .unwrap_or(1);
        let target = lookup_symbol(name).ok_or_else(|| format!("{name}: symbol not found"))?;
        let entry = crate::os::variadic_entry(target);
        let fptr = self.bcx.ins().iconst(types::I64, entry as i64);
        self.gen_variadic_call_on(fptr, args, arg_tys, ret_ty, named)
    }

    /// Shared tail: forward `args` to `fptr` as a genuine C variadic call.
    ///
    /// Darwin ARM64 passes variadic arguments on the stack while cranelift
    /// calls fill the argument registers first, so after the callee's
    /// named parameters the call is padded with dummies that soak up the
    /// remaining registers — the variadic arguments then land on the
    /// stack, which is the C variadic convention. Extra trailing
    /// arguments are ignored by printf-style callees.
    pub(crate) fn gen_variadic_call_on(
        &mut self,
        fptr: Value,
        args: &[Value],
        arg_tys: &[Ty],
        ret_ty: &Ty,
        named: usize,
    ) -> Result<(Value, Ty)> {
        let named = named.min(8);
        let mut sig = self.module.make_signature();
        let mut call_args: Vec<Value> = Vec::new();
        for (i, a) in args.iter().enumerate().take(named) {
            if arg_tys[i].is_aggregate() {
                return Err("struct arguments to variadic functions not supported".into());
            }
            let v = self.convert(*a, &arg_tys[i], &arg_tys[i].promote())?;
            sig.params.push(AbiParam::new(self.vty(v)));
            call_args.push(v);
        }
        if crate::os::VARIADIC_STACK_SLOTS {
            // Apple arm64: variadic arguments travel on the stack as 8-byte
            // integer slots. Padding soaks up the argument registers, and
            // floats ride as integer bit patterns — a real F64 parameter
            // would land in a floating-point register where the callee's
            // va_list never looks.
            for _ in named..named + crate::os::variadic_padding(named) {
                sig.params.push(AbiParam::new(types::I64));
                call_args.push(self.bcx.ins().iconst(types::I64, 0));
            }
            // Stack-slot bookkeeping: long double gets its platform alignment.
            let mut stack_off = 0usize;
            for (i, a) in args.iter().enumerate().skip(named) {
                if matches!(arg_tys[i].strip_qual(), Ty::LongDouble) {
                    let words = self.load_long_double(*a);
                    for (j, w) in words.into_iter().enumerate() {
                        if crate::os::LD_SIZE == 16 && j == 0 && stack_off % 16 != 0 {
                            sig.params.push(AbiParam::new(types::I64));
                            call_args.push(self.bcx.ins().iconst(types::I64, 0));
                            stack_off += 8;
                        }
                        sig.params.push(AbiParam::new(types::I64));
                        call_args.push(w);
                        stack_off += 8;
                    }
                    continue;
                }
                if arg_tys[i].is_aggregate() {
                    return Err("struct arguments to variadic functions not supported".into());
                }
                stack_off += 8;
                let vt = self.vty(*a);
                let v = match vt {
                    types::F64 => self.bcx.ins().bitcast(types::I64, bc_flags(), *a),
                    types::F32 => {
                        // Default argument promotion: float rides as double.
                        let d = self.bcx.ins().fpromote(types::F64, *a);
                        self.bcx.ins().bitcast(types::I64, bc_flags(), d)
                    }
                    _ if vt.bits() < 64 => self.extend_to(*a, vt, types::I64, true),
                    _ => *a,
                };
                sig.params.push(AbiParam::new(types::I64));
                call_args.push(v);
            }
        } else {
            // SysV / AAPCS64: variadic arguments travel like named ones,
            // under the default argument promotions — floats keep their
            // registers (`%f` reads the SSE file on x86_64) and narrow
            // integers widen to int.
            for (i, a) in args.iter().enumerate().skip(named) {
                if matches!(arg_tys[i].strip_qual(), Ty::LongDouble) {
                    // SysV: long double variadic arguments travel on the
                    // stack in 16-byte-aligned slots. Exhaust the integer
                    // registers first, then pad so the value lands aligned.
                    let int_regs = sig
                        .params
                        .iter()
                        .filter(|p| !p.value_type.is_float())
                        .count();
                    for _ in int_regs..6 {
                        sig.params.push(AbiParam::new(types::I64));
                        call_args.push(self.bcx.ins().iconst(types::I64, 0));
                    }
                    // The first stack slot is 16-byte-aligned; every other
                    // one is not, so pad out an odd slot count.
                    let stack_slots = sig
                        .params
                        .iter()
                        .filter(|p| !p.value_type.is_float())
                        .count()
                        .saturating_sub(6);
                    if stack_slots % 2 == 1 {
                        sig.params.push(AbiParam::new(types::I64));
                        call_args.push(self.bcx.ins().iconst(types::I64, 0));
                    }
                    for w in self.load_long_double(*a) {
                        sig.params.push(AbiParam::new(types::I64));
                        call_args.push(w);
                    }
                    continue;
                }
                if arg_tys[i].is_aggregate() {
                    return Err("struct arguments to variadic functions not supported".into());
                }
                let vt = self.vty(*a);
                let v = match vt {
                    types::F32 => self.bcx.ins().fpromote(types::F64, *a),
                    _ if vt.bits() < 64 && vt.is_int() => {
                        self.extend_to(*a, vt, types::I64, true)
                    }
                    _ => *a,
                };
                sig.params.push(AbiParam::new(self.vty(v)));
                call_args.push(v);
            }
        }
        if *ret_ty != Ty::Void {
            sig.returns.push(AbiParam::new(ret_ty.clif_type()));
        }

        let fptr = self.extend_to(fptr, self.vty(fptr), types::I64, false);
        let sig_ref = self.bcx.func.import_signature(sig);
        let call = self.bcx.ins().call_indirect(sig_ref, fptr, &call_args);
        if *ret_ty == Ty::Void {
            return Ok((self.bcx.ins().iconst(types::I32, 0), Ty::Int));
        }
        let raw = self.bcx.inst_results(call)[0];
        Ok((raw, ret_ty.clone()))
    }
}
