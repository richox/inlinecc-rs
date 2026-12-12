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

//! C subset → Cranelift IR → JIT.
//!
//! Supported: int/char/long (+unsigned), pointers, arrays, functions,
//! all integer operators, if/while/do/for/switch, break/continue,
//! globals, string literals, calls (incl. varargs externs like printf).

pub(crate) use crate::parser::ast::{self};
use self::designator::*;
use self::init::*;
pub(crate) use crate::types::{align_up, InitCursor, Ty};
pub(crate) use cranelift::codegen::inline::{Inline, InlineCommand};
pub(crate) use cranelift::codegen::ir::{self as ir, BlockArg, MemFlagsData, StackSlot};
pub(crate) use std::borrow::Cow;
pub(crate) use cranelift::prelude::*;
pub(crate) use cranelift_jit::{JITBuilder, JITModule};
pub(crate) use cranelift_module::{default_libcall_names, DataDescription, Linkage, Module};
pub(crate) use crate::parser::ast::*;
pub(crate) use crate::parser::span::Node;
pub(crate) use std::collections::HashMap;
pub(crate) use std::sync::Mutex;
pub(crate) use std::ffi::c_void;

pub(crate) use data::*;
pub(crate) use fngen::*;

mod call;
mod convert;
mod data;
mod designator;
mod init;
mod expr;
mod typing;
mod fngen;
mod stmt;

pub(crate) type Result<T> = std::result::Result<T, String>;

// ---- dynamic symbol lookup for externs --------------------------------

/// Host handle of the running process (dlopen(NULL)). Kept in a static so
/// it is never `dlclose`d — the resolved pointers live as long as the JIT.
fn host_lib() -> &'static libloading::Library {
    static HOST: std::sync::OnceLock<libloading::Library> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        let lib: libloading::os::unix::Library = libloading::os::unix::Library::this();
        lib.into()
    })
}

/// Host functions registered through the engine API, resolved before
/// `dlsym` when JIT code links an extern name. Pointers are held as
/// `usize` so the table can live in a static.
static REGISTERED: std::sync::OnceLock<Mutex<HashMap<String, usize>>> =
    std::sync::OnceLock::new();

fn registry() -> &'static Mutex<HashMap<String, usize>> {
    REGISTERED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Make `ptr` available to JIT code as the extern symbol `name`.
pub fn register_symbol(name: &str, ptr: *const u8) {
    registry()
        .lock()
        .unwrap()
        .insert(name.to_string(), ptr as usize);
}

/// Libraries searched after the process image. On Linux the math
/// functions live in `libm.so.6` &co., which the host binary does not
/// necessarily have in its global scope.
#[cfg(target_os = "linux")]
fn fallback_libs() -> &'static [libloading::Library] {
    static LIBS: std::sync::OnceLock<Vec<libloading::Library>> = std::sync::OnceLock::new();
    LIBS.get_or_init(|| {
        ["libm.so.6", "libpthread.so.0", "libdl.so.2", "librt.so.1"]
            .iter()
            .filter_map(|n| unsafe { libloading::Library::new(*n).ok() })
            .collect()
    })
}

#[cfg(not(target_os = "linux"))]
fn fallback_libs() -> &'static [libloading::Library] {
    static LIBS: std::sync::OnceLock<Vec<libloading::Library>> = std::sync::OnceLock::new();
    LIBS.get_or_init(Vec::new)
}

pub(crate) fn lookup_symbol(name: &str) -> Option<*const u8> {
    if let Some(p) = registry().lock().unwrap().get(name) {
        return Some(*p as *const u8);
    }
    unsafe {
        // `get` copies the pointer out; the symbol stays valid because
        // `host_lib` and `fallback_libs` never unload.
        if let Ok(sym) = host_lib().get::<*mut c_void>(name.as_bytes()) {
            return Some(*sym as *const u8);
        }
        for lib in fallback_libs() {
            if let Ok(sym) = lib.get::<*mut c_void>(name.as_bytes()) {
                return Some(*sym as *const u8);
            }
        }
        None
    }
}


/// Imports are declared with arity-mangled names like `printf@2`; resolve the
/// base name through dlsym so libc functions work without registration.
pub(crate) fn install_lookup(builder: &mut JITBuilder) {
    builder.symbol_lookup_fn(Box::new(|name| {
        let base = name.split('@').next().unwrap_or(name);
        lookup_symbol(base)
    }));
}

// ---- compiler ---------------------------------------------------------


pub struct Compiler {
    module: JITModule,
    ctx: cranelift_codegen::Context,
    fctx: FunctionBuilderContext,
    /// name → (return, params, varargs)
    fn_sigs: HashMap<String, (Ty, Vec<Ty>, bool)>,
    /// name → FuncId for functions defined in this unit.
    fn_ids: HashMap<String, cranelift_module::FuncId>,
    /// name → (DataId, type) for globals.
    globals: HashMap<String, (cranelift_module::DataId, Ty)>,
    /// Legalized bodies of functions defined so far, keyed by FuncId
    /// index — the inliner's source for same-unit callees.
    inlinable: HashMap<u32, ir::Function>,
    /// File-scope tentative definitions (`int x;`) — zero-defined at end of
    /// unit unless a real definition supersedes (C11 6.9.2p2).
    tentative: HashMap<String, Ty>,
    /// Names with a real definition.
    defined: std::collections::HashSet<String>,
    /// enum constants visible everywhere.
    enum_consts: HashMap<String, i64>,
}


impl Compiler {
    pub fn new() -> Result<Self> {
        let mut flag_builder = settings::builder();
        flag_builder.set("use_colocated_libcalls", "false").unwrap();
        flag_builder.set("is_pic", "false").unwrap();
        flag_builder.set("opt_level", "speed").unwrap();
        let isa_builder =
            cranelift_native::builder().map_err(|e| format!("host not supported: {e}"))?;
        let isa = isa_builder
            .finish(settings::Flags::new(flag_builder))
            .map_err(|e| format!("isa build failed: {e}"))?;
        let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
        install_lookup(&mut builder);
        let module = JITModule::new(builder);
        Ok(Self {
            module,
            ctx: cranelift_codegen::Context::new(),
            fctx: FunctionBuilderContext::new(),
            fn_sigs: HashMap::new(),
            fn_ids: HashMap::new(),
            inlinable: HashMap::new(),
            globals: HashMap::new(),
            tentative: HashMap::new(),
            defined: std::collections::HashSet::new(),
            enum_consts: HashMap::new(),
        })
    }

    /// Compile a translation unit; returns a handle to its `main`.
    pub fn compile_unit(&mut self, unit: &TranslationUnit) -> Result<()> {
        for item in &unit.0 {
            match &item.node {
                ExternalDeclaration::FunctionDefinition(f) => self.declare_function(&f.node)?,
                ExternalDeclaration::Declaration(d) => self.scan_declaration(&d.node)?,
                ExternalDeclaration::StaticAssert(_) => {}
            }
        }

        // Tentative definitions become zero-initialized definitions here
        // (C11 6.9.2p2).
        for (name, ty) in std::mem::take(&mut self.tentative) {
            if self.defined.contains(&name) {
                continue;
            }
            let init = DataInit::Zero(ty.size());
            let id = self.define_global_data(&name, &ty, &init)?;
            self.globals.insert(name.clone(), (id, ty));
            self.defined.insert(name);
        }

        for item in &unit.0 {
            if let ExternalDeclaration::FunctionDefinition(f) = &item.node {
                self.compile_function(&f.node)
                    .map_err(|e| format!("{}: {e}", f.node.name))?;
            }
        }

        Ok(())
    }

    /// Link everything emitted so far. Idempotent; called automatically
    /// before handing out function pointers so a unit may reference
    /// functions that a *later* unit defines.
    pub fn finalize(&mut self) -> Result<()> {
        self.module
            .finalize_definitions()
            .map_err(|e| format!("link error: {e}"))
    }

    /// Whether a function of that name has been compiled.
    pub fn has_fn(&self, name: &str) -> bool {
        self.fn_ids.contains_key(name)
    }

    /// Parameter count and `void`-ness of a compiled function.
    pub fn fn_sig(&self, name: &str) -> Option<(usize, bool)> {
        let (ret, plist, _) = self.fn_sigs.get(name)?;
        Some((plist.len(), *ret == Ty::Void))
    }

    /// Address of a function defined in this unit. Finalizes (links) as
    /// needed, so forward references across units resolve.
    pub fn fn_ptr(&mut self, name: &str) -> Result<Option<*const u8>> {
        self.finalize()?;
        Ok(self
            .fn_ids
            .get(name)
            .map(|id| self.module.get_finalized_function(*id)))
    }


    // ---- declarations --------------------------------------------------

    pub(crate) fn declare_function(&mut self, f: &FunctionDefinition) -> Result<()> {
        for (n, v) in &f.enums {
            self.enum_consts.insert(n.clone(), *v);
        }
        let ret = f.return_ty.clone();
        let plist: Vec<Ty> = f.params.iter().map(|p| p.ty.clone()).collect();
        self.fn_sigs
            .entry(f.name.clone())
            .or_insert((ret.clone(), plist.clone(), f.varargs));
        if !self.fn_ids.contains_key(&f.name) {
            let sig = build_sig(&self.module, &ret, &plist, f.varargs);
            let id = self
                .module
                .declare_function(&f.name, Linkage::Export, &sig)
                .map_err(|e| format!("{}: declare failed: {e}", f.name))?;
            self.fn_ids.insert(f.name.clone(), id);
        }
        Ok(())
    }

    pub(crate) fn scan_declaration(&mut self, d: &Declaration) -> Result<()> {
        for item in &d.0 {
            match item.kind {
                DeclKind::EnumConst(v) => {
                    self.enum_consts.insert(item.name.clone(), v);
                    continue;
                }
                DeclKind::Typedef => continue,
                DeclKind::Object { is_extern, .. } => {
                    self.scan_object(&item.name, &item.ty, item.init.as_deref(), is_extern)?;
                }
            }
        }
        Ok(())
    }

    /// File-scope object: prototype, declaration or definition.
    fn scan_object(
        &mut self,
        name: &str,
        ty: &Ty,
        init: Option<&Node<Initializer>>,
        is_extern: bool,
    ) -> Result<()> {
        if let Ty::Func(ret, plist, varargs) = ty {
            self.fn_sigs
                .entry(name.to_string())
                .or_insert(((**ret).clone(), plist.clone(), *varargs));
            return Ok(());
        }
        // `char s[] = "…"` sizes the array from the initializer.
        let ty = size_unsized(ty, init, &self.enum_consts)?;
        let has_init = init.is_some();
        if is_extern && !has_init {
            // Declaration only: the object lives in another unit.
            let syms = DataSyms {
                globals: &self.globals,
                fn_ids: &self.fn_ids,
                fn_sigs: &self.fn_sigs,
            };
            let id = data_id_for(&mut self.module, &syms, name)?;
            self.globals.entry(name.to_string()).or_insert((id, ty));
            return Ok(());
        }
        if !has_init {
            // Tentative definition: defined at end of unit unless a
            // real one supersedes (C11 6.9.2p2).
            if self.defined.contains(name) {
                return Ok(());
            }
            let syms = DataSyms {
                globals: &self.globals,
                fn_ids: &self.fn_ids,
                fn_sigs: &self.fn_sigs,
            };
            let id = data_id_for(&mut self.module, &syms, name)?;
            self.globals.entry(name.to_string()).or_insert((id, ty.clone()));
            self.tentative.insert(name.to_string(), ty);
            return Ok(());
        }
        if self.defined.contains(name) {
            return Err(format!("{name}: redefinition"));
        }
        let init = match init {
            Some(init) => {
                const_init(&self.enum_consts, &init.node, &ty).map_err(|e| format!("{name}: {e}"))?
            }
            None => DataInit::Zero(ty.size()),
        };
        let id = self.define_global_data(name, &ty, &init)?;
        self.globals.insert(name.to_string(), (id, ty));
        self.tentative.remove(name);
        self.defined.insert(name.to_string());
        Ok(())
    }

    pub(crate) fn define_global_data(
        &mut self,
        name: &str,
        ty: &Ty,
        init: &DataInit,
    ) -> Result<cranelift_module::DataId> {
        let id = self
            .module
            .declare_data(name, Linkage::Export, true, false)
            .map_err(|e| format!("{name}: declare data: {e}"))?;
        let syms = DataSyms {
            globals: &self.globals,
            fn_ids: &self.fn_ids,
            fn_sigs: &self.fn_sigs,
        };
        emit_data(&mut self.module, &syms, id, name, ty, init)?;
        Ok(id)
    }

/// Define a data object's contents from a folded initializer.

    // ---- function bodies ------------------------------------------------

    pub(crate) fn compile_function(&mut self, f: &FunctionDefinition) -> Result<()> {
        for (n, v) in &f.enums {
            self.enum_consts.insert(n.clone(), *v);
        }
        let name = f.name.clone();
        let ret_ty = f.return_ty.clone();
        let plist: Vec<Ty> = f.params.iter().map(|p| p.ty.clone()).collect();
        let varargs = f.varargs;

        let func_id = *self
            .fn_ids
            .get(&name)
            .ok_or_else(|| format!("{name}: not declared"))?;

        self.ctx.func.signature = build_sig(&self.module, &ret_ty, &plist, varargs);
        let target_config = self.module.target_config();

        {
            let mut bcx: FunctionBuilder =
                FunctionBuilder::new(&mut self.ctx.func, &mut self.fctx);
            let entry = bcx.create_block();
            bcx.switch_to_block(entry);
            bcx.append_block_params_for_function_params(entry);

            let mut fg = FnGen {
                bcx,
                module: &mut self.module,
                fn_sigs: &self.fn_sigs,
                fn_ids: &self.fn_ids,
                globals: &self.globals,
                enum_consts: &self.enum_consts,
                scopes: vec![HashMap::new()],
                frames: Vec::new(),
                defined_data: &self.defined,
                labels: HashMap::new(),
                defined_labels: std::collections::HashSet::new(),
                used_labels: std::collections::HashSet::new(),
                ret_ty: ret_ty.clone(),
                sret: None,
                va_base: None,
                fn_name: name.clone(),
                static_counter: 0,
                dead: false,
            };

            // Struct returns use a hidden first parameter.
            let mut pbase = 0usize;
            if ret_ty.is_aggregate()
                && matches!(ret_ty.abi_class(), Some(crate::os::ArgClass::Indirect))
            {
                fg.sret = Some(fg.bcx.block_params(entry)[0]);
                pbase = 1;
            }
            // &ggregate parameters arrive as &BI pieces (words/floats) or
            // one pointer; consume that many entry params per C parameter.
            let mut pidx = pbase;
            for p in &f.params {
                let pname = p.name.as_str();
                let pty = p.ty.clone();
                let slot = fg.new_slot(&pty);
                let addr = fg.bcx.ins().stack_addr(types::I64, slot, 0);
                match pty.abi_class() {
                    Some(class) => {
                        let k = match class {
                            crate::os::ArgClass::Indirect => 1,
                            crate::os::ArgClass::Direct { words } => words,
                            crate::os::ArgClass::Hfa { n, .. } => n,
                        };
                        let pieces: Vec<_> = (0..k)
                            .map(|j| fg.bcx.block_params(entry)[pidx + j])
                            .collect();
                        pidx += k;
                        fg.abi_store_pieces(&pieces, addr, &pty)?;
                    }
                    None => {
                        let val = fg.bcx.block_params(entry)[pidx];
                        pidx += 1;
                        fg.bcx.ins().store(MemFlagsData::trusted(), val, addr, 0);
                    }
                }
                if pname.is_empty() {
                    continue;
                }
                fg.scopes[0].insert(pname.to_string(), Sym::Local { slot, ty: pty });
            }
            if varargs {
                let idx = f.params.len() + pbase;
                fg.va_base = Some(fg.bcx.block_params(entry)[idx]);
            }

            match &f.body.node {
                Statement::Compound(items) => {
                    fg.gen_block_items(items)?;
                }
                other => fg.gen_stmt(other)?,
            }

            if !fg.dead {
                if ret_ty == Ty::Void {
                    fg.bcx.ins().return_(&[]);
                } else {
                    let zero = fg.bcx.ins().iconst(ret_ty.clif_type(), 0);
                    fg.bcx.ins().return_(&[zero]);
                }
            }
            let undef: Vec<_> = fg
                .used_labels
                .difference(&fg.defined_labels)
                .cloned()
                .collect();
            if !undef.is_empty() {
                return Err(format!("use of undeclared label '{}'", undef[0]));
            }
            fg.bcx.seal_all_blocks();
            fg.bcx.finalize(target_config);

            // Inline small non-recursive callees already compiled in this
            // unit, until no call site takes one.
            {
                let mut inliner = UnitInliner {
                    bodies: &self.inlinable,
                };
                while self
                    .ctx
                    .inline(&mut inliner)
                    .map_err(|e| format!("inline: {e}"))?
                {}
            }
            if std::env::var_os("INLINECC_DUMP_IR").is_some() {
                eprintln!("{}", self.ctx.func.display());
            }
        }

        self.module
            .define_function(func_id, &mut self.ctx)
            .map_err(|e| format!("{name}: define failed: {e:?}"))?;
        // Keep the legalized body for inlining into later definitions.
        self.inlinable
            .insert(func_id.index() as u32, self.ctx.func.clone());
        self.module.clear_context(&mut self.ctx);
        Ok(())
    }
}


/// The compiled `main`, ready to call.



// ---- helpers -----------------------------------------------------------

/// Inline small non-recursive functions defined earlier in this unit.
/// Only direct calls to cached bodies are candidates; externs and calls
/// through pointers stay out-of-line.
struct UnitInliner<'a> {
    bodies: &'a HashMap<u32, ir::Function>,
}

/// Instruction-count cap for a body to be worth inlining.
const INLINE_MAX_INSTS: usize = 64;

fn inst_count(f: &ir::Function) -> usize {
    f.dfg.num_insts()
}

/// The user-function identity (namespace 0, FuncId index) behind a name.
fn user_fn_index(f: &ir::Function, name: ir::ExternalName) -> Option<u32> {
    match name {
        ir::ExternalName::User(r) => {
            let n = &f.params.user_named_funcs()[r];
            if n.namespace == 0 {
                Some(n.index)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn calls_own_index(f: &ir::Function, index: u32) -> bool {
    for block in f.layout.blocks() {
        for inst in f.layout.block_insts(block) {
            if let ir::InstructionData::Call { func_ref, .. } = f.dfg.insts[inst] {
                let fname = f.dfg.ext_funcs[func_ref].name.clone();
                if user_fn_index(f, fname) == Some(index) {
                    return true;
                }
            }
        }
    }
    false
}

impl Inline for UnitInliner<'_> {
    fn inline(
        &mut self,
        caller: &ir::Function,
        _call_inst: ir::Inst,
        call_opcode: ir::Opcode,
        callee: ir::FuncRef,
        _call_args: &[ir::Value],
    ) -> InlineCommand<'_> {
        if call_opcode != ir::Opcode::Call {
            return InlineCommand::KeepCall;
        }
        let cname = caller.dfg.ext_funcs[callee].name.clone();
        let index = match user_fn_index(caller, cname) {
            Some(i) => i,
            None => return InlineCommand::KeepCall,
        };
        let body = match self.bodies.get(&index) {
            Some(b) => b,
            None => return InlineCommand::KeepCall,
        };
        if inst_count(body) > INLINE_MAX_INSTS || calls_own_index(body, index) {
            return InlineCommand::KeepCall;
        }
        InlineCommand::Inline {
            callee: Cow::Borrowed(body),
            visit_callee: false,
        }
    }
}



/// Machine type of a parameter under the hidden-pointer convention:
/// aggregates pass as a pointer to the caller's copy.
pub(crate) fn abi_type(t: &Ty) -> types::Type {
    if t.is_aggregate() {
        types::I64
    } else {
        t.clif_type()
    }
}


/// `varargs` marks a *definition* of a variadic function: it gets a hidden
/// trailing parameter holding the address of the anonymous-argument slots.
/// One cranelift parameter/return slot for an ABI class piece.
fn abi_slots(class: crate::os::ArgClass, f64_width: bool) -> Vec<types::Type> {
    use crate::os::ArgClass;
    match class {
        ArgClass::Direct { words } => vec![types::I64; words],
        ArgClass::Hfa { n, f64: _ } => {
            let t = if f64_width { types::F64 } else { types::F32 };
            vec![t; n]
        }
        ArgClass::Indirect => vec![types::I64],
    }
}

pub(crate) fn build_sig(module: &JITModule, ret: &Ty, plist: &[Ty], varargs: bool) -> Signature {
    let mut sig = module.make_signature();
    // Aggregates travel per the platform ABI: words/floats in registers,
    // or a hidden pointer first (which the callee writes the return
    // value through).
    match ret.abi_class() {
        Some(class) => {
            let f64_width = ret.hfa().map(|(_, f64)| f64).unwrap_or(true);
            if matches!(class, crate::os::ArgClass::Indirect) {
                sig.params.push(AbiParam::new(types::I64));
            } else {
                for t in abi_slots(class, f64_width) {
                    sig.returns.push(AbiParam::new(t));
                }
            }
        }
        None => {
            if *ret != Ty::Void {
                sig.returns.push(AbiParam::new(ret.clif_type()));
            }
        }
    }
    for p in plist {
        match p.abi_class() {
            Some(class) => {
                let f64_width = p.hfa().map(|(_, f64)| f64).unwrap_or(true);
                for t in abi_slots(class, f64_width) {
                    sig.params.push(AbiParam::new(t));
                }
            }
            None => sig.params.push(AbiParam::new(abi_type(p))),
        }
    }
    if varargs {
        sig.params.push(AbiParam::new(types::I64));
    }
    sig
}


pub(crate) fn align_shift(size: u32) -> u8 {
    let align: u32 = if size >= 8 {
        8
    } else if size >= 4 {
        4
    } else if size >= 2 {
        2
    } else {
        1
    };
    align.trailing_zeros() as u8
}


/// bitcast accepts only an endianness flag.
pub(crate) fn bc_flags() -> MemFlagsData {
    use cranelift::codegen::ir::Endianness;
    MemFlagsData::new().with_endianness(Endianness::Little)
}


/// Bit pattern of a float constant for storage in integer-shaped bytes.
pub(crate) fn float_bits(v: f64, ty: &Ty) -> i64 {
    match ty {
        Ty::Float => (v as f32).to_bits() as i64,
        _ => v.to_bits() as i64,
    }
}


pub(crate) fn push_scalar_at(out: &mut Vec<u8>, offset: usize, v: i64, ty: &Ty) {
    let size = ty.size().max(1) as usize;
    if out.len() < offset + size {
        out.resize(offset + size, 0);
    }
    let bytes = v.to_le_bytes();
    out[offset..offset + size].copy_from_slice(&bytes[..size]);
}


pub(crate) fn push_scalar(out: &mut Vec<u8>, v: i64, ty: &Ty) {
    let size = ty.size().max(1) as usize;
    let bytes = v.to_le_bytes();
    out.extend_from_slice(&bytes[..size]);
}


/// The identifier at the core of a declarator, however deeply parenthesised
/// (`int (*f)(int)` → `f`).
pub(crate) fn sym_clone(s: &Sym) -> Sym {
    match s {
        Sym::Local { slot, ty } => Sym::Local {
            slot: *slot,
            ty: ty.clone(),
        },
        Sym::Vla { slot, ty } => Sym::Vla {
            slot: *slot,
            ty: ty.clone(),
        },
        Sym::Data { id, ty } => Sym::Data {
            id: *id,
            ty: ty.clone(),
        },
        Sym::Enum(v) => Sym::Enum(*v),
    }
}


pub(crate) fn integer_type_of(i: &Integer) -> Ty {
    // C11 6.4.4.1: an unsuffixed constant takes the first type of the
    // candidate list that can represent its value; decimal candidates
    // are signed only.
    let v = ast::parse_integer(i).unwrap_or(0) as u64;
    let dec = matches!(i.base, IntegerBase::Decimal);
    match (i.suffix.unsigned, i.suffix.size) {
        (true, IntegerSize::Int) => {
            if v <= u32::MAX as u64 {
                Ty::UInt
            } else {
                Ty::ULong
            }
        }
        (true, _) => Ty::ULong,
        (false, IntegerSize::Int) => {
            if v <= i32::MAX as u64 {
                Ty::Int
            } else if !dec && v <= u32::MAX as u64 {
                Ty::UInt
            } else if v <= i64::MAX as u64 {
                Ty::Long
            } else {
                Ty::ULong
            }
        }
        (false, _) => {
            if v <= i64::MAX as u64 {
                Ty::Long
            } else {
                Ty::ULong
            }
        }
    }
}

