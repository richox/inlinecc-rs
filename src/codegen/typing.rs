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

//! Expression typing: the type of any expression, without generating code.

use super::*;

impl<'a> FnGen<'a> {
    /// Type of an expression without generating code (for sizeof).
    pub(crate) fn expr_type(&mut self, e: &Node<Expression>) -> Result<Ty> {
        self.expr_type_inner(e).map_err(|m| {
            if m.contains("(at offset ") {
                m
            } else {
                format!("{m} (at offset {})", e.span.start)
            }
        })
    }

    fn expr_type_inner(&mut self, e: &Node<Expression>) -> Result<Ty> {
        match &e.node {
            Expression::Constant(c) => Ok(match &c.node {
                Constant::Integer(i) => integer_type_of(i),
                Constant::Character(_) => Ty::Int,
                Constant::Float(f) => {
                    if ast::parse_float(f)?.1 {
                        Ty::Float
                    } else {
                        Ty::Double
                    }
                }
            }),
            Expression::StringLiteral(sl) => {
                let n = string_bytes(&sl.node).len() as u64;
                Ok(Ty::Array(Box::new(Ty::Char), n))
            }
            Expression::Identifier(id) => {
                let name = &id.node.name;
                if let Some(sym) = self.lookup(name).map(sym_clone) {
                    return Ok(match sym {
                        Sym::Local { ty, .. } | Sym::Vla { ty, .. } | Sym::Data { ty, .. } => ty,
                        Sym::Enum(_) => Ty::Int,
                    });
                }
                if self.enum_consts.contains_key(name) {
                    return Ok(Ty::Int);
                }
                if let Some((_, ty)) = self.globals.get(name).cloned() {
                    return Ok(ty);
                }
                if let Some((ret, params, varargs)) = self.fn_sigs.get(name) {
                    return Ok(Ty::Pointer(Box::new(Ty::Func(
                        Box::new(ret.clone()),
                        params.clone(),
                        *varargs,
                    ))));
                }
                Err(format!("unknown identifier '{name}'"))
            }
            Expression::UnaryOperator(u) => match u.node.operator.node {
                UnaryOperator::Address => Ok(Ty::Pointer(Box::new(
                    self.expr_type(&u.node.operand)?,
                ))),
                UnaryOperator::Indirection => Ok(self.expr_type(&u.node.operand)?.pointee()),
                UnaryOperator::Negate => Ok(Ty::Int),
                _ => Ok(self.expr_type(&u.node.operand)?.promote()),
            },
            Expression::BinaryOperator(b) => {
                use BinaryOperator::*;
                Ok(match b.node.operator.node {
                    Equals | NotEquals | Less | Greater | LessOrEqual | GreaterOrEqual
                    | LogicalAnd | LogicalOr => Ty::Int,
                    Index => self.expr_type(&b.node.lhs)?.pointee(),
                    // C99 6.5.7p3: shifts take the type of the promoted
                    // left operand; the right operand does not participate.
                    ShiftLeft | ShiftRight => self.expr_type(&b.node.lhs)?.promote(),
                    _ => {
                        let l = self.expr_type(&b.node.lhs)?;
                        let r = self.expr_type(&b.node.rhs)?;
                        Ty::common(&l, &r).map_err(|e| e)?
                    }
                })
            }
            Expression::Member(m) => {
                let base = self.expr_type(&m.node.expression)?;
                let base = match m.node.operator.node {
                    MemberOperator::Direct => base,
                    MemberOperator::Indirect => base.pointee(),
                };
                Ok(base.field(&m.node.identifier.node.name)?.ty.clone())
            }
            Expression::Conditional(c) => self.expr_type(&c.node.then_expression),
            Expression::Cast(c) => {
                Ok(c.node.ty.clone())
            }
            Expression::Comma(list) => list
                .last()
                .map(|e| self.expr_type(e))
                .unwrap_or(Ok(Ty::Int)),
            Expression::Call(c) => {
                if let Expression::Identifier(id) = &c.node.callee.node {
                    if let Some((ret, _, _)) = self.fn_sigs.get(&id.node.name) {
                        return Ok(ret.clone());
                    }
                }
                Ok(Ty::Int)
            }
            Expression::CompoundLiteral(cl) => Ok(cl.node.ty.clone()),
            Expression::SizeOfTy(_) | Expression::SizeOfVal(_) => Ok(Ty::ULong),
            Expression::GenericSelection(g) => {
                let e = self.generic_pick(&g.node)?;
                self.expr_type(e)
            }
            Expression::Statement(s) => match &s.node {
                Statement::Compound(items) => match items.last().map(|i| &i.node) {
                    Some(BlockItem::Statement(s2)) => match &s2.node {
                        Statement::Expression(Some(e)) => self.expr_type(e),
                        _ => Ok(Ty::Int),
                    },
                    _ => Ok(Ty::Int),
                },
                _ => Ok(Ty::Int),
            },
            other => Err(format!("cannot type {other:?}")),
        }
    }
}
