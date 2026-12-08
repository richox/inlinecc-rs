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

//! stmt — see the module docs in `codegen`.

use super::*;

impl<'a> FnGen<'a> {

    /// `label: stmt` — jump here from fallthrough, then run the body.
    pub(crate) fn gen_label(&mut self, name: &str, stmt: &Node<Statement>) -> Result<()> {
        if !self.defined_labels.insert(name.to_string()) {
            return Err(format!("duplicate label '{name}'"));
        }
        let b = self.label_block(name);
        self.jump_if_live(b);
        self.goto(b);
        self.gen_stmt(&stmt.node)
    }

    /// Dispatch block a `case`/`default` label belongs to (innermost switch).
    pub(crate) fn case_target(&mut self, label: &Label) -> Result<Block> {
        if matches!(label, Label::CaseRange(_)) {
            return Err("case ranges (`case a ... b:`) not supported".into());
        }
        let ctx = self
            .frames
            .iter()
            .rev()
            .find_map(|f| match f {
                Frame::Switch(s) => Some(s),
                Frame::Loop(_) => None,
            })
            .ok_or("case outside switch")?;
        match label {
            Label::Case(e) => {
                let v = ast::const_eval(e, &self.enum_consts, &mut Vec::new())?;
                ctx.cases
                    .get(&v)
                    .copied()
                    .ok_or_else(|| format!("case {v} not registered"))
            }
            Label::Default => ctx
                .default
                .ok_or_else(|| "default not registered".to_string()),
            _ => unreachable!(),
        }
    }

    // ---- statements ----------------------------------------------------

    /// Generate a block's items. Returns the value of the trailing
    /// expression statement, if any — GNU statement expressions `({ … })`
    /// take that as their value.
    pub(crate) fn gen_block_items(&mut self, items: &[Node<BlockItem>]) -> Result<Option<(Value, Ty)>> {
        self.push_scope();
        let mut trailing = None;
        for item in items {
            // Labels inside dead regions must still be lowered — they are
            // function-scoped jump targets. Everything else revives into a
            // fresh (unreachable) block.
            let is_label = matches!(
                &item.node,
                BlockItem::Statement(s) if matches!(&s.node, Statement::Labeled(_))
            );
            if !is_label {
                self.revive();
            }
            match &item.node {
                BlockItem::Declaration(d) => {
                    self.gen_local_decl(&d.node)?;
                    trailing = None;
                }
                BlockItem::Statement(s) => match &s.node {
                    Statement::Expression(Some(e)) => {
                        trailing = Some(self.gen_expr(e)?);
                    }
                    other => {
                        self.gen_stmt(other)?;
                        trailing = None;
                    }
                },
                BlockItem::StaticAssert(_) => {
                    trailing = None;
                }
            }
        }
        self.pop_scope()?;
        Ok(trailing)
    }

    /// The item list an initializer fills from (a bare expression counts
    /// as one implicit item).
    fn init_items(init: &Node<Initializer>) -> Vec<Node<InitializerListItem>> {
        match &init.node {
            Initializer::List(items) => items.clone(),
            Initializer::Expression(_) => Vec::new(),
        }
    }

    pub(crate) fn gen_local_decl(&mut self, d: &Declaration) -> Result<()> {
        for item in &d.0 {
            let (name, ty, init, vla, is_static) = match item.kind {
                DeclKind::Typedef => continue,
                DeclKind::EnumConst(v) => {
                    self.scopes
                        .last_mut()
                        .unwrap()
                        .insert(item.name.clone(), Sym::Enum(v));
                    continue;
                }
                DeclKind::Object { is_static, .. } => (
                    item.name.clone(),
                    item.ty.clone(),
                    item.init.as_deref(),
                    item.vla.as_deref(),
                    is_static,
                ),
            };
            // `char s[] = "…"` sizes the array from the initializer.
            let ty = size_unsized(&ty, init, &self.enum_consts)?;
            // Variable-length array (`T name[expr]`): storage is a heap
            // block sized at runtime (C11 6.7.6.2p5).
            if let Some(size_expr) = vla {
                if is_static {
                    return Err(format!(
                        "{name}: static variable-length array not supported"
                    ));
                }
                if init.is_some() {
                    return Err(format!(
                        "{name}: initialized variable-length array not supported"
                    ));
                }
                let esize = ty.pointee().size().max(1);
                let (n, nt) = self.gen_expr(size_expr)?;
                let n = self.convert(n, &nt, &Ty::Long)?;
                let total = if esize == 1 {
                    n
                } else {
                    self.bcx.ins().imul_imm_s(n, esize as i64)
                };
                let ptr = self.ext_call("malloc", &[total], Some(types::I64))?;
                let slot = self.new_slot(&Ty::Pointer(Box::new(Ty::Void)));
                let addr = self.bcx.ins().stack_addr(types::I64, slot, 0);
                self.store_at(addr, ptr, &Ty::Pointer(Box::new(Ty::Void)));
                self.scopes
                    .last_mut()
                    .unwrap()
                    .insert(name, Sym::Vla { slot, ty });
                continue;
            }
            if is_static {
                // C requires a constant initializer here, so fold it and keep
                // the object in module data — it must survive calls.
                let init = match init {
                    Some(init) => const_init(&self.enum_consts, &init.node, &ty)?,
                    None => DataInit::Zero(ty.size()),
                };
                let sym_name = format!("__static_{}_{}_{}", self.fn_name, name, self.static_counter);
                self.static_counter += 1;
                let id = self
                    .module
                    .declare_data(&sym_name, Linkage::Local, true, false)
                    .map_err(|e| format!("{name}: static data: {e}"))?;
                let syms = DataSyms {
                    globals: self.globals,
                    fn_ids: self.fn_ids,
                    fn_sigs: self.fn_sigs,
                };
                emit_data(self.module, &syms, id, &sym_name, &ty, &init)?;
                self.scopes
                    .last_mut()
                    .unwrap()
                    .insert(name, Sym::Data { id, ty });
                continue;
            }
            // An initialized flexible array member grows the object past
            // `ty.size()`; give the slot room for the whole fill.
            let slot_size = match init {
                Some(init) => {
                    let enums = self.enum_consts.clone();
                    let mut is_agg = |e: &Node<Expression>| {
                        self.expr_type(e)
                            .map(|t| {
                                t.strip_qual().is_aggregate()
                                    || matches!(t.strip_qual(), Ty::Array(_, _))
                            })
                            .unwrap_or(false)
                    };
                    let (extent, _) =
                        probe_init(&ty, &Self::init_items(init), &enums, &mut is_agg)?;
                    ty.size().max(1).max(extent) as u32
                }
                None => ty.size().max(1) as u32,
            };
            let slot = self.new_slot_sized(slot_size);
            if let Some(init) = init {
                self.gen_init(slot, &ty, &init.node)
                    .map_err(|e| format!("{name}: {e}"))?;
            }
            self.scopes
                .last_mut()
                .unwrap()
                .insert(name, Sym::Local { slot, ty });
        }
        Ok(())
    }

    pub(crate) fn gen_stmt(&mut self, s: &Statement) -> Result<()> {
        match s {
            Statement::Compound(items) => self.gen_block_items(items).map(|_| ()),
            Statement::Expression(None) => Ok(()),
            Statement::Expression(Some(e)) => {
                self.gen_expr(e)?;
                Ok(())
            }
            Statement::Return(None) => {
                if self.ret_ty != Ty::Void {
                    return Err("return without value in non-void function".into());
                }
                self.bcx.ins().return_(&[]);
                self.dead = true;
                Ok(())
            }
            Statement::Return(Some(e)) => {
                let (val, vty) = self.gen_expr(e)?;
                let ret_ty = self.ret_ty.clone();
                if ret_ty.is_aggregate() {
                    if !vty.is_aggregate() {
                        return Err("cannot convert to struct".into());
                    }
                    match ret_ty.abi_class() {
                        Some(crate::os::ArgClass::Indirect) | None => {
                            let dst = self.sret.ok_or("internal: missing sret pointer")?;
                            self.memcpy_to(dst, val, ret_ty.size())?;
                            self.bcx.ins().return_(&[]);
                        }
                        Some(_) => {
                            let pieces = self.abi_pieces(val, &ret_ty)?;
                            self.bcx.ins().return_(&pieces);
                        }
                    }
                    self.dead = true;
                    return Ok(());
                }
                let val = self.convert(val, &vty, &ret_ty)?;
                let val = {
                    let ct = self.ret_ty.clif_type();
                    if self.vty(val) != ct {
                        self.bcx.ins().ireduce(ct, val)
                    } else {
                        val
                    }
                };
                self.bcx.ins().return_(&[val]);
                self.dead = true;
                Ok(())
            }
            Statement::If(if_stmt) => {
                let inner = &if_stmt.node;
                let (cond, cty) = self.gen_expr(&inner.condition)?;
                let cond = self.truthy(cond, &cty);
                let then_b = self.bcx.create_block();
                let else_b = self.bcx.create_block();
                let join_b = self.bcx.create_block();
                self.bcx
                    .ins()
                    .brif(cond, then_b, &[] as &[BlockArg], else_b, &[] as &[BlockArg]);

                self.goto(then_b);
                self.gen_stmt(&inner.then_statement.node)?;
                let then_live = !self.dead;
                self.jump_if_live(join_b);

                self.goto(else_b);
                if let Some(else_s) = &inner.else_statement {
                    self.gen_stmt(&else_s.node)?;
                }
                let else_live = !self.dead;
                self.jump_if_live(join_b);

                self.finish_join(join_b, then_live || else_live);
                Ok(())
            }
            Statement::While(w) => {
                let inner = &w.node;
                let header = self.bcx.create_block();
                let body = self.bcx.create_block();
                let exit = self.bcx.create_block();
                self.bcx.ins().jump(header, &[] as &[BlockArg]);

                self.goto(header);
                let (cond, cty) = self.gen_expr(&inner.expression)?;
                let cond = self.truthy(cond, &cty);
                self.bcx
                    .ins()
                    .brif(cond, body, &[] as &[BlockArg], exit, &[] as &[BlockArg]);

                self.goto(body);
                self.frames.push(Frame::Loop(LoopCtx {
                    break_target: exit,
                    continue_target: header,
                }));
                self.gen_stmt(&inner.statement.node)?;
                self.frames.pop();
                self.jump_if_live(header);

                self.goto(exit);
                Ok(())
            }
            Statement::DoWhile(d) => {
                let inner = &d.node;
                let body = self.bcx.create_block();
                let header = self.bcx.create_block();
                let exit = self.bcx.create_block();
                self.bcx.ins().jump(body, &[] as &[BlockArg]);

                self.goto(body);
                self.frames.push(Frame::Loop(LoopCtx {
                    break_target: exit,
                    continue_target: header,
                }));
                self.gen_stmt(&inner.statement.node)?;
                self.frames.pop();
                self.jump_if_live(header);

                self.goto(header);
                let (cond, cty) = self.gen_expr(&inner.expression)?;
                let cond = self.truthy(cond, &cty);
                self.bcx
                    .ins()
                    .brif(cond, body, &[] as &[BlockArg], exit, &[] as &[BlockArg]);

                self.goto(exit);
                Ok(())
            }
            Statement::For(f) => {
                let inner = &f.node;
                self.push_scope();
                match &inner.initializer.node {
                    ForInitializer::Empty => {}
                    ForInitializer::Expression(e) => {
                        self.gen_expr(e)?;
                    }
                    ForInitializer::Declaration(d) => self.gen_local_decl(&d.node)?,
                    ForInitializer::StaticAssert(_) => {}
                }
                let header = self.bcx.create_block();
                let body = self.bcx.create_block();
                let step = self.bcx.create_block();
                let exit = self.bcx.create_block();
                self.bcx.ins().jump(header, &[] as &[BlockArg]);

                self.goto(header);
                match &inner.condition {
                    Some(c) => {
                        let (cond, cty) = self.gen_expr(c)?;
                        let cond = self.truthy(cond, &cty);
                        self.bcx.ins().brif(
                            cond,
                            body,
                            &[] as &[BlockArg],
                            exit,
                            &[] as &[BlockArg],
                        );
                    }
                    None => {
                        self.bcx.ins().jump(body, &[] as &[BlockArg]);
                    }
                }

                self.goto(body);
                self.frames.push(Frame::Loop(LoopCtx {
                    break_target: exit,
                    continue_target: step,
                }));
                self.gen_stmt(&inner.statement.node)?;
                self.frames.pop();
                self.jump_if_live(step);

                self.goto(step);
                if let Some(s) = &inner.step {
                    self.gen_expr(s)?;
                }
                self.bcx.ins().jump(header, &[] as &[BlockArg]);

                self.goto(exit);
                self.pop_scope()?;
                Ok(())
            }
            Statement::Break => {
                let target = self
                    .frames
                    .last()
                    .map(|f| match f {
                        Frame::Loop(l) => l.break_target,
                        Frame::Switch(s) => s.break_target,
                    })
                    .ok_or_else(|| "break outside loop/switch".to_string())?;
                self.bcx.ins().jump(target, &[] as &[BlockArg]);
                self.dead = true;
                Ok(())
            }
            Statement::Continue => {
                let target = self
                    .frames
                    .iter()
                    .rev()
                    .find_map(|f| match f {
                        Frame::Loop(l) => Some(l.continue_target),
                        Frame::Switch(_) => None,
                    })
                    .ok_or_else(|| "continue outside loop".to_string())?;
                self.bcx.ins().jump(target, &[] as &[BlockArg]);
                self.dead = true;
                Ok(())
            }
            Statement::Switch(sw) => self.gen_switch(&sw.node),
            Statement::Labeled(l) => match &l.node.label.node {
                Label::Identifier(id) => {
                    let name = id.node.name.clone();
                    self.gen_label(&name, &l.node.statement)
                }
                Label::Case(_) | Label::Default | Label::CaseRange(_) => {
                    let target = self.case_target(&l.node.label.node)?;
                    self.jump_if_live(target);
                    self.goto(target);
                    self.gen_stmt(&l.node.statement.node)
                }
            },
            Statement::Goto(id) => {
                let name = id.node.name.clone();
                self.used_labels.insert(name.clone());
                let b = self.label_block(&name);
                self.bcx.ins().jump(b, &[] as &[BlockArg]);
                self.dead = true;
                Ok(())
            }
            Statement::Asm(_) => Err("asm not supported".into()),
        }
    }

    pub(crate) fn gen_switch(&mut self, sw: &SwitchStatement) -> Result<()> {
        let (val, sty) = self.gen_expr(&sw.expression)?;
        if sty.is_float() {
            return Err("switch quantity is not an integer".into());
        }
        let bits = self.vty(val).bits();
        let val = if bits < 64 {
            self.bcx.ins().sextend(types::I64, val)
        } else if bits > 64 {
            self.bcx.ins().ireduce(types::I64, val)
        } else {
            val
        };

        let mut case_vals: Vec<i64> = Vec::new();
        let mut has_default = false;
        collect_case_values(
            &sw.statement.node,
            &mut case_vals,
            &mut has_default,
            &self.enum_consts,
        )?;

        let exit = self.bcx.create_block();
        let mut cases = HashMap::new();
        for v in &case_vals {
            cases.insert(*v, self.bcx.create_block());
        }
        let default = if has_default {
            Some(self.bcx.create_block())
        } else {
            None
        };

        // Dispatch chain: brif terminates its block, so each comparison
        // lives in its own block with the next comparison as the fall-through.
        for (v, block) in &cases {
            let c = self.bcx.ins().iconst(types::I64, *v);
            let eq = self.bcx.ins().icmp(IntCC::Equal, val, c);
            let next = self.bcx.create_block();
            self.bcx
                .ins()
                .brif(eq, *block, &[] as &[BlockArg], next, &[] as &[BlockArg]);
            self.goto(next);
        }
        // Anything not matched falls to default (or exit).
        match default {
            Some(d) => self.bcx.ins().jump(d, &[] as &[BlockArg]),
            None => self.bcx.ins().jump(exit, &[] as &[BlockArg]),
        };
        self.dead = true;

        self.frames.push(Frame::Switch(SwitchCtx {
            break_target: exit,
            cases: cases.clone(),
            default,
        }));
        match &sw.statement.node {
            Statement::Compound(items) => {
                self.gen_block_items(items)?;
            }
            other => self.gen_stmt(other)?,
        }
        self.frames.pop();

        self.jump_if_live(exit);
        self.goto(exit);
        Ok(())
    }
}

/// Collect case label values from a switch body (excluding nested switches).
pub(crate) fn collect_case_values(
    s: &Statement,
    cases: &mut Vec<i64>,
    default: &mut bool,
    enums: &std::collections::HashMap<String, i64>,
) -> Result<()> {
    match s {
        Statement::Compound(items) => {
            for item in items {
                if let BlockItem::Statement(st) = &item.node {
                    collect_case_values(&st.node, cases, default, enums)?;
                }
            }
        }
        Statement::Labeled(l) => {
            match &l.node.label.node {
                Label::Case(e) => {
                    let v = ast::const_eval(e, enums, &mut Vec::new())?;
                    cases.push(v);
                }
                Label::Default => *default = true,
                Label::CaseRange(_) => {
                    return Err("case ranges (`case a ... b:`) not supported".into())
                }
                _ => {}
            }
            collect_case_values(&l.node.statement.node, cases, default, enums)?;
        }
        Statement::If(i) => {
            collect_case_values(&i.node.then_statement.node, cases, default, enums)?;
            if let Some(e) = &i.node.else_statement {
                collect_case_values(&e.node, cases, default, enums)?;
            }
        }
        // A `case` may appear in any nested statement of the switch body
        // (Duff's device puts them inside loop bodies). Nested switches
        // keep their own cases, so stop there.
        Statement::While(w) => {
            collect_case_values(&w.node.statement.node, cases, default, enums)?;
        }
        Statement::DoWhile(d) => {
            collect_case_values(&d.node.statement.node, cases, default, enums)?;
        }
        Statement::For(f) => {
            collect_case_values(&f.node.statement.node, cases, default, enums)?;
        }
        _ => {}
    }
    Ok(())
}
