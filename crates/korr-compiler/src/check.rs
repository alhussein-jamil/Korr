//! Types, name resolution, and mode checking.

use std::collections::HashMap;

use crate::ast::*;
use crate::diag::Diag;
use crate::parse::parse;

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Unit,
    Never,
    Bool,
    Int,
    Long,
    Uint,
    Ulong,
    Float,
    String,
    Vec(Box<Ty>),
    Named { path: Vec<String>, args: Vec<Ty> },
    Result(Box<Ty>, Box<Ty>),
    Param(String),
}

impl Ty {
    pub fn korr(&self) -> String {
        match self {
            Ty::Unit => "unit".into(),
            Ty::Never => "never".into(),
            Ty::Bool => "bool".into(),
            Ty::Int => "int".into(),
            Ty::Long => "long".into(),
            Ty::Uint => "uint".into(),
            Ty::Ulong => "ulong".into(),
            Ty::Float => "float".into(),
            Ty::String => "String".into(),
            Ty::Vec(t) => format!("Vec<{}>", t.korr()),
            Ty::Named { path, args } => {
                let n = path.last().cloned().unwrap_or_default();
                if args.is_empty() {
                    n
                } else {
                    let a = args.iter().map(Ty::korr).collect::<Vec<_>>().join(", ");
                    format!("{n}<{a}>")
                }
            }
            Ty::Result(o, e) => format!("{}!{}", o.korr(), e.korr()),
            Ty::Param(n) => n.clone(),
        }
    }

    pub fn rust(&self) -> String {
        match self {
            Ty::Unit => "()".into(),
            Ty::Never => "()".into(),
            Ty::Bool => "bool".into(),
            Ty::Int => "i32".into(),
            Ty::Long => "i64".into(),
            Ty::Uint => "u32".into(),
            Ty::Ulong => "u64".into(),
            Ty::Float => "f64".into(),
            Ty::String => "String".into(),
            Ty::Vec(t) => format!("Vec<{}>", t.rust()),
            Ty::Named { path, args } => {
                let n = path.join("::");
                if args.is_empty() {
                    n
                } else {
                    let a = args.iter().map(Ty::rust).collect::<Vec<_>>().join(", ");
                    format!("{n}<{a}>")
                }
            }
            Ty::Result(o, e) => format!("Result<{}, {}>", o.rust(), e.rust()),
            Ty::Param(n) => n.clone(),
        }
    }

    fn numeric(&self) -> bool {
        matches!(
            self,
            Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong | Ty::Float
        )
    }
}

#[derive(Clone, Debug)]
pub struct ParamInfo {
    pub name: String,
    pub mode: Mode,
    pub ty: Ty,
    pub is_self: bool,
}

#[derive(Clone, Debug)]
pub struct FuncInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub params: Vec<ParamInfo>,
    pub ret: Ty,
    pub test: bool,
    pub body: Option<Block>,
    pub abi: Option<String>,
}

#[derive(Clone, Debug)]
pub struct StructInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub fields: Vec<(String, Ty)>,
}

#[derive(Clone, Debug)]
pub struct EnumInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub variants: Vec<(String, Vec<Ty>)>,
}

#[derive(Clone, Debug)]
struct ModScope {
    funcs: Vec<usize>,
    structs: Vec<usize>,
    enums: Vec<usize>,
    children: HashMap<String, ModScope>,
    imports: Vec<(String, Vec<String>)>,
}

impl ModScope {
    fn new() -> Self {
        Self {
            funcs: vec![],
            structs: vec![],
            enums: vec![],
            children: HashMap::new(),
            imports: vec![],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Index {
    pub funcs: Vec<FuncInfo>,
    pub structs: Vec<StructInfo>,
    pub enums: Vec<EnumInfo>,
    root: ModScope,
}

pub struct Checked {
    pub program: Program,
    pub errors: Vec<Diag>,
    pub exprs: HashMap<u32, Ty>,
    pub index: Index,
}

pub fn check_source(src: &str, load: &dyn Fn(&str) -> Option<String>) -> Checked {
    let parsed = parse(src);
    if !parsed.errors.is_empty() {
        return Checked {
            program: parsed.program,
            errors: parsed.errors,
            exprs: HashMap::new(),
            index: Index {
                funcs: vec![],
                structs: vec![],
                enums: vec![],
                root: ModScope::new(),
            },
        };
    }
    let mut program = parsed.program;
    let mut errors = Vec::new();
    fill_mods(&mut program.items, load, &mut errors);
    if !errors.is_empty() {
        return Checked {
            program,
            errors,
            exprs: HashMap::new(),
            index: Index {
                funcs: vec![],
                structs: vec![],
                enums: vec![],
                root: ModScope::new(),
            },
        };
    }
    let mut index = Index {
        funcs: vec![],
        structs: vec![],
        enums: vec![],
        root: ModScope::new(),
    };
    index_items(&program.items, &[], None, &mut index);
    index.canonicalize();
    resolve_imports(&index.root, &index, &mut errors);
    let mut ck = Ck {
        index: &index,
        errors,
        exprs: HashMap::new(),
        scopes: vec![HashMap::new()],
        loans_r: vec![],
        loans_w: vec![],
        ret: Ty::Unit,
        generics: vec![],
        mod_path: vec![],
        loop_depth: 0,
    };
    ck.check_items(&program.items, &[]);
    Checked {
        program,
        errors: ck.errors,
        exprs: ck.exprs,
        index,
    }
}

fn fill_mods(items: &mut [Item], load: &dyn Fn(&str) -> Option<String>, errors: &mut Vec<Diag>) {
    for item in items {
        if let Item::Mod(m) = item {
            if m.items.is_none() {
                match load(&m.name) {
                    Some(src) => {
                        let parsed = parse(&src);
                        if !parsed.errors.is_empty() {
                            errors.extend(parsed.errors);
                        }
                        let mut nested = parsed.program.items;
                        fill_mods(&mut nested, load, errors);
                        m.items = Some(nested);
                    }
                    None => errors.push(Diag {
                        code: "E_UNDEF",
                        line: m.span.line,
                        col: m.span.col,
                        message: format!("missing module {}", m.name),
                    }),
                }
            } else if let Some(nested) = m.items.as_mut() {
                fill_mods(nested, load, errors);
            }
        }
    }
}

fn index_items(items: &[Item], prefix: &[String], abi: Option<&str>, index: &mut Index) {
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
                });
                scope_mut(&mut index.root, prefix).structs.push(id);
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
                index.enums.push(EnumInfo {
                    path: path.clone(),
                    generics: e.generics.clone(),
                    variants,
                });
                scope_mut(&mut index.root, prefix).enums.push(id);
            }
            Item::Impl(im) => {
                let ty = ty_of(&im.ty, &[]);
                let tname = match &ty {
                    Ty::Named { path, .. } => path.last().cloned().unwrap_or_default(),
                    _ => String::new(),
                };
                let mut p = prefix.to_vec();
                p.push(tname);
                for f in &im.fns {
                    index_fn(f, &p, None, index);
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
                scope_mut(&mut index.root, prefix)
                    .children
                    .entry(m.name.clone())
                    .or_insert_with(ModScope::new);
                if let Some(items) = &m.items {
                    index_items(items, &p, None, index);
                }
            }
            Item::Use(u) => {
                let path: Vec<String> = u.path.segs.iter().map(|s| s.name.clone()).collect();
                if let Some(last) = path.last() {
                    scope_mut(&mut index.root, prefix)
                        .imports
                        .push((last.clone(), path));
                }
            }
        }
    }
}

fn index_fn(f: &FnItem, prefix: &[String], abi: Option<String>, index: &mut Index) {
    let path = join(prefix, &f.name);
    let params = f
        .params
        .iter()
        .map(|p| {
            let ty = if p.is_self {
                self_ty(prefix)
            } else {
                p.ty
                    .as_ref()
                    .map(|t| ty_of(t, &f.generics))
                    .unwrap_or(Ty::Unit)
            };
            ParamInfo {
                name: p.name.clone(),
                mode: p.mode,
                ty,
                is_self: p.is_self,
            }
        })
        .collect();
    let ret = f
        .ret
        .as_ref()
        .map(|t| ty_of(t, &f.generics))
        .unwrap_or(Ty::Unit);
    let id = index.funcs.len();
    index.funcs.push(FuncInfo {
        path,
        generics: f.generics.clone(),
        params,
        ret,
        test: f.test,
        body: f.body.clone(),
        abi,
    });
    scope_mut(&mut index.root, prefix).funcs.push(id);
}

fn self_ty(prefix: &[String]) -> Ty {
    // prefix ends with the type name for impl methods.
    if prefix.is_empty() {
        return Ty::Unit;
    }
    Ty::Named {
        path: vec![prefix.last().cloned().unwrap()],
        args: vec![],
    }
}

fn join(prefix: &[String], name: &str) -> Vec<String> {
    let mut p = prefix.to_vec();
    p.push(name.to_string());
    p
}

fn scope_mut<'a>(root: &'a mut ModScope, prefix: &[String]) -> &'a mut ModScope {
    let mut cur = root;
    for name in prefix {
        cur = cur.children.entry(name.clone()).or_insert_with(ModScope::new);
    }
    cur
}

fn scope_ref<'a>(root: &'a ModScope, prefix: &[String]) -> Option<&'a ModScope> {
    let mut cur = root;
    for name in prefix {
        cur = cur.children.get(name)?;
    }
    Some(cur)
}

pub fn ty_of(ty: &Type, generics: &[String]) -> Ty {
    match &ty.kind {
        TypeKind::Bang(a, b) => Ty::Result(Box::new(ty_of(a, generics)), Box::new(ty_of(b, generics))),
        TypeKind::Path(path, args) => {
            let name = path.segs.last().map(|s| s.name.as_str()).unwrap_or("");
            let args: Vec<Ty> = args.iter().map(|t| ty_of(t, generics)).collect();
            if args.is_empty() && generics.iter().any(|g| g == name) {
                return Ty::Param(name.to_string());
            }
            match name {
                "bool" => Ty::Bool,
                "int" => Ty::Int,
                "long" => Ty::Long,
                "uint" => Ty::Uint,
                "ulong" => Ty::Ulong,
                "float" => Ty::Float,
                "String" => Ty::String,
                "Vec" => Ty::Vec(Box::new(args.first().cloned().unwrap_or(Ty::Int))),
                _ => {
                    let mut p: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
                    if p.is_empty() {
                        p.push(name.to_string());
                    }
                    Ty::Named { path: p, args }
                }
            }
        }
    }
}

fn resolve_imports(scope: &ModScope, index: &Index, errors: &mut Vec<Diag>) {
    for (alias, path) in &scope.imports {
        if lookup_any(index, &index.root, &[], path).is_none() {
            errors.push(Diag {
                code: "E_UNDEF",
                line: 1,
                col: 1,
                message: format!("undefined import {alias}"),
            });
        }
    }
    for child in scope.children.values() {
        resolve_imports(child, index, errors);
    }
}

enum Found {
    Fn(usize),
    Struct(usize),
    Enum(usize),
}

fn lookup_any(index: &Index, scope: &ModScope, mod_path: &[String], path: &[String]) -> Option<Found> {
    if path.is_empty() {
        return None;
    }
    if path.len() == 1 {
        let name = &path[0];
        let here = scope_ref(scope, mod_path).unwrap_or(scope);
        for (alias, full) in &here.imports {
            if alias == name {
                return lookup_any(index, scope, &[], full);
            }
        }
        if let Some(id) = here.funcs.iter().copied().find(|id| index.funcs[*id].path.last().map(String::as_str) == Some(name.as_str())) {
            return Some(Found::Fn(id));
        }
        if let Some(id) = here.structs.iter().copied().find(|id| index.structs[*id].path.last().map(String::as_str) == Some(name.as_str())) {
            return Some(Found::Struct(id));
        }
        if let Some(id) = here.enums.iter().copied().find(|id| index.enums[*id].path.last().map(String::as_str) == Some(name.as_str())) {
            return Some(Found::Enum(id));
        }
        if !mod_path.is_empty() {
            return lookup_any(index, scope, &mod_path[..mod_path.len() - 1], path);
        }
        return None;
    }
    let here = scope_ref(scope, mod_path).unwrap_or(scope);
    if let Some(child) = here.children.get(&path[0]) {
        return lookup_in_child(index, child, &path[1..]);
    }
    if !mod_path.is_empty() {
        return lookup_any(index, scope, &mod_path[..mod_path.len() - 1], path);
    }
    None
}

fn lookup_in_child(index: &Index, scope: &ModScope, path: &[String]) -> Option<Found> {
    if path.len() == 1 {
        let name = &path[0];
        if let Some(id) = scope.funcs.iter().copied().find(|id| index.funcs[*id].path.last().map(String::as_str) == Some(name)) {
            return Some(Found::Fn(id));
        }
        if let Some(id) = scope.structs.iter().copied().find(|id| index.structs[*id].path.last().map(String::as_str) == Some(name)) {
            return Some(Found::Struct(id));
        }
        if let Some(id) = scope.enums.iter().copied().find(|id| index.enums[*id].path.last().map(String::as_str) == Some(name)) {
            return Some(Found::Enum(id));
        }
        return None;
    }
    let child = scope.children.get(&path[0])?;
    lookup_in_child(index, child, &path[1..])
}

impl Index {
    pub fn canonicalize(&mut self) {
        let structs: Vec<Vec<String>> = self.structs.iter().map(|s| s.path.clone()).collect();
        let enums: Vec<Vec<String>> = self.enums.iter().map(|e| e.path.clone()).collect();
        let canon = |path: Vec<String>| -> Vec<String> {
            if path.len() == 1 {
                if let Some(p) = structs.iter().find(|p| p.last() == path.last()) {
                    return p.clone();
                }
                if let Some(p) = enums.iter().find(|p| p.last() == path.last()) {
                    return p.clone();
                }
            }
            path
        };
        let fix = |ty: Ty| fix_ty(ty, &canon);
        for f in &mut self.funcs {
            for p in &mut f.params {
                p.ty = fix(p.ty.clone());
            }
            f.ret = fix(f.ret.clone());
        }
        for s in &mut self.structs {
            for field in &mut s.fields {
                field.1 = fix(field.1.clone());
            }
        }
        for e in &mut self.enums {
            for var in &mut e.variants {
                for t in &mut var.1 {
                    *t = fix(t.clone());
                }
            }
        }
    }

    pub fn is_copy(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Unit | Ty::Never | Ty::Bool | Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong | Ty::Float => true,
            Ty::String | Ty::Vec(_) | Ty::Param(_) => false,
            Ty::Result(a, b) => self.is_copy(a) && self.is_copy(b),
            Ty::Named { path, args } => {
                if let Some(s) = self.structs.iter().find(|s| &s.path == path || s.path.last() == path.last()) {
                    let map = subst_map(&s.generics, args);
                    s.fields.iter().all(|(_, t)| self.is_copy(&apply(t, &map)))
                } else if let Some(e) = self.enums.iter().find(|e| &e.path == path || e.path.last() == path.last()) {
                    let map = subst_map(&e.generics, args);
                    e.variants.iter().all(|(_, fs)| fs.iter().all(|t| self.is_copy(&apply(t, &map))))
                } else {
                    false
                }
            }
        }
    }

    pub fn fn_by_path(&self, path: &[String]) -> Option<usize> {
        self.funcs.iter().position(|f| f.path == path)
    }
}

fn fix_ty(ty: Ty, canon: &dyn Fn(Vec<String>) -> Vec<String>) -> Ty {
    match ty {
        Ty::Vec(t) => Ty::Vec(Box::new(fix_ty(*t, canon))),
        Ty::Result(a, b) => Ty::Result(Box::new(fix_ty(*a, canon)), Box::new(fix_ty(*b, canon))),
        Ty::Named { path, args } => Ty::Named {
            path: canon(path),
            args: args.into_iter().map(|t| fix_ty(t, canon)).collect(),
        },
        other => other,
    }
}

fn subst_map(params: &[String], args: &[Ty]) -> HashMap<String, Ty> {
    params.iter().cloned().zip(args.iter().cloned()).collect()
}

pub fn apply(ty: &Ty, map: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::Param(n) => map.get(n).cloned().unwrap_or_else(|| ty.clone()),
        Ty::Vec(t) => Ty::Vec(Box::new(apply(t, map))),
        Ty::Result(a, b) => Ty::Result(Box::new(apply(a, map)), Box::new(apply(b, map))),
        Ty::Named { path, args } => Ty::Named {
            path: path.clone(),
            args: args.iter().map(|t| apply(t, map)).collect(),
        },
        _ => ty.clone(),
    }
}

#[derive(Clone, Copy)]
enum Need {
    Read,
    R,
    W,
    Own,
}

struct Local {
    ty: Ty,
    mode: Mode,
    mutbl: bool,
    moved: bool,
}

struct Ck<'a> {
    index: &'a Index,
    errors: Vec<Diag>,
    exprs: HashMap<u32, Ty>,
    scopes: Vec<HashMap<String, Local>>,
    loans_r: Vec<String>,
    loans_w: Vec<String>,
    ret: Ty,
    generics: Vec<String>,
    mod_path: Vec<String>,
    loop_depth: u32,
}

impl Ck<'_> {
    fn check_items(&mut self, items: &[Item], prefix: &[String]) {
        for item in items {
            match item {
                Item::Fn(f) => self.check_fn(f, prefix),
                Item::Impl(im) => {
                    let ty = ty_of(&im.ty, &[]);
                    let tname = match &ty {
                        Ty::Named { path, .. } => path.last().cloned().unwrap_or_default(),
                        _ => String::new(),
                    };
                    let mut p = prefix.to_vec();
                    p.push(tname);
                    for f in &im.fns {
                        self.check_fn(f, &p);
                    }
                }
                Item::Mod(m) => {
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if let Some(items) = &m.items {
                        self.check_items(items, &p);
                    }
                }
                Item::Extern(_) | Item::Struct(_) | Item::Enum(_) | Item::Use(_) => {}
            }
        }
    }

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
                    info.params.clone(),
                )
            });
        let Some((ret, generics, params)) = info else {
            return;
        };
        self.ret = ret.clone();
        self.generics = generics;
        self.mod_path = prefix.to_vec();
        self.scopes = vec![HashMap::new()];
        self.loans_r.clear();
        self.loans_w.clear();
        for p in &params {
            self.scopes[0].insert(
                p.name.clone(),
                Local {
                    ty: p.ty.clone(),
                    mode: p.mode,
                    mutbl: p.mode == Mode::W,
                    moved: false,
                },
            );
        }
        let got = self.check_block(body, &ret);
        self.unify(&ret, &got, f.span, "function body");
    }

    fn check_block(&mut self, b: &Block, expected: &Ty) -> Ty {
        if b.stmts.is_empty() {
            return Ty::Unit;
        }
        let last = b.stmts.len() - 1;
        let mut ty = Ty::Unit;
        for (i, stmt) in b.stmts.iter().enumerate() {
            self.loans_r.clear();
            self.loans_w.clear();
            if i == last {
                ty = self.check_stmt(stmt, expected);
            } else {
                let t = self.check_stmt(stmt, &Ty::Unit);
                if t != Ty::Unit && t != Ty::Never {
                    self.err(stmt.span, "E_TYPE", format!("expected unit, found {}", t.korr()));
                }
            }
        }
        ty
    }

    fn check_stmt(&mut self, s: &Stmt, expected: &Ty) -> Ty {
        match &s.kind {
            StmtKind::Let { mutable, name, mode, init } => {
                if matches!(mode, Some(Mode::R | Mode::W)) {
                    self.err(s.span, "E_MODE", "cannot store a borrow".into());
                }
                let ty = self.check_expr(init, None, Need::Own);
                self.scopes.last_mut().unwrap().insert(
                    name.clone(),
                    Local {
                        ty,
                        mode: Mode::Own,
                        mutbl: *mutable,
                        moved: false,
                    },
                );
                Ty::Unit
            }
            StmtKind::Return(e) => {
                let ty = self.check_expr(e, Some(&self.ret.clone()), Need::Own);
                self.unify(&self.ret.clone(), &ty, e.span, "return");
                Ty::Never
            }
            StmtKind::While { cond, body } => {
                let c = self.check_expr(cond, Some(&Ty::Bool), Need::Read);
                self.unify(&Ty::Bool, &c, cond.span, "while");
                self.loans_r.clear();
                self.loans_w.clear();
                self.loop_depth += 1;
                self.check_block(body, &Ty::Unit);
                self.loop_depth -= 1;
                Ty::Unit
            }
            StmtKind::For { name, start, end, body } => {
                let a = self.check_expr(start, Some(&Ty::Int), Need::Read);
                let b = self.check_expr(end, Some(&Ty::Int), Need::Read);
                self.unify(&Ty::Int, &a, start.span, "for");
                self.unify(&Ty::Int, &b, end.span, "for");
                self.scopes.push(HashMap::new());
                self.scopes.last_mut().unwrap().insert(
                    name.clone(),
                    Local {
                        ty: Ty::Int,
                        mode: Mode::Own,
                        mutbl: false,
                        moved: false,
                    },
                );
                self.loans_r.clear();
                self.loans_w.clear();
                self.loop_depth += 1;
                self.check_block(body, &Ty::Unit);
                self.loop_depth -= 1;
                self.scopes.pop();
                Ty::Unit
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.err(s.span, "E_TYPE", "loop control outside a loop".into());
                }
                Ty::Never
            }
            StmtKind::If { cond, then, els } => {
                let c = self.check_expr(cond, Some(&Ty::Bool), Need::Read);
                self.unify(&Ty::Bool, &c, cond.span, "if");
                self.loans_r.clear();
                self.loans_w.clear();
                match els {
                    None => {
                        self.check_block(then, &Ty::Unit);
                        Ty::Unit
                    }
                    Some(Else::Block(b)) => {
                        let a = self.check_block(then, expected);
                        self.loans_r.clear();
                        self.loans_w.clear();
                        let bty = self.check_block(b, expected);
                        self.merge_branch(expected, &a, &bty, s.span)
                    }
                    Some(Else::If(inner)) => {
                        let a = self.check_block(then, expected);
                        let bty = self.check_stmt(inner, expected);
                        self.merge_branch(expected, &a, &bty, s.span)
                    }
                }
            }
            StmtKind::Assign { place, expr } => {
                let rhs = self.check_expr(expr, None, Need::Read);
                self.loans_r.clear();
                self.loans_w.clear();
                let lhs = self.check_place_write(place);
                self.unify(&lhs, &rhs, expr.span, "assignment");
                Ty::Unit
            }
            StmtKind::Expr(e) => self.check_expr(e, Some(expected), Need::Own),
        }
    }

    fn merge_branch(&mut self, expected: &Ty, a: &Ty, b: &Ty, span: Span) -> Ty {
        if *a == Ty::Never {
            return b.clone();
        }
        if *b == Ty::Never {
            return a.clone();
        }
        if a == b {
            return a.clone();
        }
        if *expected != Ty::Unit && (a == expected || b == expected) {
            if a != expected {
                self.err(span, "E_TYPE", format!("expected {}, found {}", expected.korr(), a.korr()));
            }
            if b != expected {
                self.err(span, "E_TYPE", format!("expected {}, found {}", expected.korr(), b.korr()));
            }
            return expected.clone();
        }
        self.err(span, "E_TYPE", format!("expected {}, found {}", a.korr(), b.korr()));
        a.clone()
    }

    fn check_expr(&mut self, e: &Expr, expected: Option<&Ty>, need: Need) -> Ty {
        let ty = self.check_expr_inner(e, expected, need);
        self.exprs.insert(e.id, ty.clone());
        ty
    }

    fn check_expr_inner(&mut self, e: &Expr, expected: Option<&Ty>, need: Need) -> Ty {
        match &e.kind {
            ExprKind::Int(_) => coerce_lit(expected),
            ExprKind::Float(_) => Ty::Float,
            ExprKind::Str(_) => Ty::String,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Path(path) => self.check_path(path, expected, need, e.span),
            ExprKind::Unary { op, expr } => {
                let t = self.check_expr(expr, None, Need::Read);
                match op {
                    UnOp::Neg => {
                        if !t.numeric() {
                            self.err(expr.span, "E_TYPE", format!("expected number, found {}", t.korr()));
                        }
                        t
                    }
                    UnOp::Not => {
                        self.unify(&Ty::Bool, &t, expr.span, "not");
                        Ty::Bool
                    }
                }
            }
            ExprKind::Binary { op, left, right } => self.check_bin(*op, left, right),
            ExprKind::Call { callee, args } => self.check_call(callee, args, expected, e.span),
            ExprKind::Field { expr, name } => {
                let base = self.check_expr(expr, None, Need::R);
                self.field_ty(&base, name, e.span)
            }
            ExprKind::Index { expr, index } => self.check_index(expr, index, Need::R, e.span),
            ExprKind::Cast { expr, ty } => {
                let from = self.check_expr(expr, None, Need::Read);
                let to = ty_of(ty, &self.generics);
                if !from.numeric() || !to.numeric() {
                    self.err(e.span, "E_TYPE", format!("cannot cast {} to {}", from.korr(), to.korr()));
                }
                to
            }
            ExprKind::Try(inner) => {
                let t = self.check_expr(inner, None, Need::Own);
                match t {
                    Ty::Result(ok, err) => {
                        match &self.ret {
                            Ty::Result(_, want) if *want == err => {}
                            _ => self.err(e.span, "E_TYPE", format!("? in function returning {}", self.ret.korr())),
                        }
                        *ok
                    }
                    other => {
                        self.err(e.span, "E_TYPE", format!("expected result, found {}", other.korr()));
                        Ty::Unit
                    }
                }
            }
            ExprKind::Struct { path, fields } => self.check_struct(path, fields, e.span),
            ExprKind::Match { expr, arms } => self.check_match(expr, arms, expected, e.span),
        }
    }

    fn check_bin(&mut self, op: BinOp, left: &Expr, right: &Expr) -> Ty {
        let a = self.check_expr(left, None, Need::Read);
        let b = self.check_expr(right, Some(&a), Need::Read);
        match op {
            BinOp::And | BinOp::Or => {
                self.unify(&Ty::Bool, &a, left.span, "operand");
                self.unify(&Ty::Bool, &b, right.span, "operand");
                Ty::Bool
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                if a != b && b != Ty::Never {
                    self.err(right.span, "E_TYPE", format!("expected {}, found {}", a.korr(), b.korr()));
                }
                Ty::Bool
            }
            _ => {
                if !a.numeric() {
                    self.err(left.span, "E_TYPE", format!("expected number, found {}", a.korr()));
                }
                if a != b {
                    self.err(right.span, "E_TYPE", format!("expected {}, found {}", a.korr(), b.korr()));
                }
                a
            }
        }
    }

    fn check_path(&mut self, path: &Path, expected: Option<&Ty>, need: Need, span: Span) -> Ty {
        if path.segs.len() == 1 && path.segs[0].tys.is_empty() {
            let name = &path.segs[0].name;
            if self.lookup_local(name).is_some() {
                return self.touch(name, need, span);
            }
            if let Some(ty) = self.unit_variant(name, expected) {
                return ty;
            }
        }
        let names: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
        match lookup_any(self.index, &self.index.root, &self.mod_path, &names) {
            Some(Found::Fn(_)) => {
                self.err(span, "E_TYPE", format!("function {names:?} used as a value"));
                Ty::Unit
            }
            Some(Found::Struct(id)) => Ty::Named {
                path: self.index.structs[id].path.clone(),
                args: vec![],
            },
            Some(Found::Enum(id)) => Ty::Named {
                path: self.index.enums[id].path.clone(),
                args: vec![],
            },
            None => {
                self.err(span, "E_UNDEF", format!("undefined name {}", names.join("::")));
                Ty::Unit
            }
        }
    }

    fn unit_variant(&mut self, name: &str, expected: Option<&Ty>) -> Option<Ty> {
        let Ty::Named { path, args } = expected? else {
            return None;
        };
        let en = self.index.enums.iter().find(|e| &e.path == path || e.path.last() == path.last())?;
        let var = en.variants.iter().find(|v| v.0 == name)?;
        if !var.1.is_empty() {
            return None;
        }
        let _ = args;
        Some(Ty::Named {
            path: path.clone(),
            args: args.clone(),
        })
    }

    fn check_call(&mut self, callee: &Expr, args: &[Expr], expected: Option<&Ty>, span: Span) -> Ty {
        if let ExprKind::Path(path) = &callee.kind {
            if path.segs.len() == 1 && path.segs[0].name == "assert" {
                if args.len() != 1 {
                    self.err(span, "E_TYPE", "assert takes one argument".into());
                }
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::Bool), Need::Read);
                    self.unify(&Ty::Bool, &t, a.span, "assert");
                }
                self.exprs.insert(callee.id, Ty::Unit);
                return Ty::Unit;
            }
            if path.segs.len() == 1 && path.segs[0].name == "print" {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, None, Need::Read);
                    if t != Ty::Int && t != Ty::String {
                        self.err(a.span, "E_TYPE", format!("print expects int or String, found {}", t.korr()));
                    }
                }
                self.exprs.insert(callee.id, Ty::Unit);
                return Ty::Unit;
            }
            if path.segs.len() == 1 {
                let name = &path.segs[0].name;
                if let Some(ty) = self.ctor(name, args, expected, span) {
                    self.exprs.insert(callee.id, ty.clone());
                    return ty;
                }
            }
            if path.segs.first().map(|s| s.name.as_str()) == Some("Vec") && path.segs.last().map(|s| s.name.as_str()) == Some("new") {
                let inner = path.segs[0].tys.first().map(|t| ty_of(t, &self.generics)).unwrap_or(Ty::Int);
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "Vec::new takes no arguments".into());
                }
                let ty = Ty::Vec(Box::new(inner));
                self.exprs.insert(callee.id, ty.clone());
                return ty;
            }
            let names: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
            if let Some(Found::Fn(id)) = lookup_any(self.index, &self.index.root, &self.mod_path, &names) {
                let func = &self.index.funcs[id];
                let subst = self.infer_call(func, args, span);
                let ret = apply(&func.ret, &subst);
                self.exprs.insert(callee.id, ret.clone());
                return ret;
            }
            self.err(span, "E_UNDEF", format!("undefined function {}", names.join("::")));
            return Ty::Unit;
        }
        if let ExprKind::Field { expr, name } = &callee.kind {
            let base = self.check_expr(expr, None, Need::R);
            // Re-borrow with the method's mode. The R above was only to type the receiver;
            // clear it so the real mode is the one that sticks for the arguments.
            if let ExprKind::Path(p) = &expr.kind {
                if p.segs.len() == 1 {
                    let n = &p.segs[0].name;
                    self.loans_r.retain(|x| x != n);
                    self.loans_w.retain(|x| x != n);
                }
            }
            return self.check_method(&base, expr, name, args, span, callee.id);
        }
        self.err(span, "E_TYPE", "cannot call this expression".into());
        Ty::Unit
    }

    fn infer_call(&mut self, func: &FuncInfo, args: &[Expr], span: Span) -> HashMap<String, Ty> {
        if func.params.len() != args.len() {
            self.err(span, "E_TYPE", format!("expected {} arguments, found {}", func.params.len(), args.len()));
        }
        let mut subst = HashMap::new();
        for (p, a) in func.params.iter().zip(args.iter()) {
            let need = match p.mode {
                Mode::R => Need::R,
                Mode::W => Need::W,
                Mode::Own => Need::Own,
            };
            let want = apply(&p.ty, &subst);
            let got = self.check_expr(a, Some(&want), need);
            bind_subst(&p.ty, &got, &mut subst);
            if !matches!(want, Ty::Param(_)) && want != got && got != Ty::Never {
                self.err(a.span, "E_TYPE", format!("expected {}, found {}", want.korr(), got.korr()));
            }
        }
        subst
    }

    fn ctor(&mut self, name: &str, args: &[Expr], expected: Option<&Ty>, span: Span) -> Option<Ty> {
        if let Some(Ty::Result(ok, err)) = expected {
            if name == "Ok" || name == "Err" {
                let want = if name == "Ok" { ok.as_ref() } else { err.as_ref() };
                if args.len() != 1 {
                    self.err(span, "E_TYPE", format!("{name} takes one argument"));
                }
                if let Some(a) = args.first() {
                    let got = self.check_expr(a, Some(want), Need::Own);
                    self.unify(want, &got, a.span, name);
                }
                return Some(Ty::Result(ok.clone(), err.clone()));
            }
        }
        if let Some(Ty::Named { path, args: targs }) = expected {
            if let Some(en) = self.index.enums.iter().find(|e| &e.path == path || e.path.last() == path.last()) {
                if let Some(var) = en.variants.iter().find(|v| v.0 == name) {
                    let map = subst_map(&en.generics, targs);
                    if var.1.len() != args.len() {
                        self.err(span, "E_TYPE", format!("{name} takes {} arguments", var.1.len()));
                    }
                    for (ft, a) in var.1.iter().zip(args.iter()) {
                        let want = apply(ft, &map);
                        let got = self.check_expr(a, Some(&want), Need::Own);
                        self.unify(&want, &got, a.span, name);
                    }
                    return Some(Ty::Named { path: path.clone(), args: targs.clone() });
                }
            }
        }
        None
    }

    fn check_method(&mut self, base: &Ty, recv: &Expr, name: &str, args: &[Expr], span: Span, callee_id: u32) -> Ty {
        if let Ty::Vec(inner) = base {
            let mode = if name == "push" { Need::W } else { Need::R };
            self.reborrow(recv, mode, span);
            if name == "push" {
                if args.len() != 1 {
                    self.err(span, "E_TYPE", "push takes one argument".into());
                }
                if let Some(a) = args.first() {
                    let got = self.check_expr(a, Some(inner), Need::Own);
                    self.unify(inner, &got, a.span, "push");
                }
                self.exprs.insert(callee_id, Ty::Unit);
                return Ty::Unit;
            }
            if name == "len" {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "len takes no arguments".into());
                }
                self.exprs.insert(callee_id, Ty::Int);
                return Ty::Int;
            }
        }
        if let Ty::Named { path, .. } = base {
            let tname = path.last().map(String::as_str).unwrap_or("");
            if let Some(func) = self.index.funcs.iter().find(|f| {
                f.path.len() >= 2 && f.path[f.path.len() - 2] == tname && f.path.last().map(String::as_str) == Some(name)
            }) {
                let self_mode = func.params.first().map(|p| p.mode).unwrap_or(Mode::R);
                let need = match self_mode {
                    Mode::W => Need::W,
                    Mode::Own => Need::Own,
                    Mode::R => Need::R,
                };
                self.reborrow(recv, need, span);
                let rest: Vec<ParamInfo> = func.params.iter().skip(1).cloned().collect();
                let dummy = FuncInfo {
                    path: func.path.clone(),
                    generics: func.generics.clone(),
                    params: rest,
                    ret: func.ret.clone(),
                    test: false,
                    body: None,
                    abi: None,
                };
                let subst = self.infer_call(&dummy, args, span);
                let ret = apply(&func.ret, &subst);
                self.exprs.insert(callee_id, ret.clone());
                return ret;
            }
        }
        self.err(span, "E_UNDEF", format!("no method {name}"));
        Ty::Unit
    }

    fn reborrow(&mut self, recv: &Expr, need: Need, span: Span) {
        if let ExprKind::Path(p) = &recv.kind {
            if p.segs.len() == 1 {
                let _ = self.touch(&p.segs[0].name, need, recv.span);
                return;
            }
        }
        let _ = span;
    }

    fn check_struct(&mut self, path: &Path, fields: &[(String, Expr)], span: Span) -> Ty {
        let names: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
        let Some(Found::Struct(id)) = lookup_any(self.index, &self.index.root, &self.mod_path, &names) else {
            self.err(span, "E_UNDEF", format!("undefined struct {}", names.join("::")));
            return Ty::Unit;
        };
        let info = &self.index.structs[id];
        let ty = Ty::Named {
            path: info.path.clone(),
            args: vec![],
        };
        for (fname, fty) in &info.fields {
            match fields.iter().find(|(n, _)| n == fname) {
                Some((_, e)) => {
                    let got = self.check_expr(e, Some(fty), Need::Own);
                    self.unify(fty, &got, e.span, "field");
                }
                None => self.err(span, "E_TYPE", format!("missing field {fname}")),
            }
        }
        ty
    }

    fn check_match(&mut self, expr: &Expr, arms: &[Arm], expected: Option<&Ty>, span: Span) -> Ty {
        let scrut = self.check_expr(expr, None, Need::Own);
        let mut out: Option<Ty> = None;
        for arm in arms {
            self.scopes.push(HashMap::new());
            self.bind_pat(&arm.pat, &scrut);
            let t = self.check_expr(&arm.expr, expected, Need::Own);
            self.scopes.pop();
            out = Some(match out {
                None => t,
                Some(prev) if prev == t || t == Ty::Never => prev,
                Some(prev) if prev == Ty::Never => t,
                Some(prev) => {
                    self.err(arm.span, "E_TYPE", format!("expected {}, found {}", prev.korr(), t.korr()));
                    prev
                }
            });
        }
        let _ = span;
        out.unwrap_or(Ty::Unit)
    }

    fn bind_pat(&mut self, pat: &Pat, ty: &Ty) {
        match pat {
            Pat::Wild(_) | Pat::Lit(_) => {}
            Pat::Bind(name, _) => {
                self.scopes.last_mut().unwrap().insert(
                    name.clone(),
                    Local {
                        ty: ty.clone(),
                        mode: Mode::Own,
                        mutbl: false,
                        moved: false,
                    },
                );
            }
            Pat::Variant { name, fields, span } => {
                let payloads = self.variant_fields(ty, name, *span);
                for (p, fty) in fields.iter().zip(payloads.iter()) {
                    self.bind_pat(p, fty);
                }
            }
        }
    }

    fn variant_fields(&mut self, ty: &Ty, name: &str, span: Span) -> Vec<Ty> {
        match ty {
            Ty::Result(ok, err) if name == "Ok" => vec![(**ok).clone()],
            Ty::Result(ok, err) if name == "Err" => {
                let _ = ok;
                vec![(**err).clone()]
            }
            Ty::Named { path, args } => {
                if let Some(en) = self.index.enums.iter().find(|e| &e.path == path || e.path.last() == path.last()) {
                    if let Some(var) = en.variants.iter().find(|v| v.0 == name) {
                        let map = subst_map(&en.generics, args);
                        return var.1.iter().map(|t| apply(t, &map)).collect();
                    }
                }
                self.err(span, "E_TYPE", format!("no variant {name}"));
                vec![]
            }
            Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong => vec![],
            _ => {
                self.err(span, "E_TYPE", format!("cannot match {}", ty.korr()));
                vec![]
            }
        }
    }

    fn check_index(&mut self, expr: &Expr, index: &Expr, need: Need, span: Span) -> Ty {
        let base = self.check_expr(expr, None, need);
        let idx = self.check_expr(index, Some(&Ty::Int), Need::Read);
        self.unify(&Ty::Int, &idx, index.span, "index");
        match base {
            Ty::Vec(inner) => *inner,
            other => {
                self.err(span, "E_TYPE", format!("{} cannot be indexed", other.korr()));
                Ty::Unit
            }
        }
    }

    fn field_ty(&mut self, base: &Ty, name: &str, span: Span) -> Ty {
        let Ty::Named { path, args } = base else {
            self.err(span, "E_TYPE", format!("{} has no field {name}", base.korr()));
            return Ty::Unit;
        };
        let Some(s) = self.index.structs.iter().find(|s| &s.path == path || s.path.last() == path.last()) else {
            self.err(span, "E_TYPE", format!("{} has no field {name}", base.korr()));
            return Ty::Unit;
        };
        let map = subst_map(&s.generics, args);
        match s.fields.iter().find(|(n, _)| n == name) {
            Some((_, t)) => apply(t, &map),
            None => {
                self.err(span, "E_TYPE", format!("no field {name}"));
                Ty::Unit
            }
        }
    }

    fn check_place_write(&mut self, place: &Expr) -> Ty {
        match &place.kind {
            ExprKind::Path(p) if p.segs.len() == 1 => {
                let name = &p.segs[0].name;
                self.ensure_mut(name, place.span);
                self.touch(name, Need::W, place.span)
            }
            ExprKind::Field { expr, name } => {
                self.ensure_base_mut(expr, place.span);
                let base = self.check_expr(expr, None, Need::R);
                self.field_ty(&base, name, place.span)
            }
            ExprKind::Index { expr, index } => {
                self.ensure_base_mut(expr, place.span);
                self.check_index(expr, index, Need::W, place.span)
            }
            _ => {
                self.err(place.span, "E_TYPE", "cannot assign to this expression".into());
                Ty::Unit
            }
        }
    }

    fn ensure_mut(&mut self, name: &str, span: Span) {
        let Some(loc) = self.lookup_local(name) else {
            return;
        };
        if loc.mode != Mode::W && !loc.mutbl {
            self.err(span, "E_MODE", format!("{name} is not mutable"));
        }
    }

    fn ensure_base_mut(&mut self, expr: &Expr, span: Span) {
        if let ExprKind::Path(p) = &expr.kind {
            if p.segs.len() == 1 {
                self.ensure_mut(&p.segs[0].name, span);
            }
        } else if let ExprKind::Field { expr, .. } = &expr.kind {
            self.ensure_base_mut(expr, span);
        }
    }

    fn touch(&mut self, name: &str, need: Need, span: Span) -> Ty {
        let Some((moved, ty, mode)) = self.lookup_local(name).map(|loc| (loc.moved, loc.ty.clone(), loc.mode)) else {
            self.err(span, "E_UNDEF", format!("undefined name {name}"));
            return Ty::Unit;
        };
        if moved {
            self.err(span, "E_MOVED", format!("use of moved value {name}"));
            return ty;
        }
        let copy = self.index.is_copy(&ty);
        match need {
            Need::Read => {
                if !copy && mode != Mode::Own {
                    self.err(span, "E_MODE", format!("cannot move out of {} borrow {name}", mode_word(mode)));
                } else if !copy {
                    self.mark_moved(name);
                }
            }
            Need::Own => {
                if !copy && mode == Mode::W {
                    self.err(span, "E_MODE", format!("cannot move out of w borrow {name}"));
                } else if !copy && mode == Mode::R {
                    self.err(span, "E_MODE", format!("cannot move out of r borrow {name}"));
                } else if !copy {
                    if self.loans_w.iter().any(|n| n == name) || self.loans_r.iter().any(|n| n == name) {
                        self.err(span, "E_BORROW", format!("cannot move {name} while borrowed"));
                    }
                    self.mark_moved(name);
                }
            }
            Need::R => {
                if self.loans_w.iter().any(|n| n == name) {
                    self.err(span, "E_BORROW", format!("cannot borrow {name} as r while borrowed as w"));
                } else if !copy {
                    self.loans_r.push(name.to_string());
                }
            }
            Need::W => {
                if self.loans_w.iter().any(|n| n == name) || self.loans_r.iter().any(|n| n == name) {
                    self.err(span, "E_BORROW", format!("cannot borrow {name} as w while borrowed"));
                } else if mode != Mode::W && !self.lookup_local(name).is_some_and(|l| l.mutbl) && !copy {
                    self.err(span, "E_MODE", format!("{name} is not mutable"));
                } else if mode != Mode::W && !self.lookup_local(name).is_some_and(|l| l.mutbl) {
                    self.err(span, "E_MODE", format!("{name} is not mutable"));
                } else {
                    self.loans_w.push(name.to_string());
                }
            }
        }
        let _ = mode;
        ty
    }

    fn mark_moved(&mut self, name: &str) {
        if let Some(loc) = self.lookup_local_mut(name) {
            loc.moved = true;
        }
    }

    fn lookup_local(&self, name: &str) -> Option<&Local> {
        for scope in self.scopes.iter().rev() {
            if let Some(l) = scope.get(name) {
                return Some(l);
            }
        }
        None
    }

    fn lookup_local_mut(&mut self, name: &str) -> Option<&mut Local> {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                return scope.get_mut(name);
            }
        }
        None
    }

    fn unify(&mut self, want: &Ty, got: &Ty, span: Span, _what: &str) {
        if *got == Ty::Never || *want == Ty::Never || want == got {
            return;
        }
        if matches!(want, Ty::Param(_)) || matches!(got, Ty::Param(_)) {
            return;
        }
        self.err(span, "E_TYPE", format!("expected {}, found {}", want.korr(), got.korr()));
    }

    fn err(&mut self, span: Span, code: &'static str, message: String) {
        if self.errors.iter().any(|e| e.line == span.line && e.col == span.col && e.code == code) {
            return;
        }
        self.errors.push(Diag {
            code,
            line: span.line,
            col: span.col,
            message,
        });
    }
}

fn bind_subst(param: &Ty, got: &Ty, subst: &mut HashMap<String, Ty>) {
    match param {
        Ty::Param(n) => {
            subst.entry(n.clone()).or_insert_with(|| got.clone());
        }
        Ty::Vec(p) => {
            if let Ty::Vec(g) = got {
                bind_subst(p, g, subst);
            }
        }
        Ty::Result(a, b) => {
            if let Ty::Result(c, d) = got {
                bind_subst(a, c, subst);
                bind_subst(b, d, subst);
            }
        }
        Ty::Named { args, .. } => {
            if let Ty::Named { args: gargs, .. } = got {
                for (p, g) in args.iter().zip(gargs.iter()) {
                    bind_subst(p, g, subst);
                }
            }
        }
        _ => {}
    }
}

fn coerce_lit(expected: Option<&Ty>) -> Ty {
    match expected {
        Some(Ty::Long) => Ty::Long,
        Some(Ty::Uint) => Ty::Uint,
        Some(Ty::Ulong) => Ty::Ulong,
        Some(Ty::Float) => Ty::Float,
        Some(Ty::Int) => Ty::Int,
        _ => Ty::Int,
    }
}

fn mode_word(m: Mode) -> &'static str {
    match m {
        Mode::R => "r",
        Mode::W => "w",
        Mode::Own => "own",
    }
}
