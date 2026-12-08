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

//! Lowering to the codegen-facing AST: `DeclItem`s and `FunctionDefinition`.
use super::analyze::{base_info, declarator_type, fn_param_names, kr_params, vla_size_expr};
use super::super::env::Env;
use super::syntax::*;
use super::*;
use crate::types::Ty;


/// Lower a parsed declaration into [`DeclItem`]s. Registers typedefs and
/// enum constants in `env`.
pub fn build_declaration(
    specifiers: &[Node<DeclarationSpecifier>],
    declarators: &[Node<InitDeclarator>],
    env: &Env,
) -> Result<Vec<DeclItem>, String> {
    let mut enum_out = Vec::new();
    let base = base_info(specifiers, env, &mut enum_out)?;
    let mut items = Vec::new();
    for (name, val) in &base.enums {
        items.push(DeclItem {
            name: name.clone(),
            ty: Ty::Int,
            kind: DeclKind::EnumConst(*val),
            init: None,
            vla: None,
        });
    }

    for init_dec in declarators {
        let (name, ty) = declarator_type(
            base.ty.clone(),
            &init_dec.node.declarator.node,
            env,
            &mut Vec::new(),
        )?;
        let vla = vla_size_expr(&init_dec.node.declarator.node, env)?;
        if name.is_empty() {
            continue;
        }
        if base.typedef {
            env.add_typedef(name.clone(), ty.clone());
            items.push(DeclItem {
                name,
                ty,
                kind: DeclKind::Typedef,
                init: None,
                vla: None,
            });
            continue;
        }
        items.push(DeclItem {
            name,
            ty,
            kind: DeclKind::Object {
                is_static: base.is_static,
                is_extern: base.is_extern,
            },
            init: init_dec
                .node
                .initializer
                .as_ref()
                .map(|i| Box::new(i.clone())),
            vla,
        });
    }
    Ok(items)
}


/// Lower a function definition: merge K&R parameter declarations, resolve
/// the signature and register the parameter names.
pub fn build_function(
    specifiers: &[Node<DeclarationSpecifier>],
    declarator: &Declarator,
    kr_decls: &[Node<Declaration>],
    body: Node<Statement>,
    env: &Env,
) -> Result<FunctionDefinition, String> {
    let mut enum_out = Vec::new();
    let ret = base_info(specifiers, env, &mut enum_out)?;
    let mut enums = ret.enums.clone();
    let ret = ret.ty;
    let (name, ty) = declarator_type(ret, declarator, env, &mut Vec::new())?;
    let kr = kr_params(declarator, kr_decls)?;
    let (return_ty, plist, varargs, names) = if !kr.is_empty() {
        // Old-style definition: `f(x, y) int x; int y; { … }`
        let (names, tys): (Vec<_>, Vec<_>) = kr.into_iter().unzip();
        let ret = match ty {
            Ty::Func(ret, _, _) => *ret,
            _ => return Err(format!("{name}: not a function declarator")),
        };
        (ret, tys, false, names)
    } else {
        let (ret, plist, varargs) = match ty {
            Ty::Func(ret, plist, varargs) => (*ret, plist, varargs),
            _ => return Err(format!("{name}: not a function declarator")),
        };
        (ret, plist, varargs, fn_param_names(declarator))
    };
    let params = plist
        .into_iter()
        .enumerate()
        .map(|(i, ty)| Param {
            name: names.get(i).cloned().unwrap_or_default(),
            ty,
        })
        .collect();
    // Enum constants from K&R trailing declarations belong here too.
    for d in kr_decls {
        for item in &d.node.0 {
            if let DeclKind::EnumConst(v) = item.kind {
                enums.push((item.name.clone(), v));
            }
        }
    }
    Ok(FunctionDefinition {
        name,
        return_ty,
        params,
        varargs,
        enums,
        body,
    })
}

