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

//! Initializer filling: runtime stores and constant byte emission.

use super::*;

/// Fold a C99 compound literal `(T){…}` into a standalone data object.
    pub(crate) fn fold_compound(enums: &HashMap<String, i64>, cl: &Node<CompoundLiteral>) -> Result<DataInit> {
    let lty = cl.node.ty.clone();
    let mut inner = ConstBytes::default();
    const_fill_at(
        enums,
        &mut inner,
        &lty,
        &Initializer::List(cl.node.initializer_list.clone()),
        0,
    )?;
    let size = lty.size() as usize;
    if inner.bytes.len() < size {
        inner.bytes.resize(size, 0);
    }
    Ok(DataInit::Agg(inner))
}

    pub(crate) fn const_fill_at(
    enums: &HashMap<String, i64>,
    out: &mut ConstBytes,
    ty: &Ty,
    init: &Initializer,
    offset: usize,
) -> Result<()> {
    let ty = ty.strip_qual();
    let need = offset + ty.size().max(1) as usize;
    if out.bytes.len() < need {
        out.bytes.resize(need, 0);
    }
    match init {
        Initializer::Expression(e) => {
            if let Expression::StringLiteral(sl) = &e.node {
                match ty {
                    Ty::Array(elem, _) => {
                        let (bytes, _) = string_init(&sl.node, elem)?;
                        let cap = ty.size() as usize;
                        for (i, b) in bytes.iter().enumerate() {
                            if i < cap && offset + i < out.bytes.len() {
                                out.bytes[offset + i] = *b;
                            }
                        }
                    }
                    _ => out.relocs.push((offset, Reloc::Lit(string_bytes(&sl.node)))),
                }
                return Ok(());
            }
            if matches!(ty, Ty::LongDouble) {
                let v = ast::const_eval_f64(e)?;
                let bytes = crate::os::ld_from_f64_bits(v.to_bits());
                let n = crate::os::LD_SIZE as usize;
                out.bytes[offset..offset + n].copy_from_slice(&bytes[0..n]);
                return Ok(());
            }
            if ty.is_float() {
                let v = ast::const_eval_f64(e)?;
                push_scalar_at(&mut out.bytes, offset, float_bits(v, ty), ty);
                return Ok(());
            }
            if matches!(ty, Ty::Pointer(_)) {
                if let Some((sym, addend)) = ast::addr_const(e, enums) {
                    out.sym_relocs.push((offset, sym, addend));
                    return Ok(());
                }
            }
            // C99 compound literal: `&(T){…}` names an anonymous static
            // object; a bare `(T){…}` copies its value in place.
            if let Expression::UnaryOperator(u) = &e.node {
                if u.node.operator.node == UnaryOperator::Address {
                    if let Expression::CompoundLiteral(cl) = &u.node.operand.node {
                        out.relocs
                            .push((offset, Reloc::Obj(Box::new(fold_compound(enums, cl)?))));
                        return Ok(());
                    }
                }
            }
            if let Expression::CompoundLiteral(cl) = &e.node {
                let lty = cl.node.ty.clone();
                return const_fill_at(
                    enums,
                    out,
                    &lty,
                    &Initializer::List(cl.node.initializer_list.clone()),
                    offset,
                );
            }
            let v = ast::const_eval(e, enums, &mut Vec::new())?;
            push_scalar_at(&mut out.bytes, offset, v, ty);
            Ok(())
        }
        Initializer::List(items) => {
            let mut cursor = InitCursor::new(ty)?;
            let mut v = ConstFill {
                enums,
                out,
                base: offset as u64,
            };
            walk_items(ty, items, enums, &mut cursor, &mut v)
        }
    }
}

    pub(crate) fn const_init(enums: &HashMap<String, i64>, init: &Initializer, ty: &Ty) -> Result<DataInit> {
    if ty.is_aggregate() {
        let mut cb = ConstBytes::default();
        const_fill_at(enums, &mut cb, ty, init, 0)?;
        let size = ty.size() as usize;
        if cb.bytes.len() < size {
            cb.bytes.resize(size, 0);
        }
        return Ok(DataInit::Agg(cb));
    }
    match init {
        Initializer::Expression(e) => {
            if let Expression::StringLiteral(sl) = &e.node {
                return Ok(match ty {
                    Ty::Array(elem, _) => {
                        DataInit::Bytes(string_init(&sl.node, elem)?.0)
                    }
                    _ => DataInit::StrAddr(string_bytes(&sl.node)),
                });
            }
            if matches!(ty, Ty::LongDouble) {
                let v = ast::const_eval_f64(e)?;
                let bytes = crate::os::ld_from_f64_bits(v.to_bits());
                let n = crate::os::LD_SIZE as usize;
                return Ok(DataInit::Bytes(bytes[0..n].to_vec()));
            }
            if ty.is_float() {
                let v = ast::const_eval_f64(e)?;
                return Ok(DataInit::Const(float_bits(v, ty)));
            }
            if matches!(ty, Ty::Pointer(_)) {
                if let Expression::UnaryOperator(u) = &e.node {
                    if u.node.operator.node == UnaryOperator::Address {
                        if let Expression::CompoundLiteral(cl) = &u.node.operand.node {
                            return Ok(DataInit::Obj(Box::new(fold_compound(enums, cl)?)));
                        }
                    }
                }
                if let Some((sym, addend)) = ast::addr_const(e, enums) {
                    return Ok(DataInit::Addr(sym, addend));
                }
            }
            let v = ast::const_eval(e, enums, &mut Vec::new())?;
            Ok(DataInit::Const(v))
        }
        Initializer::List(_) => {
            // Arrays and scalars with brace lists go through the same
            // init cursor as structs (brace elision can span elements).
            let mut cb = ConstBytes::default();
            const_fill_at(enums, &mut cb, ty, init, 0)?;
            let size = ty.size() as usize;
            if cb.bytes.len() < size {
                cb.bytes.resize(size, 0);
            }
            Ok(DataInit::Agg(cb))
        }
    }
}

impl<'a> FnGen<'a> {
    pub(crate) fn gen_init(&mut self, slot: StackSlot, ty: &Ty, init: &Initializer) -> Result<()> {
        let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
        // Long double constants fold to their platform representation.
        if matches!(ty, Ty::LongDouble) {
            if let Initializer::Expression(e) = init {
                let v = ast::const_eval_f64(e)?;
                let bytes = crate::os::ld_from_f64_bits(v.to_bits());
                for (i, w) in bytes[0..crate::os::LD_SIZE as usize]
                    .chunks_exact(8)
                    .enumerate()
                {
                    let word = i64::from_le_bytes(w.try_into().unwrap());
                    let val = self.bcx.ins().iconst(types::I64, word);
                    let p = if i == 0 {
                        addr
                    } else {
                        self.bcx.ins().iadd_imm_s(addr, (i * 8) as i64)
                    };
                    self.bcx.ins().store(MemFlagsData::trusted(), val, p, 0);
                }
                return Ok(());
            }
        }
        match init {
            Initializer::Expression(e) => {
                if let Expression::StringLiteral(sl) = &e.node {
                    match ty {
                        // char s[] = "…": lay the bytes out in the array itself
                        Ty::Array(elem, _) => {
                            let (bytes, _) = string_init(&sl.node, elem)?;
                            for (i, b) in bytes.iter().enumerate() {
                                if (i as u64) < ty.size() {
                                    let v = self.bcx.ins().iconst(types::I8, *b as i64);
                                    self.bcx.ins().store(MemFlagsData::trusted(), v, addr, i as i32);
                                }
                            }
                        }
                        // char *s = "…": store the address of a string literal
                        _ => {
                            let saddr = self.string_addr(string_bytes(&sl.node))?;
                            self.store_at(addr, saddr, ty);
                        }
                    }
                    return Ok(());
                }
                if ty.is_aggregate() {
                    // struct S x = y; — copy the source object.
                    let (src, sty) = self.gen_expr(e)?;
                    if !sty.is_aggregate() {
                        return Err("cannot convert to struct".into());
                    }
                    self.memcpy_to(addr, src, ty.size())?;
                    return Ok(());
                }
                let (val, vty) = self.gen_expr(e)?;
                let val = self.convert(val, &vty, ty)?;
                self.store_at(addr, val, ty);
                Ok(())
            }
            Initializer::List(items) => {
                // An initializer list zero-fills elements it doesn't name.
                self.memset0(addr, ty.size())?;
                self.gen_fill(addr, ty, items)
            }
        }
    }

    /// Walk an initializer list for an array or struct, filling at `addr`.
    pub(crate) fn gen_fill(
        &mut self,
        addr: Value,
        ty: &Ty,
        items: &[Node<InitializerListItem>],
    ) -> Result<()> {
        let mut cursor = InitCursor::new(ty)?;
        let enums = self.enum_consts.clone();
        let mut v = GenFill { fg: self, addr };
        walk_items(ty, items, &enums, &mut cursor, &mut v)
    }

    pub(crate) fn gen_fill_item(
        &mut self,
        ptr: Value,
        ty: &Ty,
        item: &Node<InitializerListItem>,
    ) -> Result<()> {
        let ty = ty.strip_qual();
        match &item.node.initializer.node {
            Initializer::List(items) => {
                if !matches!(ty, Ty::Array(_, _) | Ty::Struct(_)) {
                    return Err("nested initializer for scalar".into());
                }
                self.memset0(ptr, ty.size())?;
                self.gen_fill(ptr, ty, items)
            }
            Initializer::Expression(e) => {
                if matches!(ty, Ty::LongDouble) {
                    let v = ast::const_eval_f64(e)?;
                    self.store_long_double_const(ptr, v);
                    return Ok(());
                }
                if let Expression::StringLiteral(sl) = &e.node {
                    match ty {
                        Ty::Array(elem, _) => {
                            let (bytes, _) = string_init(&sl.node, elem)?;
                            let cap = ty.size() as usize;
                            for (i, b) in bytes.iter().enumerate() {
                                if i < cap {
                                    let v = self.bcx.ins().iconst(types::I8, *b as i64);
                                    self.bcx.ins().store(MemFlagsData::trusted(), v, ptr, i as i32);
                                }
                            }
                        }
                        _ => {
                            let saddr = self.string_addr(string_bytes(&sl.node))?;
                            self.store_at(ptr, saddr, ty);
                        }
                    }
                    return Ok(());
                }
                if ty.is_aggregate() {
                    let (src, sty) = self.gen_expr(e)?;
                    if !sty.is_aggregate() {
                        return Err("cannot convert to struct".into());
                    }
                    self.memcpy_to(ptr, src, ty.size())?;
                    return Ok(());
                }
                let (val, vty) = self.gen_expr(e)?;
                let val = self.convert(val, &vty, ty)?;
                self.store_at(ptr, val, ty);
                Ok(())
            }
        }
}
}

/// The fill walker's consumer: store each slot with `gen_fill_item`.
struct GenFill<'s, 'a> {
    fg: &'s mut FnGen<'a>,
    addr: Value,
}

impl<'s, 'a> FillVisitor for GenFill<'s, 'a> {
    fn is_agg(&mut self, e: &Node<Expression>) -> bool {
        self.fg
            .expr_type(e)
            .map(|t| {
                t.strip_qual().is_aggregate() || matches!(t.strip_qual(), Ty::Array(_, _))
            })
            .unwrap_or(false)
    }

    fn slot(&mut self, off: u64, fty: &Ty, item: &Node<InitializerListItem>) -> Result<()> {
        let ptr = if off == 0 {
            self.addr
        } else {
            self.fg.bcx.ins().iadd_imm_s(self.addr, off as i64)
        };
        self.fg.gen_fill_item(ptr, fty, item)
    }
}

/// The fill walker's consumer: emit constant bytes for each slot.
struct ConstFill<'o, 'e> {
    enums: &'e HashMap<String, i64>,
    out: &'o mut ConstBytes,
    base: u64,
}

impl<'o, 'e> FillVisitor for ConstFill<'o, 'e> {
    fn is_agg(&mut self, _e: &Node<Expression>) -> bool {
        // Global initializers cannot name other objects by value.
        false
    }

    fn slot(&mut self, off: u64, fty: &Ty, item: &Node<InitializerListItem>) -> Result<()> {
        const_fill_at(
            self.enums,
            self.out,
            fty,
            &item.node.initializer.node,
            (self.base + off) as usize,
        )
    }
}
