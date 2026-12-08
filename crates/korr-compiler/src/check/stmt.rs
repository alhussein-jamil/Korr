//! Block, statement, pattern, and match exhaustiveness checking.

use crate::ast::*;

use super::index::ConstRef;
use super::ty::{apply, is_const_primitive, named_arg, subst_map, ty_of, union_variant_name, Ty};
use super::{Ck, Need};

/// Lowers a parsed AST `Type` into an internal `Ty`, binding any in-scope generic names.
fn pat_is_catchall(pat: &Pat) -> bool {
    match pat {
        Pat::Wild | Pat::Bind(_, _) => true,
        Pat::Or(ps) => ps.iter().any(pat_is_catchall),
        Pat::Tuple(ps, _) => ps.iter().all(pat_is_catchall),
        Pat::Struct { fields, .. } => fields
            .iter()
            .all(|(_, sub)| sub.as_ref().is_none_or(pat_is_catchall)),
        Pat::Lit(_) | Pat::Variant { .. } | Pat::Range { .. } => false,
    }
}

fn collect_covered_variants(pat: &Pat, out: &mut std::collections::HashSet<String>) {
    match pat {
        Pat::Variant { name, fields, .. } if fields.iter().all(pat_is_catchall) => {
            out.insert(name.clone());
        }
        Pat::Or(ps) => {
            for p in ps {
                collect_covered_variants(p, out);
            }
        }
        _ => {}
    }
}

fn collect_covered_bools(pat: &Pat, has_true: &mut bool, has_false: &mut bool) {
    match pat {
        Pat::Lit(e) => match e.kind {
            ExprKind::Bool(true) => *has_true = true,
            ExprKind::Bool(false) => *has_false = true,
            _ => {}
        },
        Pat::Or(ps) => {
            for p in ps {
                collect_covered_bools(p, has_true, has_false);
            }
        }
        _ => {}
    }
}

impl Ck<'_> {
    // ============================================================================
    //  BLOCKS & STATEMENTS — control flow, bindings, assignments, and select
    // ============================================================================

    /// Loans are statement-scoped in Korr, so each statement starts with a clean slate.
    pub(super) fn check_block(&mut self, b: &Block, expected: &Ty) -> Ty {
        if b.stmts.is_empty() {
            return Ty::Unit;
        }
        let last = b.stmts.len() - 1;
        let mut ty = Ty::Unit;
        for (i, stmt) in b.stmts.iter().enumerate() {
            self.loans_r.clear();
            self.loans_w.clear();
            if i == last && *expected != Ty::Unit {
                ty = self.check_stmt(stmt, expected);
            } else {
                let t = self.check_stmt(stmt, &Ty::Unit);
                self.drop_value(stmt, &t);
                if i == last {
                    ty = if t == Ty::Never { t } else { Ty::Unit };
                }
            }
        }
        ty
    }

    /// A statement value that is not used: allowed unless it is a Result.
    fn drop_value(&mut self, stmt: &Stmt, t: &Ty) {
        if matches!(t, Ty::Unit | Ty::Never) {
            return;
        }
        if matches!(t, Ty::Result(..)) {
            let fix = if matches!(self.ret, Ty::Result(..)) {
                Some("?".into())
            } else {
                None
            };
            self.err_fix(
                stmt.span,
                "E_TYPE",
                format!("unused {}; use ? or match", t.korr()),
                fix,
            );
        } else if let StmtKind::Expr(e) = &stmt.kind {
            self.dropped.insert(e.id);
        } else {
            self.err(
                stmt.span,
                "E_TYPE",
                format!("expected unit, found {}", t.korr()),
            );
        }
    }

    /// Checks a statement; `expected` is the block's expected tail type when this is the last stmt.
    pub(super) fn check_stmt(&mut self, s: &Stmt, expected: &Ty) -> Ty {
        self.mark(s.span);
        match &s.kind {
            StmtKind::Let {
                mutable,
                pat,
                mode,
                ty,
                init,
            } => {
                if matches!(mode, Some(Mode::R | Mode::W)) {
                    self.err(s.span, "E_MODE", "cannot store a borrow".into());
                }
                let want = ty.as_ref().map(|t| ty_of(t, &self.generics));
                if let Some(w) = &want {
                    self.validate_ty(w, s.span);
                }
                let got = self.check_expr(init, want.as_ref(), Need::Own);
                let final_ty = match want {
                    Some(Ty::Dyn(tr)) => {
                        self.coerce_dyn(init, &got, &tr, init.span, Need::Own);
                        Ty::Dyn(tr)
                    }
                    Some(w) => {
                        self.unify(&w, &got, init.span, "let");
                        w
                    }
                    None => got,
                };
                self.bind_pat_mut(pat, &final_ty, *mutable);
                Ty::Unit
            }
            StmtKind::Const {
                name,
                ty,
                expr,
                name_span,
            } => {
                let want = ty.as_ref().map(|t| ty_of(t, &self.generics));
                let got = self.check_expr(expr, want.as_ref(), Need::Own);
                if let Some(w) = &want {
                    self.unify(w, &got, expr.span, "const");
                }
                let final_ty = want.unwrap_or(got);
                let is_fn = !(is_const_primitive(&final_ty) && self.is_rust_const_expr(expr));
                if is_fn {
                    self.const_is_fn.insert(expr.id);
                }
                self.bind_const_local(
                    name,
                    final_ty,
                    *name_span,
                    ConstRef {
                        is_fn,
                        local_id: Some(expr.id),
                    },
                );
                Ty::Unit
            }
            StmtKind::Defer(expr) => {
                self.check_expr(expr, None, Need::Own);
                Ty::Unit
            }
            StmtKind::Return(e) => {
                let want = self.ret.clone();
                let ty = self.check_expr(e, Some(&want), Need::Own);
                if let Ty::Dyn(tr) = &want {
                    self.coerce_dyn(e, &ty, tr, e.span, Need::Own);
                } else {
                    self.unify(&want, &ty, e.span, "return");
                }
                Ty::Never
            }
            StmtKind::While { cond, body } => {
                let lets = matches!(cond.kind, ExprKind::Let { .. });
                if lets {
                    self.push_scope();
                }
                let c = self.check_expr(cond, Some(&Ty::Bool), Need::Read);
                self.unify(&Ty::Bool, &c, cond.span, "while");
                self.loans_r.clear();
                self.loans_w.clear();
                self.loop_depth += 1;
                self.check_block(body, &Ty::Unit);
                self.loop_depth -= 1;
                if lets {
                    self.pop_scope();
                }
                Ty::Unit
            }
            StmtKind::Loop { body } => {
                self.loans_r.clear();
                self.loans_w.clear();
                self.loop_depth += 1;
                self.check_block(body, &Ty::Unit);
                self.loop_depth -= 1;
                Ty::Unit
            }
            StmtKind::Unsafe { body } => {
                self.unsafe_depth += 1;
                let t = self.check_block(body, expected);
                self.unsafe_depth -= 1;
                t
            }
            StmtKind::For {
                name,
                at,
                start,
                end,
                parallel,
                body,
                ..
            } => {
                if let Some(Some(threads)) = parallel {
                    let tt = self.check_expr(threads, Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &tt, threads.span, "@parallel");
                }
                let a = self.check_expr(start, Some(&Ty::Int), Need::Read);
                let b = self.check_expr(end, Some(&Ty::Int), Need::Read);
                self.unify(&Ty::Int, &a, start.span, "for");
                self.unify(&Ty::Int, &b, end.span, "for");
                self.push_scope();
                self.bind_local(name, Ty::Int, Mode::Own, false, *at);
                self.loans_r.clear();
                self.loans_w.clear();
                self.loop_depth += 1;
                self.check_block(body, &Ty::Unit);
                self.loop_depth -= 1;
                self.pop_scope();
                Ty::Unit
            }
            StmtKind::ForIn { pat, iter, body } => {
                let iter_ty = self.check_expr(iter, None, Need::Own);
                let elem = match iter_ty {
                    Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) => *t,
                    other => {
                        self.err(
                            iter.span,
                            "E_TYPE",
                            format!("cannot iterate {}", other.korr()),
                        );
                        Ty::Unit
                    }
                };
                self.push_scope();
                self.bind_pat(pat, &elem);
                self.loop_depth += 1;
                self.check_block(body, &Ty::Unit);
                self.loop_depth -= 1;
                self.pop_scope();
                Ty::Unit
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.err(s.span, "E_TYPE", "loop control outside a loop".into());
                }
                Ty::Never
            }
            StmtKind::If { cond, then, els } => {
                let lets = matches!(cond.kind, ExprKind::Let { .. });
                if lets {
                    self.push_scope();
                }
                let c = self.check_expr(cond, Some(&Ty::Bool), Need::Read);
                self.unify(&Ty::Bool, &c, cond.span, "if");
                self.loans_r.clear();
                self.loans_w.clear();
                let ty = match els {
                    None => {
                        self.check_block(then, &Ty::Unit);
                        Ty::Unit
                    }
                    Some(Else::Block(b)) => {
                        // Snapshot moved locals before `then` so `else` sees the pre-branch state,
                        // then conservatively union whatever either arm moved.
                        let before = self.moved_set();
                        let a = self.check_block(then, expected);
                        let moved_a = self.moved_set();
                        self.set_moved(&before);
                        self.loans_r.clear();
                        self.loans_w.clear();
                        let bty = self.check_block(b, expected);
                        self.union_moved(&moved_a);
                        self.merge_branch(expected, &a, &bty, s.span)
                    }
                    Some(Else::If(inner)) => {
                        // Snapshot moved locals before `then` so `else` sees the pre-branch state,
                        // then conservatively union whatever either arm moved.
                        let before = self.moved_set();
                        let a = self.check_block(then, expected);
                        let moved_a = self.moved_set();
                        self.set_moved(&before);
                        self.loans_r.clear();
                        self.loans_w.clear();
                        let bty = self.check_stmt(inner, expected);
                        self.union_moved(&moved_a);
                        self.merge_branch(expected, &a, &bty, s.span)
                    }
                };
                if lets {
                    self.pop_scope();
                }
                ty
            }
            StmtKind::Assign { place, op, expr } => {
                let hint = if *op == AssignOp::Eq {
                    self.assign_place_hint(place)
                } else {
                    match self.assign_place_hint(place) {
                        Some(Ty::Array(elem, n)) => {
                            if matches!(
                                expr.kind,
                                ExprKind::List(_)
                                    | ExprKind::Repeat { .. }
                                    | ExprKind::Binary { .. }
                            ) {
                                Some(Ty::Array(elem, n))
                            } else if elem.integer() {
                                Some(*elem)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                };
                let rhs = self.check_expr(expr, hint.as_ref(), Need::Read);
                self.loans_r.clear();
                self.loans_w.clear();
                // Reassigning a whole local revives it if it had been moved earlier.
                if *op == AssignOp::Eq {
                    if let ExprKind::Path(p) = &place.kind {
                        if p.segs.len() == 1 {
                            if let Some(loc) = self.lookup_local_mut(&p.segs[0].name) {
                                loc.moved = false;
                            }
                        }
                    }
                }
                let lhs = self.check_place_write(place);
                self.exprs.insert(place.id, lhs.clone());
                // Reassigning a whole local revives it if it had been moved earlier.
                if *op == AssignOp::Eq {
                    if let Ty::Dyn(tr) = &lhs {
                        self.coerce_dyn(expr, &rhs, tr, expr.span, Need::Own);
                    } else {
                        self.unify(&lhs, &rhs, expr.span, "assignment");
                    }
                } else if *op == AssignOp::Add && lhs == Ty::String {
                    self.unify(&Ty::String, &rhs, expr.span, "assignment");
                } else if lhs.numeric() && lhs == rhs {
                } else if let Ty::Array(elem, _) = &lhs {
                    if matches!(
                        op,
                        AssignOp::Add | AssignOp::Sub | AssignOp::Mul | AssignOp::Div
                    ) && elem.numeric()
                        && (rhs == lhs || rhs == **elem)
                    {
                    } else {
                        self.err(
                            expr.span,
                            "E_TYPE",
                            format!("cannot apply assignment to {}", lhs.korr()),
                        );
                    }
                } else {
                    self.err(
                        expr.span,
                        "E_TYPE",
                        format!("cannot apply assignment to {}", lhs.korr()),
                    );
                }
                Ty::Unit
            }
            StmtKind::Select { arms } => {
                let before = self.moved_set();
                let mut union: Vec<(usize, String)> = Vec::new();
                for arm in arms {
                    self.mark(arm.span);
                    self.set_moved(&before);
                    self.loans_r.clear();
                    self.loans_w.clear();
                    self.push_scope();
                    match &arm.kind {
                        SelectArmKind::Recv { ident, at, channel } => {
                            let ch_ty = self.check_expr(channel, None, Need::R);
                            let elem_ty = match named_arg(&ch_ty, "Receiver") {
                                Some(t) => t,
                                None => {
                                    self.err(
                                        channel.span,
                                        "E_TYPE",
                                        format!("expected Receiver, found {}", ch_ty.korr()),
                                    );
                                    Ty::Unit
                                }
                            };
                            self.bind_local(ident, elem_ty, Mode::Own, false, *at);
                        }
                        SelectArmKind::Timeout(ms) => {
                            let t = self.check_expr(ms, Some(&Ty::Int), Need::Read);
                            self.unify(&Ty::Int, &t, ms.span, "timeout");
                        }
                    }
                    self.check_block(&arm.body, &Ty::Unit);
                    self.pop_scope();
                    union.extend(self.moved_set());
                }
                self.set_moved(&union);
                Ty::Unit
            }
            StmtKind::Expr(e) => {
                let t = self.check_expr(e, Some(expected), Need::Own);
                if let Ty::Dyn(tr) = expected {
                    self.coerce_dyn(e, &t, tr, e.span, Need::Own);
                    expected.clone()
                } else {
                    t
                }
            }
        }
    }

    /// Joins the types of two `if`/`else` arms, letting `Never` yield to the other side.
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
                self.err(
                    span,
                    "E_TYPE",
                    format!("expected {}, found {}", expected.korr(), a.korr()),
                );
            }
            if b != expected {
                self.err(
                    span,
                    "E_TYPE",
                    format!("expected {}, found {}", expected.korr(), b.korr()),
                );
            }
            return expected.clone();
        }
        self.err(
            span,
            "E_TYPE",
            format!("expected {}, found {}", a.korr(), b.korr()),
        );
        a.clone()
    }

    /// Checks a `match`, preserving `Mode::R` bindings when matching on a borrowed local.
    pub(super) fn check_match(&mut self, expr: &Expr, arms: &[Arm], expected: Option<&Ty>) -> Ty {
        let borrowed = match &expr.kind {
            ExprKind::Path(p) if p.segs.len() == 1 => self
                .lookup_local(&p.segs[0].name)
                .is_some_and(|l| l.mode == Mode::R),
            _ => false,
        };
        let scrut = self.check_expr(expr, None, if borrowed { Need::R } else { Need::Own });
        let bind_mode = if borrowed { Mode::R } else { Mode::Own };
        let mut out: Option<Ty> = None;
        let before = self.moved_set();
        let mut union: Vec<(usize, String)> = Vec::new();
        for arm in arms {
            self.set_moved(&before);
            self.push_scope();
            self.bind_pat_mode(&arm.pat, &scrut, false, bind_mode);
            if let Some(guard) = &arm.guard {
                let g = self.check_expr(guard, Some(&Ty::Bool), Need::Read);
                self.unify(&Ty::Bool, &g, guard.span, "guard");
            }
            let t = if let Some(block) = &arm.block {
                self.check_block(block, expected.unwrap_or(&Ty::Unit))
            } else {
                self.check_expr(&arm.expr, expected, Need::Own)
            };
            self.pop_scope();
            union.extend(self.moved_set());
            out = Some(match out {
                None => t,
                Some(prev) if prev == t || t == Ty::Never => prev,
                Some(Ty::Never) => t,
                Some(prev) => {
                    self.err(
                        arm.span,
                        "E_TYPE",
                        format!("expected {}, found {}", prev.korr(), t.korr()),
                    );
                    prev
                }
            });
        }
        self.set_moved(&union);
        self.check_match_exhaustiveness(&scrut, arms, expr.span);
        out.unwrap_or(Ty::Unit)
    }

    fn check_match_exhaustiveness(&mut self, scrut: &Ty, arms: &[Arm], span: Span) {
        if arms
            .iter()
            .any(|a| a.guard.is_none() && pat_is_catchall(&a.pat))
        {
            return;
        }
        if *scrut == Ty::Bool {
            let (mut has_true, mut has_false) = (false, false);
            for arm in arms {
                if arm.guard.is_none() {
                    collect_covered_bools(&arm.pat, &mut has_true, &mut has_false);
                }
            }
            let mut missing = Vec::new();
            if !has_true {
                missing.push("true");
            }
            if !has_false {
                missing.push("false");
            }
            if !missing.is_empty() {
                self.err(
                    span,
                    "E_TYPE",
                    format!("non-exhaustive match: missing {}", missing.join(", ")),
                );
            }
            return;
        }
        if let Ty::Named { path, .. } = scrut {
            if let Some(en) = self
                .index
                .enums
                .iter()
                .find(|e| &e.path == path || e.path.last() == path.last())
                .cloned()
            {
                let mut covered = std::collections::HashSet::new();
                for arm in arms {
                    if arm.guard.is_none() {
                        collect_covered_variants(&arm.pat, &mut covered);
                    }
                }
                let missing: Vec<&str> = en
                    .variants
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .filter(|n| !covered.contains(*n))
                    .collect();
                if !missing.is_empty() {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("non-exhaustive match: missing {}", missing.join(", ")),
                    );
                }
            }
        }
    }

    pub(super) fn bind_pat(&mut self, pat: &Pat, ty: &Ty) {
        self.bind_pat_mode(pat, ty, false, Mode::Own);
    }

    pub(super) fn bind_pat_mut(&mut self, pat: &Pat, ty: &Ty, mutbl: bool) {
        self.bind_pat_mode(pat, ty, mutbl, Mode::Own);
    }

    fn bind_pat_mode(&mut self, pat: &Pat, ty: &Ty, mutbl: bool, mode: Mode) {
        let cur_span = Span {
            line: self.last_line,
            col: self.last_col,
        };
        match pat {
            Pat::Wild | Pat::Lit(_) => {}
            Pat::Range { .. } => {
                if !ty.integer() && *ty != Ty::Infer && *ty != Ty::Never {
                    self.err(
                        cur_span,
                        "E_TYPE",
                        format!("range pattern requires integer type, found {}", ty.korr()),
                    );
                }
            }
            Pat::Or(pats) => {
                for p in pats {
                    self.bind_pat_mode(p, ty, mutbl, mode);
                }
            }
            Pat::Bind(name, span) => {
                let effective = if mode == Mode::R && !self.index.is_copy(ty) {
                    Mode::R
                } else {
                    Mode::Own
                };
                self.bind_local(name, ty.clone(), effective, mutbl, *span);
            }
            Pat::Variant { name, fields, span } => {
                let payloads = self.variant_fields(ty, name, *span);
                for (p, fty) in fields.iter().zip(payloads.iter()) {
                    self.bind_pat_mode(p, fty, mutbl, mode);
                }
            }
            Pat::Struct { path, fields, rest } => {
                let Ty::Named {
                    path: ty_path,
                    args,
                } = ty
                else {
                    self.err(
                        cur_span,
                        "E_TYPE",
                        format!("expected a struct, found {}", ty.korr()),
                    );
                    return;
                };
                let Some(st) = self
                    .index
                    .structs
                    .iter()
                    .find(|s| &s.path == ty_path || s.path.last() == ty_path.last())
                    .cloned()
                else {
                    self.err(
                        cur_span,
                        "E_TYPE",
                        format!("expected a struct, found {}", ty.korr()),
                    );
                    return;
                };
                if !(st.path.ends_with(path) || st.path.last() == path.last()) {
                    self.err(
                        cur_span,
                        "E_TYPE",
                        format!("expected {}, found {}", ty.korr(), path.join("::")),
                    );
                    return;
                }
                let map = subst_map(&st.generics, args);
                for (fname, sub) in fields {
                    let Some((_, fty)) = st.fields.iter().find(|(n, _)| n == fname) else {
                        self.err(
                            cur_span,
                            "E_TYPE",
                            format!("no field {fname} on {}", ty.korr()),
                        );
                        continue;
                    };
                    let fty = apply(fty, &map);
                    match sub {
                        None => {
                            let effective = if mode == Mode::R && !self.index.is_copy(&fty) {
                                Mode::R
                            } else {
                                Mode::Own
                            };
                            self.bind_local(fname, fty, effective, mutbl, cur_span);
                        }
                        Some(p) => self.bind_pat_mode(p, &fty, mutbl, mode),
                    }
                }
                if !*rest {
                    for (fname, _) in &st.fields {
                        if !fields.iter().any(|(n, _)| n == fname) {
                            self.err(cur_span, "E_TYPE", format!("pattern missing field {fname}"));
                        }
                    }
                }
            }
            Pat::Tuple(xs, span) => match ty {
                Ty::Tuple(ts) if ts.len() == xs.len() => {
                    for (p, t) in xs.iter().zip(ts.iter()) {
                        self.bind_pat_mode(p, t, mutbl, mode);
                    }
                }
                other => self.err(
                    *span,
                    "E_TYPE",
                    format!("expected a tuple, found {}", other.korr()),
                ),
            },
        }
    }

    pub(super) fn refine_local(&mut self, expr: &Expr, new_ty: Ty) {
        if let ExprKind::Path(p) = &expr.kind {
            if p.segs.len() == 1 {
                if let Some(loc) = self.lookup_local_mut(&p.segs[0].name) {
                    loc.ty = new_ty.clone();
                }
            }
        }
        self.exprs.insert(expr.id, new_ty);
    }

    fn variant_fields(&mut self, ty: &Ty, name: &str, span: Span) -> Vec<Ty> {
        match ty {
            Ty::Result(ok, err) if name == "Ok" => vec![(**ok).clone()],
            Ty::Result(_, err) if name == "Err" => vec![(**err).clone()],
            Ty::Union(members) => {
                if let Some(m) = members
                    .iter()
                    .find(|m| union_variant_name(m) == name || m.korr() == name)
                {
                    vec![m.clone()]
                } else {
                    self.err(span, "E_TYPE", format!("no variant {name}"));
                    vec![]
                }
            }
            Ty::Named { path, args } => {
                if let Some(en) = self
                    .index
                    .enums
                    .iter()
                    .find(|e| &e.path == path || e.path.last() == path.last())
                {
                    if let Some(var) = en.variants.iter().find(|v| v.0 == name) {
                        let map = subst_map(&en.generics, args);
                        return var.1.iter().map(|t| apply(t, &map)).collect();
                    }
                }
                self.err(span, "E_TYPE", format!("no variant {name}"));
                vec![]
            }
            Ty::Byte | Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong => vec![],
            _ => {
                self.err(span, "E_TYPE", format!("cannot match {}", ty.korr()));
                vec![]
            }
        }
    }
}
