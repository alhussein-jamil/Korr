//! Symbol index tables, Pass 1 AST indexing, and top-level item checking.

use std::collections::HashMap;

use crate::ast::*;

use super::resolve::{lookup_any, mode_word, scope_mut, scope_ref, Found};
use super::ty::{apply, fix_ty, is_const_primitive, struct_is_recursive, subst_map, ty_of, Ty};
use super::{Ck, Need};

// ============================================================================
//  SYMBOL INDEX & LSP FACTS — metadata tables built before typechecking
// ============================================================================

#[derive(Clone, Debug)]
pub(crate) struct ParamInfo {
    pub name: String,
    pub mode: Mode,
    pub ty: Ty,
    pub default: Option<Expr>,
    pub span: Span,
    pub fact: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct FuncInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub generic_bounds: Vec<(String, Vec<String>)>,
    pub params: Vec<ParamInfo>,
    pub ret: Ty,
    pub abi: Option<String>,
    pub extern_paths: Vec<Vec<String>>,
    pub is_trait: bool,
    pub test: bool,
    pub is_pub: bool,
    pub body: Option<Block>,
    pub fact: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct TraitInfo {
    pub path: Vec<String>,
    pub fns: Vec<FuncInfo>,
}

#[derive(Clone, Debug)]
pub(crate) struct ImplTraitInfo {
    pub module_path: Vec<String>,
    pub trait_name: String,
    pub target_ty: Ty,
    pub fns: Vec<FuncInfo>,
}

#[derive(Clone, Debug)]
pub(crate) struct StructInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub fields: Vec<(String, Ty)>,
    pub is_pub: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct EnumInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub variants: Vec<(String, Vec<Ty>)>,
    pub is_pub: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ConstInfo {
    pub path: Vec<String>,
    pub ty: Ty,
    pub expr_id: u32,
    pub is_pub: bool,
    pub fact: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct ConstRef {
    pub is_fn: bool,
    pub local_id: Option<u32>,
}

/// Per-module symbol table and visibility tree.
#[derive(Clone, Debug)]
pub(super) struct ModScope {
    pub(super) funcs: Vec<usize>,
    pub(super) structs: Vec<usize>,
    pub(super) enums: Vec<usize>,
    pub(super) consts: Vec<usize>,
    pub(super) children: HashMap<String, ModScope>,
    pub(super) imports: Vec<(String, Vec<String>, Span)>,
    pub(super) is_pub: bool,
    pub(super) has_pub: bool,
}

impl ModScope {
    pub(super) fn new() -> Self {
        Self {
            funcs: vec![],
            structs: vec![],
            enums: vec![],
            consts: vec![],
            children: HashMap::new(),
            imports: vec![],
            is_pub: false,
            has_pub: false,
        }
    }
}

/// Global symbol index populated during Pass 1 before any function bodies are checked.
#[derive(Clone, Debug)]
pub(crate) struct Index {
    pub funcs: Vec<FuncInfo>,
    pub structs: Vec<StructInfo>,
    pub enums: Vec<EnumInfo>,
    pub consts: Vec<ConstInfo>,
    pub traits: Vec<TraitInfo>,
    pub impl_traits: Vec<ImplTraitInfo>,
    pub(super) root: ModScope,
}

// ============================================================================
//  PASS 1: ITEM INDEXING — walk AST and populate the symbol index
// ============================================================================

/// Collects top-level signatures, structs, enums, consts, traits, impls, and imports.
/// No bodies are checked yet; we just want every name on the board first.
pub(super) fn index_items(items: &[Item], prefix: &[String], abi: Option<&str>, index: &mut Index) {
    for item in items {
        match item {
            Item::Fn(f) => index_fn(f, prefix, abi.map(str::to_string), index),
            Item::Struct(s) => {
                let path = join(prefix, &s.name);
                let fields = s
                    .fields
                    .iter()
                    .map(|f| (f.name.clone(), ty_of(&f.ty, &s.generics)))
                    .collect();
                let id = index.structs.len();
                index.structs.push(StructInfo {
                    path: path.clone(),
                    generics: s.generics.clone(),
                    fields,
                    is_pub: s.is_pub,
                });
                let sc = scope_mut(&mut index.root, prefix);
                sc.structs.push(id);
                if s.is_pub {
                    sc.has_pub = true;
                }
            }
            Item::Enum(e) => {
                let path = join(prefix, &e.name);
                let variants = e
                    .variants
                    .iter()
                    .map(|v| {
                        (
                            v.name.clone(),
                            v.fields.iter().map(|t| ty_of(t, &e.generics)).collect(),
                        )
                    })
                    .collect();
                let id = index.enums.len();
                // Built-in Option<T> lives in the prelude, so inject it into the index before canonicalizing.
                index.enums.push(EnumInfo {
                    path: path.clone(),
                    generics: e.generics.clone(),
                    variants,
                    is_pub: e.is_pub,
                });
                let sc = scope_mut(&mut index.root, prefix);
                sc.enums.push(id);
                if e.is_pub {
                    sc.has_pub = true;
                }
            }
            Item::Const(c) => {
                let path = join(prefix, &c.name);
                let ty = c.ty.as_ref().map(|t| ty_of(t, &[])).unwrap_or(Ty::Infer);
                let id = index.consts.len();
                index.consts.push(ConstInfo {
                    path,
                    ty,
                    expr_id: c.expr.id,
                    is_pub: c.is_pub,
                    fact: u32::MAX,
                });
                let sc = scope_mut(&mut index.root, prefix);
                sc.consts.push(id);
                if c.is_pub {
                    sc.has_pub = true;
                }
            }
            Item::Static(s) => {
                let path = join(prefix, &s.name);
                let ty = s.ty.as_ref().map(|t| ty_of(t, &[])).unwrap_or(Ty::Infer);
                let id = index.consts.len();
                index.consts.push(ConstInfo {
                    path,
                    ty,
                    expr_id: s.expr.id,
                    is_pub: s.is_pub,
                    fact: u32::MAX,
                });
                let sc = scope_mut(&mut index.root, prefix);
                sc.consts.push(id);
                if s.is_pub {
                    sc.has_pub = true;
                }
            }
            Item::Trait(tr) => {
                let path = join(prefix, &tr.name);
                let fns = tr
                    .fns
                    .iter()
                    .map(|f| {
                        let mut info =
                            build_func_info(f, &path, None, Some(&Ty::Param("Self".into())));
                        info.is_trait = true;
                        info
                    })
                    .collect();
                index.traits.push(TraitInfo { path, fns });
            }
            Item::Impl(im) => {
                let ty = ty_of(&im.ty, &[]);
                let tname = ty_impl_key(&ty);
                let mut p = prefix.to_vec();
                p.push(tname);
                if let Some(trait_name) = &im.trait_name {
                    let fns = im
                        .fns
                        .iter()
                        .map(|f| {
                            let mut info = build_func_info(f, &p, None, Some(&ty));
                            info.is_trait = true;
                            info
                        })
                        .collect();
                    index.impl_traits.push(ImplTraitInfo {
                        module_path: prefix.to_vec(),
                        trait_name: trait_name.clone(),
                        target_ty: ty.clone(),
                        fns,
                    });
                }
                for f in &im.fns {
                    index_fn_with_trait(f, &p, None, im.trait_name.is_some(), Some(&ty), index);
                }
            }
            Item::Extern(ex) => {
                for f in &ex.fns {
                    index_fn(f, prefix, Some(ex.abi.clone()), index);
                }
            }
            Item::Mod(m) => {
                let mut p = prefix.to_vec();
                p.push(m.name.clone());
                {
                    let sc = scope_mut(&mut index.root, prefix);
                    if m.is_pub {
                        sc.has_pub = true;
                    }
                    let child = sc
                        .children
                        .entry(m.name.clone())
                        .or_insert_with(ModScope::new);
                    if m.is_pub {
                        child.is_pub = true;
                    }
                }
                if let Some(items) = &m.items {
                    index_items(items, &p, None, index);
                }
            }
            Item::Use(u) => {
                let path: Vec<String> = u.path.segs.iter().map(|s| s.name.clone()).collect();
                if let Some(last) = path.last() {
                    scope_mut(&mut index.root, prefix).imports.push((
                        last.clone(),
                        path,
                        u.path.span,
                    ));
                }
            }
        }
    }
}

pub(super) fn build_func_info(
    f: &FnItem,
    prefix: &[String],
    abi: Option<String>,
    self_override: Option<&Ty>,
) -> FuncInfo {
    let extern_paths = extern_rust_paths(&f.name, abi.as_deref());
    let abi = abi.map(indexed_abi);
    let visible = if abi.as_deref() == Some("Rust") {
        last_path_seg(&f.name)
    } else {
        f.name.as_str()
    };
    let path = join(prefix, visible);
    let params = f
        .params
        .iter()
        .map(|p| {
            let ty = if p.is_self {
                self_override.cloned().unwrap_or_else(|| self_ty(prefix))
            } else {
                p.ty.as_ref()
                    .map(|t| ty_of(t, &f.generics))
                    .unwrap_or(Ty::Unit)
            };
            ParamInfo {
                name: p.name.clone(),
                mode: p.mode,
                ty,
                default: p.default.clone(),
                span: p.span,
                fact: u32::MAX,
            }
        })
        .collect();
    let ret = f
        .ret
        .as_ref()
        .map(|t| ty_of(t, &f.generics))
        .unwrap_or(Ty::Unit);
    FuncInfo {
        path,
        generics: f.generics.clone(),
        generic_bounds: f.generic_bounds.clone(),
        params,
        ret,
        abi,
        extern_paths,
        is_trait: false,
        test: f.test,
        is_pub: f.is_pub,
        body: f.body.clone(),
        fact: u32::MAX,
    }
}

fn index_fn(f: &FnItem, prefix: &[String], abi: Option<String>, index: &mut Index) {
    index_fn_with_trait(f, prefix, abi, false, None, index);
}

fn index_fn_with_trait(
    f: &FnItem,
    prefix: &[String],
    abi: Option<String>,
    is_trait: bool,
    self_override: Option<&Ty>,
    index: &mut Index,
) {
    // `Rust\n{prefix}` indexes as abi `Rust`; calls use the last path segment or extern_paths.
    let mut info = build_func_info(f, prefix, abi, self_override);
    info.is_trait = is_trait;
    let id = index.funcs.len();
    index.funcs.push(info);
    let sc = scope_mut(&mut index.root, prefix);
    sc.funcs.push(id);
    if f.is_pub {
        sc.has_pub = true;
    }
}

// Maps `extern "Rust\ncrate::path"` items to all callable path spellings.
fn extern_rust_paths(name: &str, raw_abi: Option<&str>) -> Vec<Vec<String>> {
    let Some(abi) = raw_abi else {
        return vec![];
    };
    if abi != "Rust" && !abi.starts_with("Rust\n") {
        return vec![];
    }
    let segs: Vec<String> = name.split("::").map(str::to_string).collect();
    let mut paths = Vec::new();
    if segs.len() >= 2 {
        paths.push(segs.clone());
    }
    if let Some(crate_prefix) = abi.strip_prefix("Rust\n") {
        if !crate_prefix.is_empty() {
            let mut full: Vec<String> = crate_prefix.split("::").map(str::to_string).collect();
            full.extend(segs);
            if full.len() >= 2 && !paths.contains(&full) {
                paths.push(full);
            }
        }
    }
    paths
}

pub(super) fn ty_impl_key(ty: &Ty) -> String {
    match ty {
        Ty::Named { path, .. } => path.last().cloned().unwrap_or_default(),
        Ty::Bool => "bool".into(),
        Ty::Byte => "byte".into(),
        Ty::Int => "int".into(),
        Ty::Long => "long".into(),
        Ty::Uint => "uint".into(),
        Ty::Ulong => "ulong".into(),
        Ty::Float => "float".into(),
        Ty::String => "String".into(),
        _ => ty.korr(),
    }
}

fn self_ty(prefix: &[String]) -> Ty {
    // prefix ends with the type name for impl methods.
    let Some(last) = prefix.last() else {
        return Ty::Unit;
    };
    match last.as_str() {
        "bool" => Ty::Bool,
        "byte" => Ty::Byte,
        "int" => Ty::Int,
        "long" => Ty::Long,
        "uint" => Ty::Uint,
        "ulong" => Ty::Ulong,
        "float" => Ty::Float,
        "String" => Ty::String,
        _ => Ty::Named {
            path: vec![last.clone()],
            args: vec![],
        },
    }
}

pub(super) fn indexed_abi(abi: String) -> String {
    if abi == "Rust" || abi.starts_with("Rust\n") {
        "Rust".into()
    } else {
        abi
    }
}

pub(super) fn last_path_seg(name: &str) -> &str {
    name.rsplit_once("::").map_or(name, |(_, last)| last)
}

pub(super) fn join(prefix: &[String], name: &str) -> Vec<String> {
    let mut p = prefix.to_vec();
    p.push(name.to_string());
    p
}

// ============================================================================
//  INDEX CANONICALIZATION, COPY & RECURSION — structural type properties
// ============================================================================

impl Index {
    /// Resolve type names in their declaration's lexical module, never by
    /// globally matching the final path segment.
    pub fn canonicalize(&mut self) {
        let snapshot = self.clone();
        let fix = |ty: Ty, scope: &[String]| fix_ty(ty, &|path| snapshot.type_path(scope, &path));
        let fix_function = |function: &mut FuncInfo| {
            let scope = &function.path[..function.path.len().saturating_sub(1)];
            for parameter in &mut function.params {
                parameter.ty = fix(parameter.ty.clone(), scope);
            }
            function.ret = fix(function.ret.clone(), scope);
        };
        for function in &mut self.funcs {
            fix_function(function);
        }
        for structure in &mut self.structs {
            let scope = &structure.path[..structure.path.len() - 1];
            for (_, field) in &mut structure.fields {
                *field = fix(field.clone(), scope);
            }
        }
        for enumeration in &mut self.enums {
            let scope = &enumeration.path[..enumeration.path.len() - 1];
            for (_, fields) in &mut enumeration.variants {
                for field in fields {
                    *field = fix(field.clone(), scope);
                }
            }
        }
        for constant in &mut self.consts {
            let scope = &constant.path[..constant.path.len() - 1];
            constant.ty = fix(constant.ty.clone(), scope);
        }
        for trait_ in &mut self.traits {
            for function in &mut trait_.fns {
                fix_function(function);
            }
        }
        for implementation in &mut self.impl_traits {
            implementation.target_ty = fix(
                implementation.target_ty.clone(),
                &implementation.module_path,
            );
            for function in &mut implementation.fns {
                fix_function(function);
            }
        }
    }

    pub(crate) fn type_path(&self, mut scope: &[String], path: &[String]) -> Vec<String> {
        // Function paths include impl/trait owners which are not modules.
        while !scope.is_empty() && scope_ref(&self.root, scope).is_none() {
            scope = &scope[..scope.len() - 1];
        }
        match lookup_any(self, &self.root, scope, path) {
            Some(Found::Struct(id)) => self.structs[id].path.clone(),
            Some(Found::Enum(id)) => self.enums[id].path.clone(),
            _ => path.to_vec(),
        }
    }

    pub(crate) fn scoped_ty(&self, ty: &Type, generics: &[String], scope: &[String]) -> Ty {
        fix_ty(ty_of(ty, generics), &|path| self.type_path(scope, &path))
    }

    /// Returns the canonical import target chosen by the checker, including
    /// enclosing-module lookup. Code generation must use the same resolution.
    pub(crate) fn import_path(&self, prefix: &[String], path: &[String]) -> Option<Vec<String>> {
        let resolved = lookup_any(self, &self.root, prefix, path)?;
        Some(match resolved {
            Found::Fn(id) => self.funcs[id].path.clone(),
            Found::Struct(id) => self.structs[id].path.clone(),
            Found::Enum(id) => self.enums[id].path.clone(),
            Found::Const(id) => self.consts[id].path.clone(),
            Found::Private(_) => return None,
        })
    }

    pub fn scope_has_pub(&self, prefix: &[String]) -> bool {
        scope_ref(&self.root, prefix).is_some_and(|sc| sc.has_pub)
    }

    pub fn has_trait_impl(&self, trait_name: &str, path: &[String]) -> bool {
        self.impl_traits.iter().any(|im| {
            im.trait_name == trait_name
                && matches!(
                    &im.target_ty,
                    Ty::Named { path: tp, .. }
                        if tp == path
                )
        })
    }

    pub fn has_drop(&self, path: &[String]) -> bool {
        self.has_trait_impl("Drop", path)
    }

    pub fn has_display(&self, path: &[String]) -> bool {
        !self
            .traits
            .iter()
            .any(|t| t.path.last().map(String::as_str) == Some("Display"))
            && self.has_trait_impl("Display", path)
    }

    /// Structural Copy check: primitives are Copy; structs/enums are Copy iff all fields/payloads are.
    /// `seen` breaks cycles on recursive types (which are never Copy anyway).
    pub fn is_copy(&self, ty: &Ty) -> bool {
        self.is_copy_seen(ty, &mut Vec::new())
    }

    fn is_copy_seen(&self, ty: &Ty, seen: &mut Vec<Vec<String>>) -> bool {
        match ty {
            Ty::Unit
            | Ty::Never
            | Ty::Bool
            | Ty::Byte
            | Ty::Int
            | Ty::Long
            | Ty::Uint
            | Ty::Ulong
            | Ty::Float
            | Ty::Ptr { .. } => true,
            Ty::String
            | Ty::Json
            | Ty::Vec(_)
            | Ty::Param(_)
            | Ty::Iter(_)
            | Ty::Closure { .. }
            | Ty::Fn { .. }
            | Ty::Dyn(_)
            | Ty::Infer => false,
            Ty::Result(a, b) => self.is_copy_seen(a, seen) && self.is_copy_seen(b, seen),
            Ty::Union(ms) => ms.iter().all(|t| self.is_copy_seen(t, seen)),
            Ty::Tuple(xs) => xs.iter().all(|t| self.is_copy_seen(t, seen)),
            Ty::Array(t, _) => self.is_copy_seen(t, seen),
            Ty::Named { path, args } => {
                if self.has_drop(path) {
                    return false;
                }
                if seen.iter().any(|p| p == path) {
                    return false;
                }
                seen.push(path.clone());
                let res = if let Some(s) = self.structs.iter().find(|s| &s.path == path) {
                    let map = subst_map(&s.generics, args);
                    s.fields
                        .iter()
                        .all(|(_, t)| self.is_copy_seen(&apply(t, &map), seen))
                } else if let Some(e) = self.enums.iter().find(|e| &e.path == path) {
                    let map = subst_map(&e.generics, args);
                    e.variants
                        .iter()
                        .all(|(_, fs)| fs.iter().all(|t| self.is_copy_seen(&apply(t, &map), seen)))
                } else {
                    false
                };
                seen.pop();
                res
            }
        }
    }
}

// ============================================================================
//  CONSTANTS, DEFAULTS & TOP-LEVEL ITEMS — pre-passes, traits, and functions
// ============================================================================

impl Ck<'_> {
    // True when an expression can emit as a Rust `const` rather than a `const fn`.
    pub(super) fn is_rust_const_expr(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) => true,
            ExprKind::Unary { expr, .. } | ExprKind::Cast { expr, .. } => {
                self.is_rust_const_expr(expr)
            }
            ExprKind::Binary { left, right, .. } => {
                self.is_rust_const_expr(left) && self.is_rust_const_expr(right)
            }
            ExprKind::Path(_) => self.resolved_consts.get(&e.id).is_some_and(|c| !c.is_fn),
            _ => false,
        }
    }

    fn find_const_item<'a>(
        items: &'a [Item],
        prefix: &[String],
        target: &[String],
    ) -> Option<(&'a str, Option<&'a Type>, &'a Expr, Span, bool)> {
        for item in items {
            match item {
                Item::Const(c) => {
                    if join(prefix, &c.name) == target {
                        return Some((&c.name, c.ty.as_ref(), &c.expr, c.span, false));
                    }
                }
                Item::Static(s) => {
                    if join(prefix, &s.name) == target {
                        return Some((&s.name, s.ty.as_ref(), &s.expr, s.span, true));
                    }
                }
                Item::Mod(m) => {
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if target.starts_with(&p) {
                        if let Some(nested) = &m.items {
                            if let Some(found) = Self::find_const_item(nested, &p, target) {
                                return Some(found);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// On-demand constant evaluation/checking with cycle detection.
    pub(super) fn ensure_const_checked(&mut self, path: &[String]) -> Ty {
        if let Some(ty) = self.const_types.get(path) {
            return ty.clone();
        }
        let path_vec = path.to_vec();
        let Some((name, cty, cexpr, cspan, is_static)) =
            Self::find_const_item(self.root_items, &[], &path_vec)
        else {
            return Ty::Unit;
        };
        if !self.checking_consts.insert(path_vec.clone()) {
            self.err(cspan, "E_TYPE", format!("cyclic constant {name}"));
            return Ty::Unit;
        }
        let saved_mod = self.mod_path.clone();
        let saved_gen = self.generics.clone();
        self.mod_path = path[..path.len().saturating_sub(1)].to_vec();
        self.generics = vec![];
        let want = cty.map(|t| self.index.scoped_ty(t, &[], &self.mod_path));
        if let Some(w) = &want {
            self.validate_ty(w, cspan);
        }
        let got = self.check_expr(cexpr, want.as_ref(), Need::Own);
        if let Some(w) = &want {
            self.unify(
                w,
                &got,
                cexpr.span,
                if is_static { "static" } else { "const" },
            );
        }
        let final_ty = want.unwrap_or(got);
        let is_fn =
            !is_static && !(is_const_primitive(&final_ty) && self.is_rust_const_expr(cexpr));
        if is_fn {
            self.const_is_fn.insert(cexpr.id);
        }
        self.const_types.insert(path_vec.clone(), final_ty.clone());
        self.checking_consts.remove(&path_vec);
        if let Some(info) = self.index.consts.iter().find(|ci| ci.path == path_vec) {
            if info.fact != u32::MAX && (info.fact as usize) < self.facts.len() {
                let ty_text = final_ty.korr();
                let kw = if is_static { "static" } else { "const" };
                self.facts[info.fact as usize].ty_text = ty_text.clone();
                self.facts[info.fact as usize].hover = format!("{kw} {name}: {ty_text}");
            }
        }
        self.mod_path = saved_mod;
        self.generics = saved_gen;
        final_ty
    }

    pub(super) fn check_consts(&mut self, items: &[Item], prefix: &[String]) {
        for item in items {
            match item {
                Item::Const(c) => {
                    let path = join(prefix, &c.name);
                    self.ensure_const_checked(&path);
                }
                Item::Static(s) => {
                    let path = join(prefix, &s.name);
                    self.ensure_const_checked(&path);
                }
                Item::Mod(m) => {
                    let saved = self.file.clone();
                    if !m.origin.is_empty() {
                        self.file = m.origin.clone();
                    }
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if let Some(nested) = &m.items {
                        self.check_consts(nested, &p);
                    }
                    self.file = saved;
                }
                _ => {}
            }
        }
    }

    pub(super) fn check_defaults(&mut self, items: &[Item], prefix: &[String]) {
        for item in items {
            match item {
                Item::Fn(f) => self.check_fn_defaults(f, prefix),
                Item::Impl(im) => {
                    let ty = self.index.scoped_ty(&im.ty, &[], prefix);
                    self.validate_ty(&ty, im.ty.span);
                    let tname = ty_impl_key(&ty);
                    let mut p = prefix.to_vec();
                    p.push(tname);
                    for f in &im.fns {
                        self.check_fn_defaults(f, &p);
                    }
                }
                Item::Mod(m) => {
                    let saved = self.file.clone();
                    if !m.origin.is_empty() {
                        self.file = m.origin.clone();
                    }
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if let Some(nested) = &m.items {
                        self.check_defaults(nested, &p);
                    }
                    self.file = saved;
                }
                _ => {}
            }
        }
    }

    fn check_fn_defaults(&mut self, f: &FnItem, prefix: &[String]) {
        let path = join(prefix, &f.name);
        let Some(info) = self.index.funcs.iter().find(|fn_| fn_.path == path) else {
            return;
        };
        let generics = info.generics.clone();
        let generic_bounds = info.generic_bounds.clone();
        let params = info.params.clone();
        self.generics = generics;
        self.generic_bounds = generic_bounds;
        self.mod_path = prefix.to_vec();
        self.scopes = vec![HashMap::new()];
        self.loans_r.clear();
        self.loans_w.clear();
        for (p_ast, p_info) in f.params.iter().zip(params.iter()) {
            if let Some(def) = &p_ast.default {
                if p_info.mode == Mode::W {
                    self.err(
                        p_ast.span,
                        "E_MODE",
                        "mutable borrow parameter cannot have a default value".into(),
                    );
                }
                let got = self.check_expr(def, Some(&p_info.ty), Need::Own);
                self.unify(&p_info.ty, &got, def.span, "default argument");
            }
        }
    }

    pub(super) fn check_items(&mut self, items: &[Item], prefix: &[String]) {
        for item in items {
            self.mod_path = prefix.to_vec();
            match item {
                Item::Fn(f) => self.check_fn(f, prefix),
                Item::Impl(im) => {
                    if let Some(trait_name) = &im.trait_name {
                        self.check_impl_trait(trait_name, im, prefix);
                    }
                    let ty = self.index.scoped_ty(&im.ty, &[], &self.mod_path);
                    let tname = ty_impl_key(&ty);
                    let mut p = prefix.to_vec();
                    p.push(tname);
                    for f in &im.fns {
                        self.check_fn(f, &p);
                    }
                }
                Item::Trait(trait_) => {
                    for function in &trait_.fns {
                        self.validate_signature(function, true);
                    }
                }
                Item::Mod(m) => {
                    let saved = self.file.clone();
                    if !m.origin.is_empty() {
                        self.file = m.origin.clone();
                    }
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if let Some(items) = &m.items {
                        self.check_items(items, &p);
                    }
                    self.file = saved;
                }
                Item::Struct(s) => {
                    for field in &s.fields {
                        self.validate_ty(
                            &self.index.scoped_ty(&field.ty, &s.generics, &self.mod_path),
                            field.ty.span,
                        );
                    }
                    self.check_struct_finite(s, prefix);
                }
                Item::Enum(e) => {
                    for variant in &e.variants {
                        for field in &variant.fields {
                            self.validate_ty(
                                &self.index.scoped_ty(field, &e.generics, &self.mod_path),
                                field.span,
                            );
                        }
                    }
                }
                Item::Extern(extern_) => {
                    for function in &extern_.fns {
                        self.validate_signature(function, false);
                    }
                }
                Item::Const(_) | Item::Static(_) | Item::Use(_) => {}
            }
        }
    }

    fn validate_signature(&mut self, function: &FnItem, has_self: bool) {
        let mut generics = function.generics.clone();
        if has_self {
            generics.push("Self".into());
        }
        if let Some(ret) = &function.ret {
            self.validate_ty(
                &self.index.scoped_ty(ret, &generics, &self.mod_path),
                ret.span,
            );
        }
        for parameter in &function.params {
            if let Some(ty) = &parameter.ty {
                self.validate_ty(
                    &self.index.scoped_ty(ty, &generics, &self.mod_path),
                    ty.span,
                );
            }
        }
    }

    /// Verifies that an `impl Trait for Type` block matches every signature and mode in the trait.
    fn check_impl_trait(&mut self, trait_name: &str, im: &ImplItem, prefix: &[String]) {
        let target_ty = self.index.scoped_ty(&im.ty, &[], &self.mod_path);
        if trait_name == "Drop" {
            let tname = ty_impl_key(&target_ty);
            let mut p = prefix.to_vec();
            p.push(tname);
            let Some(drop_ast) = im.fns.iter().find(|f| f.name == "drop") else {
                self.err(
                    im.ty.span,
                    "E_TYPE",
                    format!("missing method drop in impl Drop for {}", target_ty.korr()),
                );
                return;
            };
            let drop_info = build_func_info(drop_ast, &p, None, Some(&target_ty));
            if drop_info.params.len() != 1
                || !drop_ast.params.first().is_some_and(|p| p.is_self)
                || drop_info.params[0].mode != Mode::W
            {
                self.err(
                    drop_ast.span,
                    "E_TYPE",
                    "Drop::drop must take (self w)".into(),
                );
            }
            if drop_info.ret != Ty::Unit {
                self.err(
                    drop_ast.span,
                    "E_TYPE",
                    format!(
                        "Drop::drop must return unit, found {}",
                        drop_info.ret.korr()
                    ),
                );
            }
            for impl_ast in &im.fns {
                if impl_ast.name != "drop" {
                    self.err(
                        impl_ast.span,
                        "E_TYPE",
                        format!("method {} is not a member of trait Drop", impl_ast.name),
                    );
                }
            }
            return;
        }
        if trait_name == "Display"
            && !self
                .index
                .traits
                .iter()
                .any(|t| t.path.last().map(String::as_str) == Some("Display"))
        {
            let tname = ty_impl_key(&target_ty);
            let mut p = prefix.to_vec();
            p.push(tname);
            let Some(fmt_ast) = im.fns.iter().find(|f| f.name == "fmt") else {
                self.err(
                    im.ty.span,
                    "E_TYPE",
                    format!(
                        "missing method fmt in impl Display for {}",
                        target_ty.korr()
                    ),
                );
                return;
            };
            let fmt_info = build_func_info(fmt_ast, &p, None, Some(&target_ty));
            if fmt_info.params.len() != 1
                || !fmt_ast.params.first().is_some_and(|p| p.is_self)
                || fmt_info.params[0].mode != Mode::R
            {
                self.err(
                    fmt_ast.span,
                    "E_TYPE",
                    "Display::fmt must take (self r)".into(),
                );
            }
            if fmt_info.ret != Ty::String {
                self.err(
                    fmt_ast.span,
                    "E_TYPE",
                    format!(
                        "Display::fmt must return String, found {}",
                        fmt_info.ret.korr()
                    ),
                );
            }
            for impl_ast in &im.fns {
                if impl_ast.name != "fmt" {
                    self.err(
                        impl_ast.span,
                        "E_TYPE",
                        format!("method {} is not a member of trait Display", impl_ast.name),
                    );
                }
            }
            return;
        }
        let Some(tr) = self
            .index
            .traits
            .iter()
            .find(|t| t.path.last().map(String::as_str) == Some(trait_name))
            .cloned()
        else {
            self.err(
                im.ty.span,
                "E_UNDEF",
                format!("undefined trait {trait_name}"),
            );
            return;
        };
        let tname = ty_impl_key(&target_ty);
        let mut p = prefix.to_vec();
        p.push(tname);
        for req in &tr.fns {
            let mname = req.path.last().map(String::as_str).unwrap_or("");
            let Some(impl_ast) = im.fns.iter().find(|f| f.name == mname) else {
                self.err(
                    im.ty.span,
                    "E_TYPE",
                    format!(
                        "missing method {mname} in impl {trait_name} for {}",
                        target_ty.korr()
                    ),
                );
                continue;
            };
            let impl_info = build_func_info(impl_ast, &p, None, Some(&target_ty));
            if impl_info.params.len() != req.params.len() {
                self.err(
                    impl_ast.span,
                    "E_TYPE",
                    format!(
                        "method {mname} has {} parameters, trait {trait_name} expects {}",
                        impl_info.params.len(),
                        req.params.len()
                    ),
                );
                continue;
            }
            for (i, (rp, ip)) in req.params.iter().zip(impl_info.params.iter()).enumerate() {
                if rp.mode != ip.mode {
                    self.err(
                        impl_ast.span,
                        "E_TYPE",
                        format!(
                            "method {mname} parameter {} mode mismatch: expected {}, found {}",
                            i + 1,
                            mode_word(rp.mode),
                            mode_word(ip.mode)
                        ),
                    );
                }
                if rp.name != "self" && rp.ty != ip.ty {
                    self.err(
                        impl_ast.span,
                        "E_TYPE",
                        format!(
                            "method {mname} parameter {} expects {}, found {}",
                            i + 1,
                            rp.ty.korr(),
                            ip.ty.korr()
                        ),
                    );
                }
            }
            if impl_info.ret != req.ret {
                self.err(
                    impl_ast.span,
                    "E_TYPE",
                    format!(
                        "method {mname} returns {}, trait {trait_name} expects {}",
                        impl_info.ret.korr(),
                        req.ret.korr()
                    ),
                );
            }
        }
        for impl_ast in &im.fns {
            if !tr
                .fns
                .iter()
                .any(|req| req.path.last().map(String::as_str) == Some(impl_ast.name.as_str()))
            {
                self.err(
                    impl_ast.span,
                    "E_TYPE",
                    format!(
                        "method {} is not a member of trait {trait_name}",
                        impl_ast.name
                    ),
                );
            }
        }
    }

    fn check_struct_finite(&mut self, s: &StructItem, prefix: &[String]) {
        let path = join(prefix, &s.name);
        let Some(info) = self.index.structs.iter().find(|st| st.path == path) else {
            return;
        };
        if struct_is_recursive(self.index, info) {
            self.err(s.span, "E_TYPE", format!("recursive type {}", s.name));
        }
    }

    /// Typechecks a single function body, binding its parameters in the root frame.
    fn check_fn(&mut self, f: &FnItem, prefix: &[String]) {
        let Some(body) = &f.body else {
            return;
        };
        let path = join(prefix, &f.name);
        let info = self
            .index
            .funcs
            .iter()
            .find(|fn_| fn_.path == path)
            .map(|info| {
                (
                    info.ret.clone(),
                    info.generics.clone(),
                    info.generic_bounds.clone(),
                    info.params.clone(),
                )
            });
        let Some((ret, generics, generic_bounds, params)) = info else {
            return;
        };
        if f.test && (!params.is_empty() || !generics.is_empty() || ret != Ty::Unit) {
            self.err(
                f.span,
                "E_TYPE",
                "@test functions must have no parameters, no type parameters, and no return value"
                    .into(),
            );
        }
        for (_, bounds) in &generic_bounds {
            for b in bounds {
                if !self
                    .index
                    .traits
                    .iter()
                    .any(|t| t.path.last().map(String::as_str) == Some(b.as_str()))
                {
                    self.err(f.span, "E_UNDEF", format!("undefined trait {b}"));
                }
            }
        }
        self.ret = ret.clone();
        self.generics = generics;
        self.generic_bounds = generic_bounds;
        self.mod_path = prefix.to_vec();
        self.validate_ty(&ret, f.span);
        for p in &params {
            self.validate_ty(&p.ty, f.span);
        }
        self.scopes = vec![HashMap::new()];
        self.scope_facts = vec![Vec::new()];
        self.loans_r.clear();
        self.loans_w.clear();
        for p in &params {
            self.bind_existing(&p.name, p.ty.clone(), p.mode, p.mode == Mode::W, p.fact);
        }
        let got = self.check_block(body, &ret);
        self.unify(&ret, &got, f.span, "function body");
        self.close_scopes();
    }
}
