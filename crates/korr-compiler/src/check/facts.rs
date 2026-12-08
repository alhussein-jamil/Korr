//! LSP facts, ownership/mode borrow checking, scopes, and diagnostic helpers.

use std::collections::HashMap;

use crate::ast::*;
use crate::diag::Diag;

use super::index::{indexed_abi, join, last_path_seg, ty_impl_key, ConstRef, FuncInfo, Index};
use super::resolve::{builtin_hover, fn_hover, lookup_any, mode_word, nearest, Found};
use super::ty::{apply, subst_map, ty_of, Ty, UnionLift};
use super::{Ck, Local, Need};

// Fact kind tags consumed by the LSP / hover / go-to-definition layer.
pub(crate) const F_FUNC: u8 = 1;
pub(crate) const F_PARAM: u8 = 2;
pub(crate) const F_LOCAL: u8 = 3;
pub(crate) const F_STRUCT: u8 = 4;
pub(crate) const F_FIELD: u8 = 5;
pub(crate) const F_ENUM: u8 = 6;
pub(crate) const F_VARIANT: u8 = 7;
pub(crate) const F_MODULE: u8 = 8;
pub(crate) const F_BUILTIN: u8 = 9;
pub(crate) const F_CONST: u8 = 10;
pub(crate) const F_TRAIT: u8 = 11;

#[derive(Clone, Debug)]
pub(crate) struct Fact {
    pub name: String,
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub end_col: u32,
    pub ty_text: String,
    pub mode: Option<Mode>,
    pub kind: u8,
    pub hover: String,
    pub def: u32,
    pub is_def: bool,
    pub scope_end_line: u32,
    pub scope_end_col: u32,
    pub owner: String,
    pub test: bool,
}

/// Everything codegen and the LSP need to know after typechecking finishes.
pub(crate) struct Checked {
    pub program: Program,
    pub errors: Vec<Diag>,
    pub exprs: HashMap<u32, Ty>,
    pub place_mode: HashMap<u32, Mode>,
    pub dropped: std::collections::HashSet<u32>,
    pub resolved_consts: HashMap<u32, ConstRef>,
    pub const_types: HashMap<Vec<String>, Ty>,
    pub const_is_fn: std::collections::HashSet<u32>,
    pub import_const_fns: std::collections::HashSet<Vec<String>>,
    pub resolved_calls: HashMap<u32, Vec<Expr>>,
    pub trait_calls: HashMap<u32, FuncInfo>,
    pub dyn_box: std::collections::HashSet<u32>,
    pub dyn_box_traits: HashMap<u32, String>,
    pub try_coerce: std::collections::HashSet<u32>,
    pub try_union_lift: HashMap<u32, UnionLift>,
    pub err_union_wrap: HashMap<u32, UnionLift>,
    pub debug_types: std::collections::HashSet<Vec<String>>,
    pub display_types: std::collections::HashSet<Vec<String>>,
    pub clone_types: std::collections::HashSet<Vec<String>>,
    pub union_types: std::collections::HashSet<Vec<String>>,
    pub index: Index,
    pub facts: Vec<Fact>,
}

// ============================================================================
//  FACT STAMPING — emit definition facts for hover, go-to-def, and tests
// ============================================================================

#[allow(clippy::too_many_arguments)]
pub(super) fn push_fact(
    facts: &mut Vec<Fact>,
    name: &str,
    file: &str,
    span: Span,
    ty_text: &str,
    mode: Option<Mode>,
    kind: u8,
    hover: String,
    owner: &str,
    test: bool,
) -> u32 {
    if name.is_empty() {
        return u32::MAX;
    }
    let id = facts.len() as u32;
    let end_col = span.col.saturating_add(name.chars().count() as u32);
    facts.push(Fact {
        name: name.to_string(),
        file: file.to_string(),
        line: span.line,
        col: span.col,
        end_col,
        ty_text: ty_text.to_string(),
        mode,
        kind,
        hover,
        def: id,
        is_def: true,
        scope_end_line: u32::MAX,
        scope_end_col: u32::MAX,
        owner: owner.to_string(),
        test,
    });
    id
}

/// Walks the AST once after indexing to emit definition `Fact` entries for every item.
pub(super) fn stamp_items(
    items: &[Item],
    file: &str,
    prefix: &[String],
    index: &mut Index,
    facts: &mut Vec<Fact>,
) {
    for item in items {
        match item {
            Item::Fn(f) => stamp_fn(f, file, prefix, None, index, facts),
            Item::Struct(s) => {
                let path = join(prefix, &s.name);
                let owner = path.join("::");
                let hover = format!("struct {}", s.name);
                push_fact(
                    facts,
                    &s.name,
                    file,
                    s.name_span,
                    &s.name,
                    None,
                    F_STRUCT,
                    hover,
                    &owner,
                    false,
                );
                if let Some(info) = index.structs.iter().find(|st| st.path == path) {
                    let fields: Vec<(String, String)> = info
                        .fields
                        .iter()
                        .map(|(n, ty)| (n.clone(), ty.korr()))
                        .collect();
                    for (field, fty) in fields {
                        let fspan = s
                            .fields
                            .iter()
                            .find(|f| f.name == field)
                            .map(|f| f.span)
                            .unwrap_or(s.name_span);
                        push_fact(
                            facts,
                            &field,
                            file,
                            fspan,
                            &fty,
                            None,
                            F_FIELD,
                            format!("{field}: {fty}"),
                            &owner,
                            false,
                        );
                    }
                }
            }
            Item::Enum(e) => {
                let path = join(prefix, &e.name);
                let owner = path.join("::");
                push_fact(
                    facts,
                    &e.name,
                    file,
                    e.name_span,
                    &e.name,
                    None,
                    F_ENUM,
                    format!("enum {}", e.name),
                    &owner,
                    false,
                );
                if let Some(info) = index.enums.iter().find(|en| en.path == path) {
                    let variants: Vec<(String, String)> = info
                        .variants
                        .iter()
                        .map(|(n, tys)| {
                            let shown = if tys.is_empty() {
                                n.clone()
                            } else {
                                let inner = tys.iter().map(Ty::korr).collect::<Vec<_>>().join(", ");
                                format!("{n}({inner})")
                            };
                            (n.clone(), shown)
                        })
                        .collect();
                    for (name, shown) in variants {
                        let vspan = e
                            .variants
                            .iter()
                            .find(|v| v.name == name)
                            .map(|v| v.span)
                            .unwrap_or(e.name_span);
                        push_fact(
                            facts, &name, file, vspan, &e.name, None, F_VARIANT, shown, &owner,
                            false,
                        );
                    }
                }
            }
            Item::Const(c) => {
                let path = join(prefix, &c.name);
                if let Some(pos) = index.consts.iter().position(|ci| ci.path == path) {
                    let ty_text = index.consts[pos].ty.korr();
                    let owner = path.join("::");
                    let id = push_fact(
                        facts,
                        &c.name,
                        file,
                        c.name_span,
                        &ty_text,
                        None,
                        F_CONST,
                        format!("const {}: {ty_text}", c.name),
                        &owner,
                        false,
                    );
                    index.consts[pos].fact = id;
                }
            }
            Item::Static(s) => {
                let path = join(prefix, &s.name);
                if let Some(pos) = index.consts.iter().position(|ci| ci.path == path) {
                    let ty_text = index.consts[pos].ty.korr();
                    let owner = path.join("::");
                    let id = push_fact(
                        facts,
                        &s.name,
                        file,
                        s.name_span,
                        &ty_text,
                        None,
                        F_CONST,
                        format!("static {}: {ty_text}", s.name),
                        &owner,
                        false,
                    );
                    index.consts[pos].fact = id;
                }
            }
            Item::Trait(tr) => {
                let path = join(prefix, &tr.name);
                let owner = path.join("::");
                push_fact(
                    facts,
                    &tr.name,
                    file,
                    tr.name_span,
                    &tr.name,
                    None,
                    F_TRAIT,
                    format!("trait {}", tr.name),
                    &owner,
                    false,
                );
            }
            Item::Impl(im) => {
                let tname = ty_impl_key(&ty_of(&im.ty, &[]));
                let mut next = prefix.to_vec();
                next.push(tname);
                for f in &im.fns {
                    stamp_fn(f, file, &next, None, index, facts);
                }
            }
            Item::Extern(ex) => {
                for f in &ex.fns {
                    stamp_fn(f, file, prefix, Some(ex.abi.as_str()), index, facts);
                }
            }
            Item::Mod(m) => {
                push_fact(
                    facts,
                    &m.name,
                    file,
                    m.name_span,
                    "module",
                    None,
                    F_MODULE,
                    format!("mod {}", m.name),
                    "",
                    false,
                );
                let next_file = if m.origin.is_empty() {
                    file.to_string()
                } else {
                    m.origin.clone()
                };
                let mut next = prefix.to_vec();
                next.push(m.name.clone());
                if let Some(nested) = &m.items {
                    stamp_items(nested, &next_file, &next, index, facts);
                }
            }
            Item::Use(_) => {}
        }
    }
}

fn stamp_fn(
    f: &FnItem,
    file: &str,
    prefix: &[String],
    abi: Option<&str>,
    index: &mut Index,
    facts: &mut Vec<Fact>,
) {
    let abi = abi.map(|s| indexed_abi(s.to_string()));
    let visible = if abi.as_deref() == Some("Rust") {
        last_path_seg(&f.name)
    } else {
        f.name.as_str()
    };
    let path = join(prefix, visible);
    let Some(pos) = index.funcs.iter().position(|func| func.path == path) else {
        return;
    };
    let hover = fn_hover(&index.funcs[pos]);
    let owner = path.join("::");
    let test = index.funcs[pos].test;
    let id = push_fact(
        facts,
        visible,
        file,
        f.name_span,
        &hover,
        None,
        F_FUNC,
        hover.clone(),
        &owner,
        test,
    );
    index.funcs[pos].fact = id;
    let params: Vec<(String, Span, Ty, Mode)> = index.funcs[pos]
        .params
        .iter()
        .map(|p| (p.name.clone(), p.span, p.ty.clone(), p.mode))
        .collect();
    for (i, (name, span, ty, mode)) in params.into_iter().enumerate() {
        let show = if name == "self" {
            format!("self {}", mode_word(mode))
        } else {
            format!("{name}: {} {}", mode_word(mode), ty.korr())
        };
        let pid = push_fact(
            facts,
            &name,
            file,
            span,
            &ty.korr(),
            Some(mode),
            F_PARAM,
            show,
            &owner,
            false,
        );
        index.funcs[pos].params[i].fact = pid;
    }
}

impl Ck<'_> {
    // Re-applies the method's actual receiver mode (`R`, `W`, or `Own`) after typing the receiver.
    pub(super) fn reborrow(&mut self, recv: &Expr, need: Need) {
        if let ExprKind::Path(p) = &recv.kind {
            if p.segs.len() == 1 {
                self.touch(&p.segs[0].name, need, recv.span);
            }
        }
    }

    // ============================================================================
    //  STRUCTS, PATTERNS & PLACES — literals, match arms, indexing, and field access
    // ============================================================================

    pub(super) fn expr_is_borrowed_place(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Path(p) if p.segs.len() == 1 => self
                .lookup_local(&p.segs[0].name)
                .is_some_and(|l| matches!(l.mode, Mode::R | Mode::W)),
            ExprKind::Field { expr, .. } | ExprKind::Index { expr, .. } => {
                self.expr_is_borrowed_place(expr)
            }
            _ => false,
        }
    }

    pub(super) fn assign_place_hint(&self, place: &Expr) -> Option<Ty> {
        match &place.kind {
            ExprKind::Path(p) if p.segs.len() == 1 => {
                self.lookup_local(&p.segs[0].name).map(|l| l.ty.clone())
            }
            ExprKind::Field { expr, name, .. } => {
                let base = self.assign_place_hint(expr)?;
                let Ty::Named { path, args } = base else {
                    return None;
                };
                let s = self
                    .index
                    .structs
                    .iter()
                    .find(|s| s.path == path || s.path.last() == path.last())?;
                let map = subst_map(&s.generics, &args);
                s.fields
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, t)| apply(t, &map))
            }
            ExprKind::Index { expr, .. } => match self.assign_place_hint(expr)? {
                Ty::Vec(inner) | Ty::Array(inner, _) => Some(*inner),
                _ => None,
            },
            _ => None,
        }
    }

    /// Validates the LHS of an assignment (mutability, non-const, writable place).
    pub(super) fn check_place_write(&mut self, place: &Expr) -> Ty {
        match &place.kind {
            ExprKind::Path(p) if p.segs.len() == 1 => {
                let name = &p.segs[0].name;
                if self.lookup_local(name).is_none() {
                    let names = vec![name.clone()];
                    if matches!(
                        lookup_any(self.index, &self.index.root, &self.mod_path, &names),
                        Some(Found::Const(_))
                    ) {
                        self.err(
                            place.span,
                            "E_MODE",
                            format!("cannot assign to constant {name}"),
                        );
                        return Ty::Unit;
                    }
                }
                if let Some(loc) = self.lookup_local(name) {
                    self.place_mode.insert(place.id, loc.mode);
                }
                self.ensure_mut(name, place.span);
                self.touch(name, Need::W, place.span)
            }
            ExprKind::Field { expr, name, at } => {
                self.ensure_base_mut(expr, place.span);
                let base = self.check_expr(expr, None, Need::R);
                let ty = self.field_ty(&base, name, *at);
                self.note_field(&base, name, *at, &ty);
                ty
            }
            ExprKind::Index { expr, index } => {
                self.ensure_base_mut(expr, place.span);
                self.check_index(expr, index, Need::W, place.span)
            }
            _ => {
                self.err(
                    place.span,
                    "E_TYPE",
                    "cannot assign to this expression".into(),
                );
                Ty::Unit
            }
        }
    }

    pub(super) fn ensure_mut(&mut self, name: &str, span: Span) {
        let Some(loc) = self.lookup_local(name) else {
            return;
        };
        if loc.is_const {
            self.err(span, "E_MODE", format!("cannot assign to constant {name}"));
            return;
        }
        if loc.mode != Mode::W && !loc.mutbl {
            self.err_fix(
                span,
                "E_MODE",
                format!("{name} is not mutable"),
                Some("mut".into()),
            );
        }
    }

    pub(super) fn ensure_base_mut(&mut self, expr: &Expr, span: Span) {
        if let ExprKind::Path(p) = &expr.kind {
            if p.segs.len() == 1 {
                self.ensure_mut(&p.segs[0].name, span);
            }
        } else if let ExprKind::Field { expr, .. } = &expr.kind {
            self.ensure_base_mut(expr, span);
        }
    }

    // ============================================================================
    //  OWNERSHIP & MODE CHECKING — move tracking, r/w loans, and branch merges
    // ============================================================================

    /// The heart of Korr's mode/borrow checker: validates a local access against `need`
    /// (`Read`, `Own`, `R`, `W`), enforces r/w loan exclusivity, and marks non-Copy moves.
    pub(super) fn touch(&mut self, name: &str, mut need: Need, span: Span) -> Ty {
        // Inside a closure, outer-scope locals inherit the closure's capture mode (`Own` or `R`).
        if let Some(cap) = self.capture {
            if let Some(at) = self.scopes.iter().rposition(|s| s.contains_key(name)) {
                if at + 1 < self.scopes.len() {
                    need = cap;
                }
            }
        }
        let Some((moved, ty, mode, fact, is_const)) = self
            .lookup_local(name)
            .map(|loc| (loc.moved, loc.ty.clone(), loc.mode, loc.fact, loc.is_const))
        else {
            self.err_fix(
                span,
                "E_UNDEF",
                format!("undefined name {name}"),
                nearest(&self.scopes, name),
            );
            return Ty::Unit;
        };
        self.note_use(span, fact, &ty, Some(mode));
        if is_const {
            if matches!(need, Need::W) {
                self.err(span, "E_MODE", format!("cannot assign to constant {name}"));
            }
            return ty;
        }
        if moved {
            self.err(span, "E_MOVED", format!("use of moved value {name}"));
            return ty;
        }
        let copy = self.index.is_copy(&ty);
        match need {
            Need::Read => {
                if !copy && mode != Mode::Own {
                    let loan = if mode == Mode::W {
                        "w borrow"
                    } else {
                        "r borrow"
                    };
                    self.err(span, "E_MODE", format!("cannot move out of {loan} {name}"));
                } else if !copy {
                    self.mark_moved(name);
                }
            }
            Need::Own => {
                if !copy && mode == Mode::W {
                    self.err(
                        span,
                        "E_MODE",
                        format!("cannot move out of w borrow {name}"),
                    );
                } else if !copy && mode == Mode::R {
                    self.err_fix(
                        span,
                        "E_MODE",
                        format!("cannot move out of r borrow {name}"),
                        Some("r".into()),
                    );
                } else if !copy {
                    if self.loans_w.iter().any(|n| n == name)
                        || self.loans_r.iter().any(|n| n == name)
                    {
                        self.err(
                            span,
                            "E_BORROW",
                            format!("cannot move {name} while borrowed"),
                        );
                    }
                    self.mark_moved(name);
                }
            }
            Need::R => {
                if self.loans_w.iter().any(|n| n == name) {
                    self.err(
                        span,
                        "E_BORROW",
                        format!("cannot borrow {name} as r while borrowed as w"),
                    );
                } else if !copy {
                    self.loans_r.push(name.to_string());
                }
            }
            Need::W => {
                if self.loans_w.iter().any(|n| n == name) || self.loans_r.iter().any(|n| n == name)
                {
                    self.err(
                        span,
                        "E_BORROW",
                        format!("cannot borrow {name} as w while borrowed"),
                    );
                } else if mode != Mode::W && !self.lookup_local(name).is_some_and(|l| l.mutbl) {
                    self.err_fix(
                        span,
                        "E_MODE",
                        format!("{name} is not mutable"),
                        Some("mut".into()),
                    );
                } else {
                    self.loans_w.push(name.to_string());
                }
            }
        }
        ty
    }

    pub(super) fn moved_set(&self) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        for (i, sc) in self.scopes.iter().enumerate() {
            for (n, l) in sc {
                if l.moved {
                    out.push((i, n.clone()));
                }
            }
        }
        out
    }

    pub(super) fn union_moved(&mut self, other: &[(usize, String)]) {
        let mut all = self.moved_set();
        all.extend(other.iter().cloned());
        self.set_moved(&all);
    }

    pub(super) fn set_moved(&mut self, set: &[(usize, String)]) {
        for (i, sc) in self.scopes.iter_mut().enumerate() {
            for (n, l) in sc.iter_mut() {
                l.moved = set.iter().any(|(j, m)| *j == i && m == n);
            }
        }
    }

    fn mark_moved(&mut self, name: &str) {
        if let Some(loc) = self.lookup_local_mut(name) {
            loc.moved = true;
        }
    }

    pub(super) fn lookup_local(&self, name: &str) -> Option<&Local> {
        for scope in self.scopes.iter().rev() {
            if let Some(l) = scope.get(name) {
                return Some(l);
            }
        }
        None
    }

    pub(super) fn lookup_local_mut(&mut self, name: &str) -> Option<&mut Local> {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                return scope.get_mut(name);
            }
        }
        None
    }

    pub(super) fn mark(&mut self, span: Span) {
        if span.line > 0 {
            self.last_line = span.line;
            self.last_col = span.col;
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.scope_facts.push(Vec::new());
    }

    pub(super) fn pop_scope(&mut self) {
        self.scopes.pop();
        self.seal_frame();
    }

    /// Stamps `scope_end_line` on all definitions in the popped frame so LSP hover/completion knows their lifetime.
    fn seal_frame(&mut self) {
        let line = self.last_line;
        let Some(ids) = self.scope_facts.pop() else {
            return;
        };
        for id in ids {
            if let Some(fact) = self.facts.get_mut(id as usize) {
                if fact.is_def {
                    fact.scope_end_line = line;
                    fact.scope_end_col = u32::MAX;
                }
            }
        }
    }

    pub(super) fn close_scopes(&mut self) {
        while !self.scope_facts.is_empty() {
            self.seal_frame();
        }
        self.scopes.clear();
    }

    fn push_def(
        &mut self,
        name: &str,
        span: Span,
        ty_text: &str,
        mode: Option<Mode>,
        kind: u8,
        hover: String,
    ) -> u32 {
        let file = self.file.clone();
        push_fact(
            &mut self.facts,
            name,
            &file,
            span,
            ty_text,
            mode,
            kind,
            hover,
            "",
            false,
        )
    }

    fn track(&mut self, fact: u32) {
        if fact == u32::MAX {
            return;
        }
        if let Some(frame) = self.scope_facts.last_mut() {
            frame.push(fact);
        }
    }

    pub(super) fn bind_local(&mut self, name: &str, ty: Ty, mode: Mode, mutbl: bool, span: Span) {
        let hover = format!("{name}: {}", ty.korr());
        let ty_text = ty.korr();
        let fact = self.push_def(name, span, &ty_text, Some(mode), F_LOCAL, hover);
        self.track(fact);
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.to_string(),
                Local {
                    ty,
                    mode,
                    mutbl,
                    moved: false,
                    is_const: false,
                    const_ref: None,
                    fact,
                },
            );
        }
    }

    pub(super) fn bind_const_local(&mut self, name: &str, ty: Ty, span: Span, const_ref: ConstRef) {
        let ty_text = ty.korr();
        let hover = format!("const {name}: {ty_text}");
        let fact = self.push_def(name, span, &ty_text, None, F_CONST, hover);
        self.track(fact);
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.to_string(),
                Local {
                    ty,
                    mode: Mode::Own,
                    mutbl: false,
                    moved: false,
                    is_const: true,
                    const_ref: Some(const_ref),
                    fact,
                },
            );
        }
    }

    pub(super) fn bind_existing(&mut self, name: &str, ty: Ty, mode: Mode, mutbl: bool, fact: u32) {
        self.track(fact);
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.to_string(),
                Local {
                    ty,
                    mode,
                    mutbl,
                    moved: false,
                    is_const: false,
                    const_ref: None,
                    fact,
                },
            );
        }
    }

    pub(super) fn note_use(&mut self, span: Span, fact: u32, ty: &Ty, mode: Option<Mode>) {
        if fact == u32::MAX || fact as usize >= self.facts.len() {
            return;
        }
        let (name, kind, hover, def, owner) = {
            let src = &self.facts[fact as usize];
            (
                src.name.clone(),
                src.kind,
                src.hover.clone(),
                src.def,
                src.owner.clone(),
            )
        };
        let end_col = span.col.saturating_add(name.chars().count() as u32);
        self.facts.push(Fact {
            name,
            file: self.file.clone(),
            line: span.line,
            col: span.col,
            end_col,
            ty_text: ty.korr(),
            mode,
            kind,
            hover,
            def,
            is_def: false,
            scope_end_line: 0,
            scope_end_col: 0,
            owner,
            test: false,
        });
    }

    pub(super) fn note_method(&mut self, base: &Ty, name: &str, span: Span) {
        let found = if let Ty::Named { path, .. } = base {
            let tname = path.last().map(String::as_str).unwrap_or("");
            self.index
                .funcs
                .iter()
                .find(|func| {
                    func.path.len() >= 2
                        && func.path[func.path.len() - 2] == tname
                        && func.path.last().map(String::as_str) == Some(name)
                })
                .map(|func| func.fact)
        } else {
            None
        };
        if let Some(fact) = found {
            self.note_use(span, fact, &Ty::Unit, None);
            return;
        }
        self.note_builtin(name, span);
    }

    pub(super) fn note_builtin(&mut self, name: &str, span: Span) {
        let fact = if let Some(id) = self.builtins.get(name).copied() {
            id
        } else {
            let hover = builtin_hover(name);
            let hover = if hover.is_empty() {
                name.to_string()
            } else {
                hover.to_string()
            };
            let id = push_fact(
                &mut self.facts,
                name,
                "",
                Span { line: 0, col: 0 },
                "",
                None,
                F_BUILTIN,
                hover,
                "",
                false,
            );
            self.builtins.insert(name.to_string(), id);
            id
        };
        self.note_use(span, fact, &Ty::Unit, None);
    }

    pub(super) fn note_field(&mut self, base: &Ty, name: &str, span: Span, ty: &Ty) {
        let Ty::Named { path, .. } = base else {
            return;
        };
        let owner = path.join("::");
        let fact = self
            .facts
            .iter()
            .position(|f| f.is_def && f.kind == F_FIELD && f.name == name && f.owner == owner);
        if let Some(id) = fact {
            self.note_use(span, id as u32, ty, None);
        }
    }

    pub(super) fn err(&mut self, span: Span, code: &'static str, message: String) {
        self.err_fix(span, code, message, None);
    }

    /// Records a diagnostic, deduplicating identical `(line, col, code)` errors from cascading checks.
    pub(super) fn err_fix(
        &mut self,
        span: Span,
        code: &'static str,
        message: String,
        fix: Option<String>,
    ) {
        if self
            .errors
            .iter()
            .any(|e| e.line == span.line && e.col == span.col && e.code == code)
        {
            return;
        }
        self.errors.push(Diag {
            code,
            line: span.line,
            col: span.col,
            message,
            fix,
            file: self.file.clone(),
        });
    }
}
