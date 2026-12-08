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

//! C type representation and conversions.

use cranelift::prelude::types;

pub mod cursor;
pub mod layout;

pub use cursor::*;
pub use layout::*;

/// A C type in the supported subset: integers, pointers, arrays, functions,
/// structs and unions.
#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Void,
    Bool,
    Char,
    UChar,
    Short,
    UShort,
    Int,
    UInt,
    Long,
    ULong,
    Float,
    Double,
    /// `long double` — platform representation (f64 on Darwin, x87
    /// 80-bit on x86_64 Linux, binary128 on ARM64 Linux). Treated as an
    /// opaque aggregate: copied and passed by value, arithmetic rejected.
    LongDouble,
    Pointer(Box<Ty>),
    Array(Box<Ty>, u64),
    Func(Box<Ty>, Vec<Ty>, bool), // return, params, varargs
    Struct(StructRef),
    /// Qualified type (`const`/`volatile` …). A qualifier on a pointee
    /// distinguishes types (`const int *` != `int *`, C11 6.5.1.1); a
    /// top-level qualifier is ignored for most purposes — `strip_qual`.
    Qual(Box<Ty>),
}

/// Round `n` up to a multiple of `a` (a is a power of two).
pub fn align_up(n: u64, a: u64) -> u64 {
    debug_assert!(a.is_power_of_two());
    (n + a - 1) & !(a - 1)
}

impl Ty {
    /// Drop top-level qualifiers.
    pub fn strip_qual(&self) -> &Ty {
        match self {
            Ty::Qual(inner) => inner.strip_qual(),
            other => other,
        }
    }

    pub fn is_integer(&self) -> bool {
        if let Ty::Qual(inner) = self {
            return inner.is_integer();
        }
        !matches!(
            self,
            Ty::Void
                | Ty::Float
                | Ty::Double
                | Ty::Pointer(_)
                | Ty::Array(_, _)
                | Ty::Func(..)
                | Ty::Struct(_)
        )
    }

    pub fn is_float(&self) -> bool {
        if let Ty::Qual(inner) = self {
            return inner.is_float();
        }
        matches!(self, Ty::Float | Ty::Double)
    }

    pub fn is_pointer_like(&self) -> bool {
        if let Ty::Qual(inner) = self {
            return inner.is_pointer_like();
        }
        matches!(self, Ty::Pointer(_) | Ty::Array(_, _))
    }

    pub fn is_aggregate(&self) -> bool {
        if let Ty::Qual(inner) = self {
            return inner.is_aggregate();
        }
        matches!(self, Ty::Struct(_) | Ty::LongDouble)
    }

    pub fn is_signed(&self) -> bool {
        if let Ty::Qual(inner) = self {
            return inner.is_signed();
        }
        matches!(self, Ty::Char | Ty::Short | Ty::Int | Ty::Long)
    }

    /// Size in bytes. Incomplete structs report 0; callers must check
    /// `is_complete` before storing one.
    pub fn size(&self) -> u64 {
        match self {
            Ty::Qual(inner) => inner.size(),
            Ty::LongDouble => crate::os::LD_SIZE,
            Ty::Void => 0,
            Ty::Bool | Ty::Char | Ty::UChar => 1,
            Ty::Short | Ty::UShort => 2,
            Ty::Int | Ty::UInt | Ty::Float => 4,
            Ty::Long | Ty::ULong | Ty::Double | Ty::Pointer(_) | Ty::Func(..) => 8,
            Ty::Array(elem, n) => elem.size() * n,
            Ty::Struct(s) => s.info().map(|i| i.size).unwrap_or(0),
        }
    }

    pub fn align(&self) -> u64 {
        match self {
            Ty::Qual(inner) => inner.align(),
            Ty::LongDouble => crate::os::LD_ALIGN,
            Ty::Void => 1,
            Ty::Bool | Ty::Char | Ty::UChar => 1,
            Ty::Short | Ty::UShort => 2,
            Ty::Int | Ty::UInt | Ty::Float => 4,
            Ty::Long | Ty::ULong | Ty::Double | Ty::Pointer(_) | Ty::Func(..) => 8,
            Ty::Array(elem, _) => elem.align(),
            Ty::Struct(s) => s.info().map(|i| i.align).unwrap_or(1),
        }
    }

    /// Cranelift type used to hold a value of this type in a register.
    /// Aggregates never live in registers — their "value" is the address of
    /// their storage, which is an I64.
    pub fn clif_type(&self) -> types::Type {
        match self {
            Ty::Qual(inner) => inner.clif_type(),
            Ty::LongDouble => types::I64, // opaque: never a register value
            Ty::Void => types::I8, // placeholder; void values never materialize
            Ty::Bool | Ty::Char | Ty::UChar => types::I8,
            Ty::Short | Ty::UShort => types::I16,
            Ty::Int | Ty::UInt => types::I32,
            Ty::Float => types::F32,
            Ty::Double => types::F64,
            Ty::Long | Ty::ULong | Ty::Pointer(_) | Ty::Array(_, _) | Ty::Func(..) => types::I64,
            Ty::Struct(_) => types::I64,
        }
    }

    /// Integer promotions (C11 6.3.1.1): anything narrower than int becomes
    /// int; floats become double (default argument promotions).
    pub fn promote(&self) -> Ty {
        match self {
            Ty::Qual(inner) => inner.promote(),
            // C11 6.3.1.1: `unsigned int` already has int rank; promoting
            // it to signed would sign-extend right shifts.
            Ty::Bool | Ty::Char | Ty::UChar | Ty::Short | Ty::UShort | Ty::Int => Ty::Int,
            Ty::Float => Ty::Double,
            other => other.clone(),
        }
    }

    /// Usual arithmetic conversions (simplified to widths present here).
    pub fn common(a: &Ty, b: &Ty) -> Result<Ty, String> {
        let (a, b) = (a.strip_qual(), b.strip_qual());
        if a.is_aggregate() || b.is_aggregate() {
            return Err("invalid operands to binary expression".into());
        }
        let (a, b) = (a.promote(), b.promote());
        // C11 6.3.1.8: double beats float beats integer.
        if matches!(a, Ty::Double) || matches!(b, Ty::Double) {
            return Ok(Ty::Double);
        }
        if matches!(a, Ty::Float) || matches!(b, Ty::Float) {
            return Ok(Ty::Float);
        }
        if matches!(a, Ty::Long | Ty::ULong) || matches!(b, Ty::Long | Ty::ULong) {
            if matches!(a, Ty::ULong) || matches!(b, Ty::ULong) {
                return Ok(Ty::ULong);
            }
            return Ok(Ty::Long);
        }
        if a.is_pointer_like() {
            return Ok(a);
        }
        if b.is_pointer_like() {
            return Ok(b);
        }
        if matches!(a, Ty::UInt) || matches!(b, Ty::UInt) {
            return Ok(Ty::UInt);
        }
        Ok(Ty::Int)
    }

    /// Pointee type for pointer/array; `void*` and functions decay to byte access.
    pub fn pointee(&self) -> Ty {
        match self {
            Ty::Qual(inner) => inner.pointee(),
            Ty::Pointer(inner) => (**inner).clone(),
            Ty::Array(elem, _) => (**elem).clone(),
            Ty::Func(..) => Ty::Void,
            other => other.clone(),
        }
    }

    /// ABI class for aggregates (`None` = ordinary scalar). Includes
    /// `long double`, which travels as integer words of its size.
    pub fn abi_class(&self) -> Option<crate::os::ArgClass> {
        if !self.is_aggregate() {
            return None;
        }
        Some(crate::os::classify(self.size(), self.hfa()))
    }

    /// Homogeneous float aggregate shape, if this type is one.
    pub fn hfa(&self) -> Option<(usize, bool)> {
        match self.strip_qual() {
            Ty::Struct(s) => s.info().and_then(|i| i.hfa()),
            _ => None,
        }
    }

    /// Field lookup in a struct/union.
    pub fn field(&self, name: &str) -> Result<&StructField, String> {
        match self {
            Ty::Qual(inner) => inner.field(name),
            Ty::Struct(s) => {
                let info = s
                    .info()
                    .ok_or_else(|| format!("incomplete type '{}'", s.name))?;
                info.fields
                    .iter()
                    .find(|f| f.name == name)
                    .ok_or_else(|| format!("no member named '{name}'"))
            }
            _ => Err("member access on non-struct".into()),
        }
    }
}
