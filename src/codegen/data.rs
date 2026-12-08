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

//! data — see the module docs in `codegen`.

use super::*;

/// Symbol tables the data emitter needs, shared by unit-level and
/// per-function code generation.
pub(crate) struct DataSyms<'a> {
    pub(crate) globals: &'a HashMap<String, (cranelift_module::DataId, Ty)>,
    pub(crate) fn_ids: &'a HashMap<String, cranelift_module::FuncId>,
    pub(crate) fn_sigs: &'a HashMap<String, (Ty, Vec<Ty>, bool)>,
}

pub(crate) enum DataInit {
    Zero(u64),
    Const(i64),
    Bytes(Vec<u8>),
    /// Address of a freshly emitted string literal (for `char *p = "…";`).
    StrAddr(Vec<u8>),
    /// Address constant naming a global (for `int *p = &x;`).
    Addr(String, i64),
    /// Address of an anonymous object (for `T *p = &(T){…};`).
    Obj(Box<DataInit>),
    /// Pre-folded aggregate bytes (structs/unions, nested lists).
    Agg(ConstBytes),
}

/// A relocation inside aggregate bytes.
pub(crate) enum Reloc {
    /// String-literal bytes, defined as their own anonymous object.
    Lit(Vec<u8>),
    /// C99 compound literal — its own anonymous object (recursively filled).
    Obj(Box<DataInit>),
}

/// Constant bytes for an aggregate, plus pointer-to-object relocations.
#[derive(Default)]
pub(crate) struct ConstBytes {
    pub(crate) bytes: Vec<u8>,
    /// (byte offset, target) pairs patched in at link time.
    pub(crate) relocs: Vec<(usize, Reloc)>,
    /// (byte offset, global name, addend) pairs patched in at link time.
    pub(crate) sym_relocs: Vec<(usize, String, i64)>,
}

pub(crate) fn data_id_for(
    module: &mut JITModule,
    syms: &DataSyms,
    name: &str,
) -> Result<cranelift_module::DataId> {
    if let Some((id, _)) = syms.globals.get(name) {
        return Ok(*id);
    }
    module
        .declare_data(name, Linkage::Export, true, false)
        .map_err(|e| format!("{name}: declare data: {e}"))
}

pub(crate) fn write_sym_addr(
    module: &mut JITModule,
    syms: &DataSyms,
    data: &mut DataDescription,
    sym: &str,
    addend: i64,
    offset: u32,
) -> Result<()> {
    if syms.fn_sigs.contains_key(sym) {
        if addend != 0 {
            return Err(format!("{sym}: bad addend on function address"));
        }
        let (ret, plist, varargs) = syms.fn_sigs.get(sym).cloned().unwrap();
        let fid = match syms.fn_ids.get(sym) {
            Some(fid) => *fid,
            None => {
                let sig = build_sig(module, &ret, &plist, varargs);
                module
                    .declare_function(sym, Linkage::Export, &sig)
                    .map_err(|e| format!("{sym}: declare: {e}"))?
            }
        };
        let fr = module.declare_func_in_data(fid, data);
        data.write_function_addr(offset, fr);
        return Ok(());
    }
    let tid = data_id_for(module, syms, sym)?;
    let gv = module.declare_data_in_data(tid, data);
    data.write_data_addr(offset, gv, addend);
    Ok(())
}

pub(crate) fn emit_literal(
    module: &mut JITModule,
    bytes: Vec<u8>,
    data: &mut DataDescription,
    name: &str,
) -> Result<cranelift::codegen::ir::GlobalValue> {
    let lit_id = module
        .declare_anonymous_data(false, false)
        .map_err(|e| format!("{name}: string data: {e}"))?;
    let mut lit = DataDescription::new();
    lit.define(bytes.into_boxed_slice());
    module
        .define_data(lit_id, &lit)
        .map_err(|e| format!("{name}: string data: {e}"))?;
    Ok(module.declare_data_in_data(lit_id, data))
}

pub(crate) fn emit_data(
    module: &mut JITModule,
    syms: &DataSyms,
    id: cranelift_module::DataId,
    name: &str,
    ty: &Ty,
    init: &DataInit,
) -> Result<()> {
    let mut data = DataDescription::new();
    fill_data(module, syms, &mut data, ty, init, name)?;
    module
        .define_data(id, &data)
        .map_err(|e| format!("{name}: define data: {e}"))?;
    Ok(())
}

/// Define an anonymous object (string literal, compound literal) and
/// return its relocation handle inside `parent`.
pub(crate) fn emit_nested(
    module: &mut JITModule,
    syms: &DataSyms,
    init: &DataInit,
    name: &str,
    parent: &mut DataDescription,
) -> Result<cranelift::codegen::ir::GlobalValue> {
    let id = module
        .declare_anonymous_data(false, false)
        .map_err(|e| format!("{name}: literal data: {e}"))?;
    let mut data = DataDescription::new();
    // Nested objects are pre-sized aggregates; the type is only needed
    // for scalar byte widths up top.
    fill_data(module, syms, &mut data, &Ty::Void, init, name)?;
    module
        .define_data(id, &data)
        .map_err(|e| format!("{name}: literal data: {e}"))?;
    Ok(module.declare_data_in_data(id, parent))
}

pub(crate) fn fill_data(
    module: &mut JITModule,
    syms: &DataSyms,
    data: &mut DataDescription,
    ty: &Ty,
    init: &DataInit,
    name: &str,
) -> Result<()> {
    match init {
        DataInit::Zero(n) => data.define_zeroinit(*n as usize),
        DataInit::Const(v) => {
            let mut b = Vec::new();
            push_scalar(&mut b, *v, ty);
            data.define(b.into_boxed_slice());
        }
        DataInit::Bytes(b) => {
            let mut b = b.clone();
            let size = ty.size() as usize;
            if b.len() < size {
                b.resize(size, 0);
            }
            data.define(b.into_boxed_slice());
        }
        DataInit::StrAddr(bytes) => {
            let gv = emit_literal(module, bytes.clone(), data, name)?;
            data.define_zeroinit(8);
            data.write_data_addr(0, gv, 0);
        }
        DataInit::Addr(sym, addend) => {
            data.define_zeroinit(8);
            write_sym_addr(module, syms, data, sym, *addend, 0)?;
        }
        DataInit::Obj(inner) => {
            let gv = emit_nested(module, syms, inner, name, data)?;
            data.define_zeroinit(8);
            data.write_data_addr(0, gv, 0);
        }
        DataInit::Agg(cb) => {
            let mut bytes = cb.bytes.clone();
            let size = ty.size() as usize;
            if bytes.len() < size {
                bytes.resize(size, 0);
            }
            data.define(bytes.into_boxed_slice());
            for (off, r) in &cb.relocs {
                let (off, r) = (*off as u32, r);
                match r {
                    Reloc::Lit(b) => {
                        let gv = emit_literal(module, b.clone(), data, name)?;
                        data.write_data_addr(off, gv, 0);
                    }
                    Reloc::Obj(inner) => {
                        let gv = emit_nested(module, syms, inner, name, data)?;
                        data.write_data_addr(off, gv, 0);
                    }
                }
            }
            for (off, sym, addend) in &cb.sym_relocs {
                let (off, sym, addend) = (*off as u32, sym.clone(), *addend);
                write_sym_addr(module, syms, data, &sym, addend, off)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn string_bytes(pieces: &[String]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for piece in pieces {
        bytes.extend_from_slice(&ast::parse_string(piece));
    }
    bytes.push(0);
    bytes
}

/// Bytes and element count for a string-literal initializer of an array of
/// `elem`. Narrow literals store one byte per char plus a NUL byte; wide
/// (`L`/`u`/`U`) literals store one code point per element plus a NUL
/// element.
pub(crate) fn string_init(pieces: &[String], elem: &Ty) -> Result<(Vec<u8>, u64)> {
    let esize = elem.size().max(1) as usize;
    if !pieces.iter().any(|p| ast::string_is_wide(p)) {
        let bytes = string_bytes(pieces);
        let count = bytes.len() as u64;
        return Ok((bytes, count));
    }
    let mut cps = Vec::new();
    for piece in pieces {
        cps.extend(ast::parse_string_wide(piece));
    }
    let count = cps.len() as u64 + 1;
    let mut bytes = Vec::with_capacity(count as usize * esize);
    for cp in cps.into_iter().chain(std::iter::once(0)) {
        let v = cp as u64;
        for i in 0..esize {
            bytes.push((v >> (8 * i)) as u8);
        }
    }
    Ok((bytes, count))
}

