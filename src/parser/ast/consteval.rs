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

//! Integer and float constant evaluation, and address constants.
use super::literals::{parse_char, parse_float, parse_integer};
use super::*;
use crate::types::Ty;
use std::collections::HashMap;


/// Integer constant evaluation: enough for array sizes, enum values and case labels.
pub fn const_eval(
    expr: &Node<Expression>,
    enums: &HashMap<String, i64>,
    enum_out: &mut Vec<(String, i64)>,
) -> Result<i64, String> {
    const_eval_inner(expr, enums, enum_out)
}

fn const_eval_inner(
    expr: &Node<Expression>,
    enums: &HashMap<String, i64>,
    enum_out: &mut Vec<(String, i64)>,
) -> Result<i64, String> {
    match &expr.node {
        Expression::Constant(c) => match &c.node {
            Constant::Integer(i) => parse_integer(i),
            Constant::Character(s) => Ok(parse_char(s)),
            Constant::Float(_) => Err("float constant in integer context".into()),
        },
        Expression::Identifier(id) => {
            let name = &id.node.name;
            if let Some((_, v)) = enum_out.iter().rev().find(|(n, _)| n == name) {
                return Ok(*v);
            }
            if let Some(v) = enums.get(name) {
                return Ok(*v);
            }
            Err(format!("non-constant expression ('{name}')"))
        }
        Expression::UnaryOperator(u) => {
            let v = const_eval_inner(&u.node.operand, enums, enum_out)?;
            Ok(match u.node.operator.node {
                UnaryOperator::Plus => v,
                UnaryOperator::Minus => v.wrapping_neg(),
                UnaryOperator::Complement => !v,
                UnaryOperator::Negate => {
                    if v != 0 {
                        0
                    } else {
                        1
                    }
                }
                _ => return Err("non-constant unary operator".into()),
            })
        }
        Expression::BinaryOperator(b) => {
            let l = const_eval_inner(&b.node.lhs, enums, enum_out)?;
            let r = const_eval_inner(&b.node.rhs, enums, enum_out)?;
            Ok(match b.node.operator.node {
                BinaryOperator::Plus => l.wrapping_add(r),
                BinaryOperator::Minus => l.wrapping_sub(r),
                BinaryOperator::Multiply => l.wrapping_mul(r),
                BinaryOperator::Divide => {
                    if r == 0 {
                        return Err("division by zero in constant".into());
                    }
                    l.wrapping_div(r)
                }
                BinaryOperator::Modulo => {
                    if r == 0 {
                        return Err("division by zero in constant".into());
                    }
                    l.wrapping_rem(r)
                }
                BinaryOperator::ShiftLeft => l.wrapping_shl(r as u32),
                BinaryOperator::ShiftRight => l.wrapping_shr(r as u32),
                BinaryOperator::BitwiseAnd => l & r,
                BinaryOperator::BitwiseOr => l | r,
                BinaryOperator::BitwiseXor => l ^ r,
                BinaryOperator::Less => (l < r) as i64,
                BinaryOperator::Greater => (l > r) as i64,
                BinaryOperator::LessOrEqual => (l <= r) as i64,
                BinaryOperator::GreaterOrEqual => (l >= r) as i64,
                BinaryOperator::Equals => (l == r) as i64,
                BinaryOperator::NotEquals => (l != r) as i64,
                BinaryOperator::LogicalAnd => ((l != 0) && (r != 0)) as i64,
                BinaryOperator::LogicalOr => ((l != 0) || (r != 0)) as i64,
                _ => return Err("non-constant binary operator".into()),
            })
        }
        Expression::Conditional(c) => {
            let cond = const_eval_inner(&c.node.condition, enums, enum_out)?;
            if cond != 0 {
                const_eval_inner(&c.node.then_expression, enums, enum_out)
            } else {
                const_eval_inner(&c.node.else_expression, enums, enum_out)
            }
        }
        Expression::Comma(list) => {
            let last = list.last().ok_or("empty comma expression")?;
            const_eval_inner(last, enums, enum_out)
        }
        Expression::SizeOfTy(s) => Ok(s.node.0.size() as i64),
        Expression::Cast(c) => {
            let v = const_eval_inner(&c.node.expression, enums, enum_out)?;
            Ok(fit_to(v, &c.node.ty))
        }
        _ => Err("non-constant expression".into()),
    }
}

fn fit_to(v: i64, t: &Ty) -> i64 {
    match t {
        Ty::Bool => (v != 0) as i64,
        Ty::Char => v as u8 as i8 as i64,
        Ty::UChar => v as u8 as i64,
        Ty::Short => v as u16 as i16 as i64,
        Ty::UShort => v as u16 as i64,
        Ty::Int | Ty::UInt => v as u32 as i32 as i64,
        _ => v,
    }
}


/// Address constant (C11 6.6p9) for static initializers: `&x`, a cast of
/// one, or one shifted by an integer constant. Returns (symbol, addend).
pub fn addr_const(expr: &Node<Expression>, enums: &HashMap<String, i64>) -> Option<(String, i64)> {
    match &expr.node {
        Expression::Identifier(id) => {
            // A bare identifier in an initializer is a function designator
            // (objects need `&`); it decays to the function's address.
            Some((id.node.name.clone(), 0))
        }
        Expression::UnaryOperator(u) => {
            if u.node.operator.node == UnaryOperator::Address {
                if let Expression::Identifier(id) = &u.node.operand.node {
                    return Some((id.node.name.clone(), 0));
                }
            }
            None
        }
        Expression::Cast(c) => addr_const(&c.node.expression, enums),
        Expression::BinaryOperator(b) => {
            let add = |k: i64, base: (String, i64)| Some((base.0, base.1 + k));
            match b.node.operator.node {
                BinaryOperator::Plus => {
                    if let Some(base) = addr_const(&b.node.lhs, enums) {
                        return add(const_eval(b.node.rhs.as_ref(), enums, &mut Vec::new()).ok()?, base);
                    }
                    if let Some(base) = addr_const(&b.node.rhs, enums) {
                        return add(const_eval(b.node.lhs.as_ref(), enums, &mut Vec::new()).ok()?, base);
                    }
                    None
                }
                BinaryOperator::Minus => {
                    let base = addr_const(&b.node.lhs, enums)?;
                    add(-const_eval(b.node.rhs.as_ref(), enums, &mut Vec::new()).ok()?, base)
                }
                _ => None,
            }
        }
        _ => None,
    }
}


/// Float constant evaluation for initializers.
pub fn const_eval_f64(expr: &Node<Expression>) -> Result<f64, String> {
    match &expr.node {
        Expression::Constant(c) => match &c.node {
            Constant::Float(f) => Ok(parse_float(f)?.0),
            Constant::Integer(i) => parse_integer(i).map(|v| v as f64),
            Constant::Character(s) => Ok(parse_char(s) as f64),
        },
        Expression::UnaryOperator(u) => {
            let v = const_eval_f64(&u.node.operand)?;
            Ok(match u.node.operator.node {
                UnaryOperator::Plus => v,
                UnaryOperator::Minus => -v,
                _ => return Err("non-constant unary operator".into()),
            })
        }
        Expression::BinaryOperator(b) => {
            let l = const_eval_f64(&b.node.lhs)?;
            let r = const_eval_f64(&b.node.rhs)?;
            Ok(match b.node.operator.node {
                BinaryOperator::Plus => l + r,
                BinaryOperator::Minus => l - r,
                BinaryOperator::Multiply => l * r,
                BinaryOperator::Divide => l / r,
                _ => return Err("non-constant binary operator".into()),
            })
        }
        Expression::Cast(c) => const_eval_f64(&c.node.expression),
        Expression::Comma(list) => list
            .last()
            .map(const_eval_f64)
            .unwrap_or(Err("empty comma expression".to_string())),
        _ => Err("non-constant float expression".into()),
    }
}

