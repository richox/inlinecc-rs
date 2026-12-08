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

use std::cell::RefCell;

use super::ast::syntax::{Declarator, DeclaratorKind};
use super::span::Node;
use super::strings;
use crate::types::{StructRef, Ty};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
pub enum Symbol {
    Typename,
    Identifier,
}

/// Typedef/symbol table threaded through the parse.
///
/// Methods take `&self`: the `peg` grammar passes `&Env` as a rule
/// argument, and rule fragment parameters are `Fn` closures, so a
/// `&mut` grammar argument cannot be used.
pub struct Env {
    pub symbols: RefCell<Vec<HashMap<String, Symbol>>>,
    pub extensions_gnu: bool,
    pub extensions_clang: bool,
    pub reserved: HashSet<&'static str>,
    /// Typedef names to types, for the unit being parsed.
    pub typedefs: RefCell<HashMap<String, Ty>>,
    /// Enum constants visible in the current translation unit.
    pub enums: RefCell<HashMap<String, i64>>,
    /// Struct/union tags, innermost scope last. Tags are scoped like ordinary
    /// identifiers (C11 6.2.1): a tag first mentioned in a block belongs to
    /// that block, and an inner definition shadows an outer one.
    pub structs: RefCell<Vec<HashMap<String, StructRef>>>,
    pub(crate) anon: RefCell<u64>,
    /// First type error from a lowered action, reported after the parse.
    pub error: RefCell<Option<String>>,
}

impl Env {
    pub fn with_clang() -> Env {
        let mut symbols = HashMap::default();
        let mut reserved = HashSet::default();
        symbols.insert("__builtin_va_list".to_owned(), Symbol::Typename);
        reserved.extend(strings::RESERVED_C11.iter());
        reserved.extend(strings::RESERVED_GNU.iter());
        reserved.extend(strings::RESERVED_CLANG.iter());
        Env {
            extensions_gnu: true,
            extensions_clang: true,
            symbols: RefCell::new(vec![symbols]),
            reserved: reserved,
            typedefs: base_typedefs(),
            enums: RefCell::new(HashMap::new()),
            structs: RefCell::new(vec![HashMap::new()]),
            anon: RefCell::new(0),
            error: RefCell::new(None),
        }
    }

    pub fn enter_scope(&self) {
        self.symbols.borrow_mut().push(HashMap::new());
        self.structs.borrow_mut().push(HashMap::new());
    }

    pub fn leave_scope(&self) {
        self.symbols
            .borrow_mut()
            .pop()
            .expect("more scope pops than pushes");
        self.structs
            .borrow_mut()
            .pop()
            .expect("more scope pops than pushes");
    }

    pub fn is_typename(&self, ident: &str) -> bool {
        let symbols = self.symbols.borrow();
        for scope in symbols.iter().rev() {
            if let Some(symbol) = scope.get(ident) {
                return *symbol == Symbol::Typename;
            }
        }
        false
    }

    pub fn handle_declarator(&self, d: &Node<Declarator>, sym: Symbol) {
        if let Some(name) = find_declarator_name(&d.node.kind.node) {
            self.add_symbol(name, sym)
        }
    }

    pub fn add_symbol(&self, s: &str, symbol: Symbol) {
        let mut symbols = self.symbols.borrow_mut();
        let scope = symbols
            .last_mut()
            .expect("at least one scope should be always present");
        scope.insert(s.to_string(), symbol);
    }

    pub(crate) fn fresh_anon(&self) -> String {
        let mut anon = self.anon.borrow_mut();
        let name = format!("__anon_{anon}");
        *anon += 1;
        name
    }

    /// A named struct may be used before its definition, behind a pointer.
    /// A reference to an unseen tag declares it incomplete in the current
    /// scope; otherwise the innermost declaration wins.
    pub fn lookup_struct(&self, tag: &str) -> StructRef {
        if let Some(s) = self
            .structs
            .borrow()
            .iter()
            .rev()
            .find_map(|scope| scope.get(tag))
        {
            return s.clone();
        }
        let s = StructRef::new(tag);
        self.structs
            .borrow_mut()
            .last_mut()
            .unwrap()
            .insert(tag.to_string(), s.clone());
        s
    }

    /// Define `struct tag { ... }` in the current scope. If the tag is already
    /// declared here, only an incomplete one may be completed — that is the
    /// forward-declaration case. A complete one is a redefinition; a tag seen
    /// only in an outer scope declares a fresh type that shadows it (C11
    /// 6.2.1p7).
    pub fn define_struct(&self, tag: &str) -> Result<StructRef, String> {
        let mut structs = self.structs.borrow_mut();
        let scope = structs.last_mut().unwrap();
        if let Some(existing) = scope.get(tag) {
            // Completeness is decided by `resolve_struct`, which compares
            // layouts — it can tell a replayed action from a redefinition.
            return Ok(existing.clone());
        }
        let s = StructRef::new(tag);
        scope.insert(tag.to_string(), s.clone());
        Ok(s)
    }

    /// Register a typedef name (`typedef` definitions lower here).
    pub fn add_typedef(&self, name: String, ty: Ty) {
        self.typedefs.borrow_mut().insert(name, ty);
    }
}

fn base_typedefs() -> RefCell<HashMap<String, Ty>> {
    let mut typedefs = HashMap::new();
    // <stdarg.h> typedefs va_list to this builtin; on our targets it is
    // a pointer to the argument slots.
    typedefs.insert(
        "__builtin_va_list".to_string(),
        Ty::Pointer(Box::new(Ty::Void)),
    );
    RefCell::new(typedefs)
}

fn find_declarator_name(d: &DeclaratorKind) -> Option<&str> {
    match d {
        &DeclaratorKind::Abstract => None,
        &DeclaratorKind::Identifier(ref i) => Some(&i.node.name),
        &DeclaratorKind::Declarator(ref d) => find_declarator_name(&d.node.kind.node),
    }
}
