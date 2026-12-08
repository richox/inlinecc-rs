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

//! Semantic analysis: declaration specifiers and declarators resolve
//! to `Ty` values.
use super::super::env::Env;
use super::syntax::*;
use super::*;
use crate::types::Ty;
use std::collections::HashMap;
use super::consteval::const_eval;
use super::layout::resolve_struct;

pub fn require_complete(ty: &Ty, what: &str) -> Result<(), String> {
    if let Ty::Struct(s) = ty {
        if !s.is_complete() {
            return Err(format!("{what}: incomplete type '{}'", s.name));
        }
    }
    Ok(())
}

/// Everything a specifier list says besides the base type.
pub struct BaseInfo {
    pub ty: Ty,
    pub typedef: bool,
    pub is_static: bool,
    pub is_extern: bool,
    /// Enum constants defined inline, with their values.
    pub enums: Vec<(String, i64)>,
}


/// Adapter for `peg` fallible actions: record the message in `env.error`
/// and return a static label (peg's error channel is `&'static str`).
pub fn fail<T>(res: Result<T, String>, env: &Env) -> Result<T, &'static str> {
    res.map_err(|e| {
        let mut slot = env.error.borrow_mut();
        if slot.is_none() {
            *slot = Some(e);
        }
        "type error"
    })
}


/// Build the base type from a list of declaration specifiers.
pub fn base_info(
    specifiers: &[Node<DeclarationSpecifier>],
    env: &Env,
    enum_out: &mut Vec<(String, i64)>,
) -> Result<BaseInfo, String> {
    let mut n_long = 0;
    let mut n_short = 0;
    let mut n_char = 0;
    let mut n_void = 0;
    let mut n_bool = 0;
    let mut n_float = 0;
    let mut n_double = 0;
    let mut n_unsigned = 0;
    let mut n_const = 0;
    let mut result: Option<Ty> = None;
    let mut typedef = false;
    let mut is_static = false;
    let mut is_extern = false;
    let enum_start = enum_out.len();

    for spec in specifiers {
        match &spec.node {
            DeclarationSpecifier::TypeSpecifier(ts) => match &ts.node {
                TypeSpecifier::Void => n_void += 1,
                TypeSpecifier::Char => n_char += 1,
                TypeSpecifier::Short => n_short += 1,
                TypeSpecifier::Int => {}
                TypeSpecifier::Long => n_long += 1,
                TypeSpecifier::Signed => {}
                TypeSpecifier::Unsigned => n_unsigned += 1,
                TypeSpecifier::Bool => n_bool += 1,
                TypeSpecifier::TypedefName(id) => {
                    let name = &id.node.name;
                    let t = env
                        .typedefs
                        .borrow()
                        .get(name)
                        .cloned()
                        .ok_or_else(|| format!("unknown type name '{name}'"))?;
                    result = Some(t);
                }
                TypeSpecifier::Enum(enumeration) => {
                    let mut next = 0i64;
                    for e in &enumeration.node.enumerators {
                        let val = match &e.node.expression {
                            Some(expr) => const_eval(expr, &env.enums.borrow(), enum_out)?,
                            None => next,
                        };
                        let name = e.node.identifier.node.name.clone();
                        enum_out.push((name.clone(), val));
                        env.enums.borrow_mut().insert(name, val);
                        next = val.wrapping_add(1);
                    }
                    result = Some(Ty::Int);
                }
                TypeSpecifier::Struct(st) => {
                    result = Some(Ty::Struct(resolve_struct(&st.node, env, enum_out)?));
                }
                TypeSpecifier::Float => n_float += 1,
                TypeSpecifier::Double => n_double += 1,
                TypeSpecifier::TS18661Float(_) => {
                    return Err("TS 18661 float types not supported".into())
                }
                TypeSpecifier::Complex
                | TypeSpecifier::Atomic(_)
                | TypeSpecifier::TypeOf(_) => {
                    return Err("unsupported type specifier".into())
                }
            },
            DeclarationSpecifier::StorageClass(sc) => match sc.node {
                StorageClassSpecifier::ThreadLocal => {
                    return Err("_Thread_local is not supported".into());
                }
                StorageClassSpecifier::Typedef => typedef = true,
                StorageClassSpecifier::Static => is_static = true,
                StorageClassSpecifier::Extern => is_extern = true,
                StorageClassSpecifier::Auto | StorageClassSpecifier::Register => {}
            },
            DeclarationSpecifier::TypeQualifier(tq) => {
                if matches!(tq.node, TypeQualifier::Volatile) {
                    return Err("volatile is not supported (semantics not implemented)".into());
                }
                if matches!(tq.node, TypeQualifier::Const) {
                    n_const += 1;
                }
            }
            DeclarationSpecifier::Function(_)
            | DeclarationSpecifier::Alignment(_)
            | DeclarationSpecifier::Extension(_) => {}
        }
    }

    let wrap = |t: Ty| -> Ty {
        if n_const > 0 {
            Ty::Qual(Box::new(t))
        } else {
            t
        }
    };

    let ty = if let Some(t) = result {
        wrap(t)
    } else {
        let unsigned = n_unsigned > 0;
        wrap(if n_void > 0 {
            Ty::Void
        } else if n_double > 0 {
            if n_long > 0 {
                Ty::LongDouble
            } else {
                Ty::Double
            }
        } else if n_float > 0 {
            Ty::Float
        } else if n_bool > 0 {
            Ty::Bool
        } else if n_char > 0 {
            if unsigned {
                Ty::UChar
            } else {
                Ty::Char
            }
        } else if n_short > 0 {
            if unsigned {
                Ty::UShort
            } else {
                Ty::Short
            }
        } else if n_long > 0 {
            if unsigned {
                Ty::ULong
            } else {
                Ty::Long
            }
        } else if unsigned {
            Ty::UInt
        } else {
            Ty::Int
        })
    };

    // Copy rather than drain: nested resolution (struct members) shares
    // `enum_out`, and the outermost caller must still see those constants.
    let enums: Vec<(String, i64)> = enum_out[enum_start..].to_vec();
    Ok(BaseInfo {
        ty,
        typedef,
        is_static,
        is_extern,
        enums,
    })
}


/// Convenience wrapper: just the base type.
pub fn base_type(
    specifiers: &[Node<DeclarationSpecifier>],
    env: &Env,
    enum_out: &mut Vec<(String, i64)>,
) -> Result<Ty, String> {
    Ok(base_info(specifiers, env, enum_out)?.ty)
}


/// Type of a `TypeName` (casts, sizeof, compound literals).
pub fn type_name_to_ty(tn: &TypeName, env: &Env) -> Result<Ty, String> {
    let mut specs: Vec<Node<DeclarationSpecifier>> = Vec::new();
    for sq in &tn.specifiers {
        let decl = match &sq.node {
            SpecifierQualifier::TypeSpecifier(ts) => {
                Some(DeclarationSpecifier::TypeSpecifier(Node {
                    node: ts.node.clone(),
                    span: ts.span,
                }))
            }
            SpecifierQualifier::TypeQualifier(tq) => {
                Some(DeclarationSpecifier::TypeQualifier(Node {
                    node: tq.node.clone(),
                    span: tq.span,
                }))
            }
            _ => None,
        };
        if let Some(node) = decl {
            specs.push(Node {
                node,
                span: sq.span,
            });
        }
    }
    let mut enum_out = Vec::new();
    let base = base_type(&specs, env, &mut enum_out)?;
    match &tn.declarator {
        Some(d) => {
            let (_, t) = declarator_type(base, &d.node, env, &mut enum_out)?;
            Ok(t)
        }
        None => Ok(base),
    }
}


/// An unnamed member without a declarator must be an anonymous struct/union
/// (C11 6.7.2.1p13); it occupies a slot like any member and later exposes
/// its own fields on the enclosing aggregate.
/// One type constructor from a declarator, collected name-outward.
enum Cons {
    Ptr,
    Arr(u64),
    Func(Vec<Ty>, bool), // param types, varargs
}

pub fn declarator_type(
    base: Ty,
    declarator: &Declarator,
    env: &Env,
    enum_out: &mut Vec<(String, i64)>,
) -> Result<(String, Ty), String> {
    let mut cons = Vec::new();
    let name = collect_declarator(declarator, &mut cons, env, enum_out)?;
    let mut ty = base;
    for c in cons.iter().rev() {
        ty = match c {
            Cons::Ptr => Ty::Pointer(Box::new(ty)),
            Cons::Arr(n) => {
                if matches!(ty, Ty::Array(_, 0)) {
                    return Err("array of incomplete type".into());
                }
                Ty::Array(Box::new(ty), *n)
            }
            Cons::Func(params, varargs) => Ty::Func(Box::new(ty), params.clone(), *varargs),
        };
    }
    Ok((name, ty))
}


/// The size expression of the outermost variable-length array dimension, if
/// the declarator has one (C11 6.7.6.2p5). Inner dimensions must be constant.
pub fn vla_size_expr(
    declarator: &Declarator,
    env: &Env,
) -> Result<Option<Box<Node<Expression>>>, String> {
    let mut n_dims = 0;
    let mut vla = None;
    for d in &declarator.derived {
        if let DerivedDeclarator::Array(arr) = &d.node {
            n_dims += 1;
            if let ArraySize::VariableExpression(e) | ArraySize::StaticExpression(e) = &arr.node.size
            {
                if const_eval(e, &env.enums.borrow(), &mut Vec::new()).is_err() {
                    // Only the outermost dimension may vary: inner ones feed
                    // stride computations.
                    if vla.is_some() || n_dims > 1 {
                        return Err(
                            "multi-dimensional variable-length array not supported".into()
                        );
                    }
                    vla = Some(e.clone());
                }
            }
        }
    }
    Ok(vla)
}


/// Parameter names of a function declarator, in order. Empty when unnamed.
pub fn fn_param_names(decl: &Declarator) -> Vec<String> {
    // The parameters that belong to the *name* are those of the `Function`
    // suffix nearest it: a parenthesised declarator nests that part inside
    // (`int (*f(int a, int b))(int c, int d)` — `f` takes `a, b`; the outer
    // `(int c, int d)` describes the return type).
    fn walk(d: &Declarator) -> Option<Vec<String>> {
        if let DeclaratorKind::Declarator(inner) = &d.kind.node {
            if let Some(n) = walk(&inner.node) {
                return Some(n);
            }
        }
        for der in &d.derived {
            if let DerivedDeclarator::Function(f) = &der.node {
                return Some(
                    f.node
                        .parameters
                        .iter()
                        .map(|p| match &p.node.declarator {
                            Some(d) => declarator_name(&d.node).unwrap_or_default(),
                            None => String::new(),
                        })
                        .collect(),
                );
            }
        }
        None
    }
    walk(decl).unwrap_or_default()
}

fn declarator_name(decl: &Declarator) -> Option<String> {
    match &decl.kind.node {
        DeclaratorKind::Identifier(id) => Some(id.node.name.clone()),
        DeclaratorKind::Declarator(inner) => declarator_name(&inner.node),
        DeclaratorKind::Abstract => None,
    }
}

fn collect_declarator(
    declarator: &Declarator,
    out: &mut Vec<Cons>,
    env: &Env,
    enum_out: &mut Vec<(String, i64)>,
) -> Result<String, String> {
    // Innermost (parenthesised) declarator binds closest to the name.
    let name = match &declarator.kind.node {
        DeclaratorKind::Identifier(id) => id.node.name.clone(),
        DeclaratorKind::Declarator(inner) => collect_declarator(&inner.node, out, env, enum_out)?,
        DeclaratorKind::Abstract => String::new(),
    };

    // Suffixes bind tighter than the pointer prefix.
    for d in &declarator.derived {
        match &d.node {
            DerivedDeclarator::Pointer(_) => {}
            DerivedDeclarator::Array(arr) => {
                let n = match &arr.node.size {
                    ArraySize::VariableExpression(e) | ArraySize::StaticExpression(e) => {
                        // A non-constant size means a variable-length array;
                        // the code generator measures it at runtime (0 marks
                        // "size not statically known").
                        match const_eval(e, &env.enums.borrow(), enum_out) {
                            Ok(v) => v as u64,
                            Err(err) if err.starts_with("non-constant expression") => 0,
                            Err(err) => return Err(err),
                        }
                    }
                    ArraySize::Unknown | ArraySize::VariableUnknown => 0,
                };
                out.push(Cons::Arr(n as u64));
            }
            DerivedDeclarator::Function(f) => {
                let (params, varargs) = param_types(&f.node, env, enum_out)?;
                out.push(Cons::Func(params, varargs));
            }
            // `f()` is an old-style empty identifier list — unspecified
            // parameters, not variadic. A real K&R list still has names.
            DerivedDeclarator::KRFunction(ids) => {
                out.push(Cons::Func(Vec::new(), !ids.is_empty()))
            }
            DerivedDeclarator::Block(_) => return Err("blocks are not supported".into()),
        }
    }
    for d in &declarator.derived {
        if let DerivedDeclarator::Pointer(_) = d.node {
            out.push(Cons::Ptr);
        }
    }
    Ok(name)
}

fn param_types(
    f: &FunctionDeclarator,
    env: &Env,
    enum_out: &mut Vec<(String, i64)>,
) -> Result<(Vec<Ty>, bool), String> {
    let varargs = matches!(f.ellipsis, Ellipsis::Some);
    let mut params = Vec::new();
    for p in &f.parameters {
        let pd = &p.node;
        let base = base_type(&pd.specifiers, env, enum_out)?;
        if base == Ty::Void && pd.declarator.is_none() {
            continue; // `f(void)`
        }
        let ty = match &pd.declarator {
            Some(d) => {
                let (_, t) = declarator_type(base, &d.node, env, enum_out)?;
                t
            }
            None => base,
        };
        // array / function parameters decay to pointers
        let ty = match ty {
            Ty::Array(elem, _) => Ty::Pointer(elem),
            Ty::Func(ret, _, _) => Ty::Pointer(Box::new(Ty::Func(ret, Vec::new(), false))),
            other => other,
        };
        params.push(ty);
    }
    Ok((params, varargs))
}


/// K&R definition parameters: the identifier list gives names and order,
/// the trailing declarations give types. A name without a declaration is
/// `int` (implicit int).
pub fn kr_params(
    declarator: &Declarator,
    declarations: &[Node<Declaration>],
) -> Result<Vec<(String, Ty)>, String> {
    let mut names = Vec::new();
    collect_kr_names(declarator, &mut names);

    let mut types: HashMap<String, Ty> = HashMap::new();
    for d in declarations {
        for item in &d.node.0 {
            // parameters of array/function type decay to pointers
            let ty = match &item.ty {
                Ty::Array(elem, _) => Ty::Pointer(elem.clone()),
                Ty::Func(ret, _, _) => Ty::Pointer(Box::new(Ty::Func(ret.clone(), Vec::new(), false))),
                other => other.clone(),
            };
            types.insert(item.name.clone(), ty);
        }
    }

    Ok(names
        .into_iter()
        .map(|n| {
            let t = types.remove(&n).unwrap_or(Ty::Int);
            (n, t)
        })
        .collect())
}

fn collect_kr_names(declarator: &Declarator, out: &mut Vec<String>) {
    for d in &declarator.derived {
        if let DerivedDeclarator::KRFunction(ids) = &d.node {
            for id in ids {
                out.push(id.node.name.clone());
            }
        }
    }
    if let DeclaratorKind::Declarator(inner) = &declarator.kind.node {
        collect_kr_names(&inner.node, out);
    }
}

