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

//! Struct and union layout: fields, bit-fields, tags.

use super::Ty;
use std::rc::Rc;
use std::cell::OnceCell;

/// A struct or union field, with its byte offset from the aggregate start.
#[derive(Debug, Clone, PartialEq)]
pub struct StructField {
    pub name: String,
    pub ty: Ty,
    /// Byte offset of the member, or of its storage unit for a bit-field.
    pub offset: u64,
    /// Bit-field layout inside the storage unit at `offset`.
    pub bit: Option<BitField>,
}

/// A bit-field: `width` bits starting at `bit_off` inside the `unit`-byte
/// storage unit at `StructField::offset`.
#[derive(Debug, Clone, PartialEq)]
pub struct BitField {
    pub bit_off: u8,
    pub width: u8,
    pub unit: u64,
    /// Sign-extend on load. Enum bit-fields load unsigned (GCC).
    pub signed: bool,
}

/// Layout of a struct or union (repr(C): declaration order, alignment padding).
#[derive(Debug, Clone, PartialEq)]
pub struct StructInfo {
    pub is_union: bool,
    /// Flattened view: anonymous members replaced by their inner fields.
    pub fields: Vec<StructField>,
    /// Declaration-order slots as laid out, anonymous members kept whole.
    /// Aggregate initialization walks these, not `fields`.
    pub members: Vec<StructField>,
    pub size: u64,
    pub align: u64,
}

impl StructInfo {
    /// Homogeneous float aggregate (HFA): every member is the same float
    /// width and there are at most four of them. `Some((count, is_f64))`.
    pub fn hfa(&self) -> Option<(usize, bool)> {
        if self.is_union || self.members.is_empty() || self.members.len() > 4 {
            return None;
        }
        let mut width = None;
        for f in &self.members {
            let w = match f.ty.strip_qual() {
                Ty::Float => false,
                Ty::Double => true,
                _ => return None,
            };
            match width {
                None => width = Some(w),
                Some(v) if v == w => {}
                Some(_) => return None,
            }
        }
        Some((self.members.len(), width?))
    }
}

/// Reference to a struct/union type. The layout cell is filled in when the
/// definition is complete, which lets a type refer to itself through a
/// pointer (`struct Node { struct Node *next; }`).
#[derive(Debug, Clone)]
pub struct StructRef {
    /// Tag name, or a synthetic name for anonymous definitions.
    pub name: String,
    pub cell: Rc<OnceCell<StructInfo>>,
}

impl StructRef {
    pub fn new(name: impl Into<String>) -> Self {
        StructRef {
            name: name.into(),
            cell: Rc::new(OnceCell::new()),
        }
    }

    pub fn info(&self) -> Option<&StructInfo> {
        self.cell.get()
    }

    pub fn is_complete(&self) -> bool {
        self.cell.get().is_some()
    }

    /// Complete the definition. Only the first call wins.
    pub fn complete(&self, info: StructInfo) {
        let _ = self.cell.set(info);
    }
}

/// Identity is pointer identity: a self-referential struct must not recurse
/// through `PartialEq`.
impl PartialEq for StructRef {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.cell, &other.cell)
    }
}
