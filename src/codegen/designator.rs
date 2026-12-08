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

//! Designators and initializer sizing: which slot each item fills.

use super::*;

/// What a fill walker needs from its consumer: how to classify a
/// brace-less expression, and what to do with each filled slot.
pub(crate) trait FillVisitor {
    /// Whether a brace-less expression initializes the whole subobject
    /// (`ls`, `*pls`, a compound literal) instead of eliding into it.
    fn is_agg(&mut self, e: &Node<Expression>) -> bool;
    /// One filled slot: `off` relative to the object of `ty`.
    fn slot(&mut self, off: u64, fty: &Ty, item: &Node<InitializerListItem>) -> Result<()>;
}

/// Walk an initializer list the way all fills do: brace elision,
/// superfluous-brace flattening, strings, aggregate expressions, and
/// designator chains/ranges. Calls `v.slot` for every filled slot.
pub(crate) fn walk_items(
    ty: &Ty,
    items: &[Node<InitializerListItem>],
    enums: &HashMap<String, i64>,
    cursor: &mut InitCursor,
    v: &mut dyn FillVisitor,
) -> Result<()> {
    let mut work: Vec<&Node<InitializerListItem>> = items.iter().collect();
    let mut wi = 0;
    while wi < work.len() {
        let item = work[wi];
        wi += 1;
        let is_string = matches!(&item.node.initializer.node,
            Initializer::Expression(e) if matches!(e.node, Expression::StringLiteral(_)));
        let agg_expr = match &item.node.initializer.node {
            Initializer::Expression(e) => v.is_agg(e),
            _ => false,
        };
        let grouped = matches!(item.node.initializer.node, Initializer::List(_))
            || is_string
            || agg_expr
            || matches!(&item.node.initializer.node,
                Initializer::Expression(e)
                    if matches!(e.node, Expression::CompoundLiteral(_)));
        // Superfluous braces around a scalar slot: the contents are just
        // more items of the enclosing sequence.
        if grouped
            && item.node.designation.is_empty()
            && let Initializer::List(inner) = &item.node.initializer.node
            && cursor.next_is_scalar()?
        {
            for k in (0..inner.len()).rev() {
                work.insert(wi, &inner[k]);
            }
            continue;
        }
        let designated = !item.node.designation.is_empty();
        let targets: Vec<(u64, Ty)> = if designated {
            designator_slots(ty, &item.node.designation, enums)?
        } else if is_string {
            vec![cursor.next_string_slot()?]
        } else {
            vec![cursor.next_target(grouped)?]
        };
        for (off, fty) in targets {
            if designated {
                cursor.advance_past(off);
            }
            v.slot(off, &fty, item)?;
        }
    }
    Ok(())
}

/// Dry-run an initializer the way the fill loops do — brace elision,
/// superfluous braces, strings, aggregate expressions, designator chains
/// and ranges — writing nothing. Returns the furthest byte the fill would
/// touch (relative to the object start) and the top-level cursor.
pub(crate) fn probe_init(
    ty: &Ty,
    items: &[Node<InitializerListItem>],
    enums: &HashMap<String, i64>,
    is_agg: &mut dyn FnMut(&Node<Expression>) -> bool,
) -> Result<(u64, InitCursor)> {
    let mut cursor = InitCursor::new(ty)?;
    let mut extent = 0u64;
    let mut v = Probe {
        is_agg,
        base: 0,
        extent: &mut extent,
        enums,
    };
    walk_items(ty, items, enums, &mut cursor, &mut v)?;
    Ok((extent, cursor))
}

struct Probe<'a, 'b, 'e> {
    is_agg: &'a mut dyn FnMut(&Node<Expression>) -> bool,
    base: u64,
    extent: &'b mut u64,
    enums: &'e HashMap<String, i64>,
}

impl<'a, 'b, 'e> FillVisitor for Probe<'a, 'b, 'e> {
    fn is_agg(&mut self, e: &Node<Expression>) -> bool {
        (self.is_agg)(e)
    }

    fn slot(&mut self, off: u64, fty: &Ty, item: &Node<InitializerListItem>) -> Result<()> {
        let base = self.base + off;
        *self.extent = (*self.extent).max(base + fty.size().max(1));
        if let Initializer::List(inner) = &item.node.initializer.node {
            // A nested aggregate fill touches its own subobject only.
            let mut sub = InitCursor::new(fty)?;
            let mut sub_extent = 0u64;
            let mut pv = Probe {
                is_agg: self.is_agg,
                base: 0,
                extent: &mut sub_extent,
                enums: self.enums,
            };
            walk_items(fty, inner, self.enums, &mut sub, &mut pv)?;
            *self.extent = (*self.extent).max(base + fty.size().max(1).max(sub_extent));
        }
        Ok(())
    }
}

pub(crate) fn size_unsized(ty: &Ty, init: Option<&Node<Initializer>>, enums: &HashMap<String, i64>) -> Result<Ty> {
    let (elem, init) = match (ty, init) {
        (Ty::Array(elem, 0), Some(init)) => (elem, init),
        _ => return Ok(ty.clone()),
    };
    let n = match &init.node {
        Initializer::Expression(e) => {
            if let Expression::StringLiteral(sl) = &e.node {
                string_init(&sl.node, elem)?.1
            } else {
                return Ok(ty.clone());
            }
        }
        Initializer::List(items) => {
            // Dry-run the fill: brace elision can span elements
            // (`T a[] = { s1fields..., s2fields... }` flat), so the item
            // count is not the element count.
            let probe = Ty::Array(Box::new((**elem).clone()), u64::MAX);
            let (_, cursor) = probe_init(&probe, items, enums, &mut |_| false)?;
            cursor.top_index()
        }
    };
    Ok(Ty::Array(Box::new((**elem).clone()), n))
}

/// Index from an array designator like `[2] = …`.
pub(crate) fn designator_index(d: &Node<Designator>, enums: &HashMap<String, i64>) -> Result<usize> {
    match &d.node {
        Designator::Index(e) => {
            let v = ast::const_eval(e, enums, &mut Vec::new())?;
            if v < 0 {
                return Err("negative designator index".into());
            }
            Ok(v as usize)
        }
        Designator::Member(_) => {
            Err("struct designated initializers not supported".into())
        }
        Designator::Range(_) => Err("range designated initializers not supported".into()),
    }
}

/// Resolve the subobject a designated initializer item targets inside `ty`.
/// Every slot a designation covers: `.a.b` walks the chain, and a GNU
/// range `[a ... b]` as the last step names one slot per index.
pub(crate) fn designator_slots(
    ty: &Ty,
    ds: &[Node<Designator>],
    enums: &HashMap<String, i64>,
) -> Result<Vec<(u64, Ty)>> {
    if ds.is_empty() {
        return Err("empty designation".into());
    }
    let mut base = 0u64;
    let mut cur = ty.strip_qual().clone();
    for d in &ds[..ds.len() - 1] {
        let (off, t) = designator_target(&cur, d, enums)?;
        base += off;
        cur = t;
    }
    let last = &ds[ds.len() - 1];
    if let Designator::Range(r) = &last.node {
        let elem = match cur.strip_qual() {
            Ty::Array(elem, _) => elem.clone(),
            _ => return Err("array designator for non-array".into()),
        };
        let from = ast::const_eval(&r.node.from, enums, &mut Vec::new())?;
        let to = ast::const_eval(&r.node.to, enums, &mut Vec::new())?;
        if from < 0 || to < from {
            return Err("bad range designator".into());
        }
        let esize = elem.size().max(1);
        return Ok((from..=to)
            .map(|i| (base + i as u64 * esize, (*elem).clone()))
            .collect());
    }
    let (off, t) = designator_target(&cur, last, enums)?;
    Ok(vec![(base + off, t)])
}

pub(crate) fn designator_target(ty: &Ty, d: &Node<Designator>, enums: &HashMap<String, i64>) -> Result<(u64, Ty)> {
    let ty = ty.strip_qual();
    match &d.node {
        Designator::Member(id) => {
            let f = ty.field(&id.node.name)?;
            Ok((f.offset as u64, f.ty.clone()))
        }
        Designator::Index(_) => {
            let elem = match ty {
                Ty::Array(elem, _) => elem.clone(),
                _ => return Err("array designator for non-array".into()),
            };
            let idx = designator_index(d, enums)? as u64;
            Ok((idx * elem.size().max(1), *elem))
        }
        Designator::Range(_) => Err("range designated initializers not supported".into()),
    }
}
