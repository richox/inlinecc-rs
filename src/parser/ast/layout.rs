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

//! Struct and union layout: offsets, bit-fields, anonymous members.
use super::super::env::Env;
use super::syntax::*;
use super::*;
use crate::types::{align_up, BitField, StructField, StructInfo, StructRef, Ty};
use super::analyze::{base_type, declarator_type, require_complete};
use super::consteval::const_eval;


/// Resolve a struct/union reference or definition to its `StructRef`.
pub fn resolve_struct(
    st: &StructType,
    env: &Env,
    enum_out: &mut Vec<(String, i64)>,
) -> Result<StructRef, String> {
    let is_union = matches!(st.kind.node, StructKind::Union);

    match &st.declarations {
        // Reference: `struct P` — may be incomplete if used behind a pointer.
        None => {
            let tag = st
                .identifier
                .as_ref()
                .map(|i| i.node.name.clone())
                .ok_or("anonymous struct used without a definition")?;
            Ok(env.lookup_struct(&tag))
        }
        // Definition: `struct P { ... }` or an anonymous definition.
        Some(decls) => {
            let tag = match &st.identifier {
                Some(i) => i.node.name.clone(),
                None => env.fresh_anon(),
            };
            let sref = env.define_struct(&tag)?;

            let mut fields: Vec<FieldReq> = Vec::new();
            for d in decls {
                let f = match &d.node {
                    StructDeclaration::Field(f) => &f.node,
                    StructDeclaration::StaticAssert(_) => continue,
                };
                // Field specifiers are SpecifierQualifier; normalize to
                // DeclarationSpecifier so one type builder serves both.
                let mut specs: Vec<Node<DeclarationSpecifier>> = Vec::new();
                for sq in &f.specifiers {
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
                        SpecifierQualifier::Extension(_) => None,
                    };
                    if let Some(node) = decl {
                        specs.push(Node {
                            node,
                            span: sq.span,
                        });
                    }
                }
                let base = base_type(&specs, env, enum_out)?;
                if f.declarators.is_empty() {
                    // `union { … };` — anonymous member, no declarator at all.
                    anon_member(&tag, &base, &mut fields)?;
                    continue;
                }
                for sd in &f.declarators {
                    let (name, fty) = match &sd.node.declarator {
                        Some(d) => declarator_type(base.clone(), &d.node, env, &mut Vec::new())?,
                        None => {
                            anon_member(&tag, &base, &mut fields)?;
                            continue;
                        }
                    };
                    if name.is_empty() {
                        return Err(format!("{tag}: anonymous member not supported"));
                    }
                    require_complete(&fty, &format!("{tag}: member '{name}'"))?;
                    let bit = match &sd.node.bit_width {
                        Some(w) => {
                            let width = const_eval(w, &env.enums.borrow(), enum_out)?;
                            if width < 0 || width > 255 {
                                return Err(format!("{tag}: bad bit-field width"));
                            }
                            // Enum bit-fields load unsigned (GCC); other
                            // bit-fields follow their declared signedness.
                            let is_enum = f.specifiers.iter().any(|sq| {
                                matches!(&sq.node,
                                    SpecifierQualifier::TypeSpecifier(ts)
                                        if matches!(ts.node, TypeSpecifier::Enum(_)))
                            });
                            Some((width as u8, fty.is_signed() && !is_enum))
                        }
                        None => None,
                    };
                    fields.push((name, fty, bit));
                }
            }

            let (layout, size, align) = layout_fields(fields, is_union)?;
            let info = StructInfo {
                is_union,
                fields: expand_anon_members(layout.clone()),
                members: layout,
                size,
                align,
            };
            match sref.info() {
                // A replayed action (the parser re-runs one when reporting a
                // syntax error) redefines the same tag with the same layout;
                // accept it. A different layout is a genuine redefinition.
                Some(existing) if *existing == info => {}
                Some(_) => return Err(format!("redefinition of '{tag}'")),
                None => sref.complete(info),
            }
            Ok(sref)
        }
    }
}


/// repr(C) layout: each field at the next aligned offset; unions overlay at 0.
/// A member as declared, before layout: `bit` is `(width, unsigned)` for
/// a bit-field.
fn layout_fields(
    fields: Vec<FieldReq>,
    is_union: bool,
) -> Result<(Vec<StructField>, u64, u64), String> {
    let mut out = Vec::new();
    let mut offset = 0u64;
    let mut align = 1u64;
    // Current bit-field allocation unit: (byte offset, bits used).
    let mut bits: Option<(u64, u8, u64)> = None;
    for (name, ty, bit) in fields {
        let a = ty.align().max(1);
        if let Some((width, signed)) = bit {
            if width == 0 {
                return Err(format!("{name}: zero-width bit-field not supported"));
            }
            let unit = ty.size().max(1);
            if (width as u64) > unit * 8 {
                return Err(format!("{name}: bit-field too wide for its type"));
            }
            let (off, bit_off) = if is_union {
                (0u64, 0u8)
            } else {
                match bits {
                    Some((uoff, used, uunit))
                        if uunit == unit && used + width <= (unit * 8) as u8 =>
                    {
                        (uoff, used)
                    }
                    _ => {
                        let off = align_up(offset, unit);
                        offset = off + unit;
                        bits = Some((off, width, unit));
                        (off, 0)
                    }
                }
            };
            if !is_union {
                if let Some((uoff, used, uunit)) = bits {
                    if uoff == off && uunit == unit {
                        bits = Some((off, used.max(bit_off + width), unit));
                    }
                }
            }
            align = align.max(unit);
            out.push(StructField {
                name,
                ty,
                offset: off,
                bit: Some(BitField {
                    bit_off,
                    width,
                    unit,
                    signed,
                }),
            });
        } else {
            bits = None;
            let s = ty.size();
            if is_union {
                offset = offset.max(align_up(s, a));
                out.push(StructField {
                    name,
                    ty,
                    offset: 0,
                    bit: None,
                });
            } else {
                let off = align_up(offset, a);
                offset = off + s;
                out.push(StructField {
                    name,
                    ty,
                    offset: off,
                    bit: None,
                });
            }
            align = align.max(a);
        }
    }
    Ok((out, align_up(offset, align), align))
}


/// Marker name for an anonymous struct/union member slot before expansion.
/// Contains NUL, so it can never collide with a C identifier.
type FieldReq = (String, Ty, Option<(u8, bool)>);

fn anon_member(tag: &str, base: &Ty, fields: &mut Vec<FieldReq>) -> Result<(), String> {
    match base {
        Ty::Struct(_) => {
            require_complete(base, &format!("{tag}: anonymous member"))?;
            fields.push((ANON_MEMBER.to_string(), base.clone(), None));
            Ok(())
        }
        _ => Err(format!(
            "{tag}: anonymous member must be a struct or union"
        )),
    }
}


/// Replace each anonymous-member slot with the inner aggregate's fields at
/// the slot's offset. Inner offsets are relative to the inner aggregate;
/// nested anonymous members were already flattened when it was defined.
fn expand_anon_members(layout: Vec<StructField>) -> Vec<StructField> {
    let mut out = Vec::with_capacity(layout.len());
    for f in layout {
        if f.name == ANON_MEMBER {
            if let Ty::Struct(s) = &f.ty {
                if let Some(info) = s.info() {
                    for inner in &info.fields {
                        out.push(StructField {
                            name: inner.name.clone(),
                            ty: inner.ty.clone(),
                            offset: f.offset + inner.offset,
                            bit: inner.bit.clone(),
                        });
                    }
                }
            }
            continue;
        }
        out.push(f);
    }
    out
}

/// One type constructor from a declarator, collected name-outward.

/// Resolve a declarator against `base`, returning the declared name and full type.
const ANON_MEMBER: &str = "\0anon";

