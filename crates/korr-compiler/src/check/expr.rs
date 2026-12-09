//! Expression, operator, call, closure, struct literal, and place checking.

use std::collections::HashMap;

use crate::ast::*;

use super::index::FuncInfo;
use super::resolve::{lookup_any, nearest_in, Found};
use super::ty::{
    apply, bare_none, bind_subst, coerce_lit, lit_fits, named1, subst_map, union_lift, Ty,
};
use super::{Ck, Need};

pub(super) fn const_int(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => const_int(expr).map(|n| -n),
        _ => None,
    }
}

impl Ck<'_> {
    // ============================================================================
    //  EXPRESSIONS, OPERATORS & PATHS — literals, ? propagation, binops, and names
    // ============================================================================

    /// Checks an expression and records its resolved `Ty` in `self.exprs` for codegen.
    pub(super) fn check_expr(&mut self, e: &Expr, expected: Option<&Ty>, need: Need) -> Ty {
        self.mark(e.span);
        let ty = self.check_expr_inner(e, expected, need);
        self.exprs.insert(e.id, ty.clone());
        ty
    }

    fn check_expr_inner(&mut self, e: &Expr, expected: Option<&Ty>, need: Need) -> Ty {
        match &e.kind {
            ExprKind::Int(n) => {
                let ty = coerce_lit(expected);
                if !lit_fits(*n, &ty) {
                    self.err(
                        e.span,
                        "E_TYPE",
                        format!("integer literal {n} does not fit {}", ty.korr()),
                    );
                }
                ty
            }
            ExprKind::Float(_) => Ty::Float,
            ExprKind::Str(_) => Ty::String,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Interp(parts) => {
                for part in parts {
                    if let InterpPart::Hole(h) = part {
                        let t = self.check_expr(h, None, Need::R);
                        if !self.is_displayable(&t) {
                            self.err(h.span, "E_TYPE", format!("cannot interpolate {}", t.korr()));
                        } else {
                            self.mark_display_ty(&t);
                        }
                    }
                }
                Ty::String
            }
            ExprKind::Path(path) => {
                let ty = self.check_path(path, expected, need, e.span, e.id);
                if path.segs.len() == 1 {
                    if let Some(loc) = self.lookup_local(&path.segs[0].name) {
                        self.place_mode.insert(e.id, loc.mode);
                    }
                }
                ty
            }
            ExprKind::Unary { op, expr } => {
                let t = self.check_expr(expr, None, Need::Read);
                match op {
                    UnOp::Neg => {
                        if let Some(Ty::Byte) = expected {
                            if let Some(n) = const_int(e) {
                                self.err(
                                    e.span,
                                    "E_TYPE",
                                    format!("integer literal {n} does not fit byte"),
                                );
                                return Ty::Byte;
                            }
                        }
                        if !t.numeric() {
                            self.err(
                                expr.span,
                                "E_TYPE",
                                format!("expected number, found {}", t.korr()),
                            );
                        }
                        t
                    }
                    UnOp::Not => {
                        self.unify(&Ty::Bool, &t, expr.span, "not");
                        Ty::Bool
                    }
                }
            }
            ExprKind::Binary { op, left, right } => self.check_bin(*op, left, right, expected),
            ExprKind::Call {
                callee,
                args,
                arg_names,
            } => self.check_call(callee, args, arg_names, expected, e.span, e.id),
            ExprKind::Field { expr, name, at } => {
                let base = self.check_expr(expr, None, Need::R);
                let ty = self.field_ty(&base, name, *at);
                self.note_field(&base, name, *at, &ty);
                ty
            }
            ExprKind::Index { expr, index } => self.check_index(expr, index, Need::R, e.span),
            ExprKind::Cast { expr, ty } => {
                let from = self.check_expr(expr, None, Need::Read);
                let to = self.index.scoped_ty(ty, &self.generics, &self.mod_path);
                self.validate_ty(&to, e.span);
                let ptr_cast = matches!(
                    (&from, &to),
                    (Ty::Ptr { .. }, Ty::Ptr { .. })
                        | (Ty::Ptr { .. }, Ty::Ulong | Ty::Long)
                        | (Ty::Ulong | Ty::Long | Ty::Int, Ty::Ptr { .. })
                );
                if (!from.numeric() || !to.numeric()) && !ptr_cast {
                    self.err(
                        e.span,
                        "E_TYPE",
                        format!("cannot cast {} to {}", from.korr(), to.korr()),
                    );
                }
                to
            }
            ExprKind::Range { start, end, .. } => {
                let a = self.check_expr(start, Some(&Ty::Int), Need::Read);
                let b = self.check_expr(end, Some(&Ty::Int), Need::Read);
                self.unify(&Ty::Int, &a, start.span, "range");
                self.unify(&Ty::Int, &b, end.span, "range");
                Ty::Iter(Box::new(Ty::Int))
            }
            ExprKind::Tuple(xs) => {
                let mut tys = Vec::new();
                let hints = match expected {
                    Some(Ty::Tuple(want)) if want.len() == xs.len() => Some(want.clone()),
                    _ => None,
                };
                for (i, x) in xs.iter().enumerate() {
                    let hint = hints.as_ref().map(|w| w[i].clone());
                    tys.push(self.check_expr(x, hint.as_ref(), Need::Own));
                }
                Ty::Tuple(tys)
            }
            ExprKind::Map(entries) => self.check_map_lit(entries, expected, e.span),
            ExprKind::Coalesce { left, right } => self.check_coalesce(left, right, e.span),
            ExprKind::Closure {
                movable,
                params,
                body,
            } => self.check_closure(*movable, params, body, expected),
            ExprKind::Try(inner) => {
                // `?` supports three error conversions: exact match, Debug->String (`try_coerce`),
                // or widening into a union error type (`try_union_lift`).
                let t = self.check_expr(inner, None, Need::Own);
                match t {
                    Ty::Result(ok, err) => {
                        match &self.ret.clone() {
                            Ty::Result(_, want) if *want == err => {}
                            Ty::Result(_, want) if **want == Ty::String => {
                                self.try_coerce.insert(e.id);
                                self.mark_debug_ty(&err);
                            }
                            Ty::Result(_, want) => {
                                if let Ty::Union(members) = want.as_ref() {
                                    if let Some(lift) = union_lift(&err, members) {
                                        self.try_union_lift.insert(e.id, lift);
                                    } else {
                                        self.err(
                                            e.span,
                                            "E_TYPE",
                                            format!("? in function returning {}", self.ret.korr()),
                                        );
                                    }
                                } else {
                                    self.err(
                                        e.span,
                                        "E_TYPE",
                                        format!("? in function returning {}", self.ret.korr()),
                                    );
                                }
                            }
                            _ => self.err(
                                e.span,
                                "E_TYPE",
                                format!("? in function returning {}", self.ret.korr()),
                            ),
                        }
                        *ok
                    }
                    other => {
                        self.err(
                            e.span,
                            "E_TYPE",
                            format!("expected result, found {}", other.korr()),
                        );
                        Ty::Unit
                    }
                }
            }
            ExprKind::Struct { path, fields, base } => {
                self.check_struct(path, fields, base.as_deref(), expected, e.span)
            }
            ExprKind::Match { expr, arms } => self.check_match(expr, arms, expected),
            ExprKind::If(s) => self.check_stmt(s, expected.unwrap_or(&Ty::Unit)),
            ExprKind::Let { pat, expr } => {
                let scrut = self.check_expr(expr, None, Need::Own);
                self.bind_pat(pat, &scrut);
                Ty::Bool
            }
            ExprKind::Repeat { value, count } => {
                if let Some(Ty::Array(elem_ty, n)) = expected {
                    let t = self.check_expr(value, Some(elem_ty), Need::Own);
                    self.unify(elem_ty, &t, value.span, "array");
                    let c = self.check_expr(count, Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &c, count.span, "repeat");
                    match const_int(count) {
                        Some(cnt) if cnt >= 0 && cnt as usize == *n => {}
                        Some(cnt) => self.err(
                            count.span,
                            "E_TYPE",
                            format!("expected array length {n}, found {cnt}"),
                        ),
                        None => self.err(
                            count.span,
                            "E_TYPE",
                            "fixed-size array length must be constant".into(),
                        ),
                    }
                    return Ty::Array(elem_ty.clone(), *n);
                }
                let want = match expected {
                    Some(Ty::Vec(t)) => Some((**t).clone()),
                    _ => None,
                };
                let t = self.check_expr(value, want.as_ref(), Need::Own);
                let n = self.check_expr(count, Some(&Ty::Int), Need::Read);
                self.unify(&Ty::Int, &n, count.span, "repeat");
                Ty::Vec(Box::new(t))
            }
            ExprKind::List(items) => {
                if let Some(Ty::Array(elem_ty, n)) = expected {
                    for it in items {
                        let t = self.check_expr(it, Some(elem_ty), Need::Own);
                        self.unify(elem_ty, &t, it.span, "array");
                    }
                    if items.len() != *n {
                        self.err(
                            e.span,
                            "E_TYPE",
                            format!("expected array of length {n}, found {}", items.len()),
                        );
                    }
                    return Ty::Array(elem_ty.clone(), *n);
                }
                let want = match expected {
                    Some(Ty::Vec(t)) => Some((**t).clone()),
                    _ => None,
                };
                let mut elem = want.filter(|ty| *ty != Ty::Infer);
                for it in items {
                    let t = self.check_expr(it, elem.as_ref(), Need::Own);
                    match &elem {
                        None => elem = Some(t),
                        Some(Ty::Dyn(tr)) => self.coerce_dyn(it, &t, tr, it.span, Need::Own),
                        Some(want) => self.unify(want, &t, it.span, "list"),
                    }
                }
                Ty::Vec(Box::new(elem.unwrap_or(Ty::Infer)))
            }
            ExprKind::ListComp {
                expr,
                pat,
                iter,
                cond,
            } => {
                let elem_hint = match expected {
                    Some(Ty::Vec(t)) => Some((**t).clone()),
                    _ => None,
                };
                let iter_ty = self.check_expr(iter, None, Need::R);
                let item_ty = match &iter_ty {
                    Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) => (**t).clone(),
                    other => {
                        self.err(
                            iter.span,
                            "E_TYPE",
                            format!("cannot iterate {}", other.korr()),
                        );
                        Ty::Unit
                    }
                };
                if matches!(iter_ty, Ty::Vec(_) | Ty::Array(_, _)) && !self.index.is_copy(&item_ty)
                {
                    self.mark_clone_ty(&item_ty);
                }
                self.push_scope();
                self.bind_pat(pat, &item_ty);
                self.loans_r.clear();
                self.loans_w.clear();
                if let Some(c) = cond {
                    let ct = self.check_expr(c, Some(&Ty::Bool), Need::Read);
                    self.unify(&Ty::Bool, &ct, c.span, "comprehension condition");
                    self.loans_r.clear();
                    self.loans_w.clear();
                }
                let elem_ty = self.check_expr(expr, elem_hint.as_ref(), Need::Own);
                self.pop_scope();
                Ty::Vec(Box::new(elem_ty))
            }
        }
    }

    fn array_bin_hint(expr: &Expr, ty: Option<&Ty>) -> Option<Ty> {
        let Ty::Array(elem, _) = ty? else {
            return None;
        };
        if matches!(
            expr.kind,
            ExprKind::List(_) | ExprKind::Repeat { .. } | ExprKind::Binary { .. }
        ) {
            ty.cloned()
        } else if elem.integer() {
            Some((**elem).clone())
        } else {
            None
        }
    }

    fn check_array_bin(&mut self, a: &Ty, b: &Ty, left_span: Span, right_span: Span) -> Ty {
        match (a, b) {
            (Ty::Array(ta, na), Ty::Array(tb, nb)) => {
                if !ta.numeric() {
                    self.err(
                        left_span,
                        "E_TYPE",
                        format!("expected numeric array, found {}", a.korr()),
                    );
                }
                if ta != tb || na != nb {
                    self.err(
                        right_span,
                        "E_TYPE",
                        format!("expected {}, found {}", a.korr(), b.korr()),
                    );
                }
                Ty::Array(ta.clone(), *na)
            }
            (Ty::Array(ta, na), _) => {
                if !ta.numeric() {
                    self.err(
                        left_span,
                        "E_TYPE",
                        format!("expected numeric array, found {}", a.korr()),
                    );
                }
                if ta.as_ref() != b && *b != Ty::Never {
                    self.err(
                        right_span,
                        "E_TYPE",
                        format!("expected {} or {}, found {}", a.korr(), ta.korr(), b.korr()),
                    );
                }
                Ty::Array(ta.clone(), *na)
            }
            (_, Ty::Array(tb, nb)) => {
                if !tb.numeric() {
                    self.err(
                        right_span,
                        "E_TYPE",
                        format!("expected numeric array, found {}", b.korr()),
                    );
                }
                if a != tb.as_ref() && *a != Ty::Never {
                    self.err(
                        left_span,
                        "E_TYPE",
                        format!("expected {} or {}, found {}", b.korr(), tb.korr(), a.korr()),
                    );
                }
                Ty::Array(tb.clone(), *nb)
            }
            _ => unreachable!(),
        }
    }

    /// Typechecks binary operators; `+` has a special String+int concatenation rule.
    fn check_bin(&mut self, op: BinOp, left: &Expr, right: &Expr, expected: Option<&Ty>) -> Ty {
        let is_arith = matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div);
        let left_hint = if is_arith {
            Self::array_bin_hint(left, expected)
        } else {
            None
        };
        if op == BinOp::Add {
            let a = self.check_expr(left, left_hint.as_ref(), Need::R);
            let right_hint = if matches!(a, Ty::Array(_, _)) {
                Self::array_bin_hint(right, Some(&a))
            } else if matches!(expected, Some(Ty::Array(elem, _)) if elem.as_ref() == &a) {
                Self::array_bin_hint(right, expected)
            } else {
                Some(a.clone())
            };
            let b = self.check_expr(right, right_hint.as_ref(), Need::R);
            if a == Ty::String || b == Ty::String {
                let ok = matches!(a, Ty::String | Ty::Int) && matches!(b, Ty::String | Ty::Int);
                if !ok {
                    self.err(
                        right.span,
                        "E_TYPE",
                        format!("cannot add {} and {}", a.korr(), b.korr()),
                    );
                }
                return Ty::String;
            }
            if matches!(a, Ty::Array(_, _)) || matches!(b, Ty::Array(_, _)) {
                return self.check_array_bin(&a, &b, left.span, right.span);
            }
            // Reuse checked operands: rechecking a left-associated addition
            // subtree doubles the work at each level (2^n for n additions).
            if !a.numeric() {
                self.err(
                    left.span,
                    "E_TYPE",
                    format!("expected number, found {}", a.korr()),
                );
            }
            if a != b {
                self.err(
                    right.span,
                    "E_TYPE",
                    format!("expected {}, found {}", a.korr(), b.korr()),
                );
            }
            return a;
        }
        let cmp = matches!(op, BinOp::Eq | BinOp::Ne);
        let need = if cmp { Need::R } else { Need::Read };
        let a = self.check_expr(left, left_hint.as_ref(), need);
        let right_hint = if is_arith && matches!(a, Ty::Array(_, _)) {
            Self::array_bin_hint(right, Some(&a))
        } else if is_arith && matches!(expected, Some(Ty::Array(elem, _)) if elem.as_ref() == &a) {
            Self::array_bin_hint(right, expected)
        } else {
            Some(a.clone())
        };
        let b = self.check_expr(right, right_hint.as_ref(), need);
        match op {
            BinOp::And | BinOp::Or => {
                self.unify(&Ty::Bool, &a, left.span, "operand");
                self.unify(&Ty::Bool, &b, right.span, "operand");
                Ty::Bool
            }
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                if a != b && b != Ty::Never {
                    self.err(
                        right.span,
                        "E_TYPE",
                        format!("expected {}, found {}", a.korr(), b.korr()),
                    );
                }
                Ty::Bool
            }
            BinOp::Shl | BinOp::Shr | BinOp::BitXor => {
                if !a.integer() {
                    self.err(
                        left.span,
                        "E_TYPE",
                        format!("expected integer, found {}", a.korr()),
                    );
                }
                if a != b && b != Ty::Never {
                    self.err(
                        right.span,
                        "E_TYPE",
                        format!("expected {}, found {}", a.korr(), b.korr()),
                    );
                }
                a
            }
            _ => {
                if is_arith && (matches!(a, Ty::Array(_, _)) || matches!(b, Ty::Array(_, _))) {
                    return self.check_array_bin(&a, &b, left.span, right.span);
                }
                if !a.numeric() {
                    self.err(
                        left.span,
                        "E_TYPE",
                        format!("expected number, found {}", a.korr()),
                    );
                }
                if a != b {
                    self.err(
                        right.span,
                        "E_TYPE",
                        format!("expected {}, found {}", a.korr(), b.korr()),
                    );
                }
                a
            }
        }
    }

    // ============================================================================
    //  CALLS, GENERICS & TRAIT BOUNDS — argument resolution, inference, ctors
    // ============================================================================

    /// Dispatches a call expression: builtins, enum ctors, collection `::new()`, closures, or fns.
    fn check_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        arg_names: &[Option<String>],
        expected: Option<&Ty>,
        span: Span,
        call_id: u32,
    ) -> Ty {
        if let ExprKind::Path(path) = &callee.kind {
            if path.segs.len() == 1 && path.segs[0].name == "assert_eq" {
                self.reject_named_args(arg_names, span);
                self.note_builtin("assert_eq", path.segs[0].span);
                if args.len() != 2 {
                    self.err(span, "E_TYPE", "assert_eq takes two arguments".into());
                } else {
                    let left = self.check_expr(&args[0], None, Need::R);
                    let right = self.check_expr(&args[1], Some(&left), Need::R);
                    self.unify(&left, &right, args[1].span, "assert_eq");
                }
                self.exprs.insert(callee.id, Ty::Unit);
                return Ty::Unit;
            }
            if path.segs.len() == 1 && path.segs[0].name == "spawn" {
                self.reject_named_args(arg_names, span);
                self.note_builtin("spawn", path.segs[0].span);
                return self.builtin_spawn(args, callee.id, span);
            }
            if path.segs.len() == 1 && path.segs[0].name == "channel" {
                self.reject_named_args(arg_names, span);
                self.note_builtin("channel", path.segs[0].span);
                return self.builtin_channel(&path.segs[0], args, expected, callee.id, span);
            }
            if path.segs.len() == 1 && path.segs[0].name == "par_map" {
                self.reject_named_args(arg_names, span);
                self.note_builtin("par_map", path.segs[0].span);
                return self.builtin_par_map(args, expected, callee.id, span);
            }
            if path.segs.len() == 1 && path.segs[0].name == "ptr_read" {
                self.reject_named_args(arg_names, span);
                self.note_builtin("ptr_read", path.segs[0].span);
                if self.unsafe_depth == 0 {
                    self.err(span, "E_MODE", "ptr_read requires an unsafe block".into());
                }
                let ret = if self.expect_args(args, 1, span, "ptr_read") {
                    let got = self.check_expr(&args[0], None, Need::Read);
                    match got {
                        Ty::Ptr { inner, .. } => *inner,
                        Ty::Never => Ty::Never,
                        other => {
                            self.err(
                                args[0].span,
                                "E_TYPE",
                                format!("ptr_read expects raw pointer, found {}", other.korr()),
                            );
                            Ty::Unit
                        }
                    }
                } else {
                    Ty::Unit
                };
                self.exprs.insert(callee.id, ret.clone());
                return ret;
            }
            if path.segs.len() == 1 && path.segs[0].name == "ptr_write" {
                self.reject_named_args(arg_names, span);
                self.note_builtin("ptr_write", path.segs[0].span);
                if self.unsafe_depth == 0 {
                    self.err(span, "E_MODE", "ptr_write requires an unsafe block".into());
                }
                if self.expect_args(args, 2, span, "ptr_write") {
                    let ptr_ty = self.check_expr(&args[0], None, Need::Read);
                    match ptr_ty {
                        Ty::Ptr {
                            mutable: true,
                            inner,
                        } => {
                            let val_ty = self.check_expr(&args[1], Some(&inner), Need::Own);
                            self.unify(&inner, &val_ty, args[1].span, "ptr_write");
                        }
                        Ty::Ptr { mutable: false, .. } => {
                            self.check_expr(&args[1], None, Need::Own);
                            self.err(
                                args[0].span,
                                "E_TYPE",
                                "ptr_write expects *mut pointer, found *const pointer".into(),
                            );
                        }
                        Ty::Never => {
                            self.check_expr(&args[1], None, Need::Own);
                        }
                        other => {
                            self.check_expr(&args[1], None, Need::Own);
                            self.err(
                                args[0].span,
                                "E_TYPE",
                                format!("ptr_write expects *mut pointer, found {}", other.korr()),
                            );
                        }
                    }
                }
                self.exprs.insert(callee.id, Ty::Unit);
                return Ty::Unit;
            }
            if path.segs.len() == 1 && path.segs[0].name == "size_of" {
                self.reject_named_args(arg_names, span);
                self.note_builtin("size_of", path.segs[0].span);
                self.expect_args(args, 0, span, "size_of");
                if path.segs[0].tys.len() != 1 {
                    self.err(
                        span,
                        "E_TYPE",
                        "size_of requires 1 type argument (e.g. size_of<int>())".into(),
                    );
                } else {
                    let target =
                        self.index
                            .scoped_ty(&path.segs[0].tys[0], &self.generics, &self.mod_path);
                    self.validate_ty(&target, span);
                }
                self.exprs.insert(callee.id, Ty::Int);
                return Ty::Int;
            }
            if path.segs.len() == 1
                && matches!(
                    path.segs[0].name.as_str(),
                    "println"
                        | "print"
                        | "arg"
                        | "read_string"
                        | "words"
                        | "to_string"
                        | "keys"
                        | "write_string"
                        | "read_line"
                        | "eprintln"
                        | "exit"
                        | "args"
                        | "env"
                        | "read_bytes"
                        | "write_bytes"
                        | "exists"
                        | "list_dir"
                        | "mkdir"
                        | "remove_file"
                        | "cwd"
                        | "time_ms"
                        | "sleep_ms"
                        | "exec"
                        | "bit_and"
                        | "bit_or"
                        | "bit_not"
                        | "json_parse"
                        | "json_stringify"
                        | "tcp_listen"
                        | "tcp_connect"
                        | "udp_bind"
                        | "walk_dir"
                        | "temp_dir"
                        | "is_dir"
                        | "is_file"
                        | "remove_dir_all"
                        | "stdin_read_all"
                        | "env_vars"
                        | "http_get"
                        | "http_post"
                        | "http_request"
                        | "path_join"
                        | "path_parent"
                        | "path_basename"
                        | "path_ext"
                        | "copy_file"
                        | "rename_file"
                        | "env_set"
                        | "sha256"
                        | "hex_encode"
                        | "base64_encode"
                        | "base64_decode"
                        | "rand_int"
                        | "now_iso"
                        | "glob_match"
                        | "regex_find"
                        | "cpu_count"
                        | "spawn_process"
                        | "http_serve"
                        | "flag_str"
                        | "flag_int"
                        | "flag_bool"
                        | "log_info"
                        | "log_warn"
                        | "log_err"
                )
            {
                self.reject_named_args(arg_names, span);
                self.note_builtin(&path.segs[0].name, path.segs[0].span);
                return self.builtin_call(&path.segs[0].name, args, callee.id, span);
            }
            if path.segs.len() == 1 && path.segs[0].name == "assert" {
                self.reject_named_args(arg_names, span);
                self.note_builtin("assert", path.segs[0].span);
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
            if path.segs.len() == 1 {
                let name = &path.segs[0].name;
                if let Some(ty) = self.ctor(None, name, args, expected, span, call_id) {
                    self.reject_named_args(arg_names, span);
                    self.exprs.insert(callee.id, ty.clone());
                    return ty;
                }
            } else if path.segs.len() >= 2 {
                let seg_names: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
                match lookup_any(
                    self.index,
                    &self.index.root,
                    &self.mod_path,
                    &seg_names[..seg_names.len() - 1],
                ) {
                    Some(Found::Enum(id)) => {
                        let epath = self.index.enums[id].path.clone();
                        let vname = seg_names.last().unwrap();
                        if let Some(ty) = self.ctor_on_path(&epath, vname, args, expected, span) {
                            self.reject_named_args(arg_names, span);
                            self.exprs.insert(callee.id, ty.clone());
                            return ty;
                        }
                    }
                    Some(Found::Private(what)) => {
                        self.err_fix(
                            span,
                            "E_MODE",
                            format!("{what} is private"),
                            Some("pub".into()),
                        );
                        return Ty::Unit;
                    }
                    _ => {}
                }
                if path.segs.len() == 2 {
                    if let Some(ty) = self.ctor(
                        Some(&path.segs[0].name),
                        &path.segs[1].name,
                        args,
                        expected,
                        span,
                        call_id,
                    ) {
                        self.reject_named_args(arg_names, span);
                        self.exprs.insert(callee.id, ty.clone());
                        return ty;
                    }
                }
            }
            if path.segs.first().map(|s| s.name.as_str()) == Some("Vec")
                && path.segs.last().map(|s| s.name.as_str()) == Some("new")
            {
                self.reject_named_args(arg_names, span);
                let inner = path.segs[0]
                    .tys
                    .first()
                    .map(|t| self.index.scoped_ty(t, &self.generics, &self.mod_path))
                    .or_else(|| match expected {
                        Some(Ty::Vec(t)) => Some((**t).clone()),
                        _ => None,
                    })
                    .unwrap_or(Ty::Infer);
                self.validate_ty(&inner, span);
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "Vec::new takes no arguments".into());
                }
                let ty = Ty::Vec(Box::new(inner));
                self.exprs.insert(callee.id, ty.clone());
                return ty;
            }
            if path.segs.first().map(|s| s.name.as_str()) == Some("HashMap")
                && path.segs.last().map(|s| s.name.as_str()) == Some("new")
            {
                self.reject_named_args(arg_names, span);
                let mut tys: Vec<Ty> = path.segs[0]
                    .tys
                    .iter()
                    .map(|t| self.index.scoped_ty(t, &self.generics, &self.mod_path))
                    .collect();
                if tys.is_empty() {
                    tys = match expected {
                        Some(Ty::Named { path, args })
                            if path.last().map(String::as_str) == Some("HashMap")
                                && args.len() == 2 =>
                        {
                            args.clone()
                        }
                        _ => vec![Ty::Infer, Ty::Infer],
                    };
                } else if tys.len() != 2 {
                    self.err(span, "E_TYPE", "HashMap::new needs HashMap<K, V>".into());
                }
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "HashMap::new takes no arguments".into());
                }
                let ty = Ty::Named {
                    path: vec!["HashMap".into()],
                    args: tys,
                };
                self.exprs.insert(callee.id, ty.clone());
                return ty;
            }
            if path.segs.first().map(|s| s.name.as_str()) == Some("HashSet")
                && path.segs.last().map(|s| s.name.as_str()) == Some("new")
            {
                self.reject_named_args(arg_names, span);
                let mut tys: Vec<Ty> = path.segs[0]
                    .tys
                    .iter()
                    .map(|t| self.index.scoped_ty(t, &self.generics, &self.mod_path))
                    .collect();
                if tys.is_empty() {
                    tys = match expected {
                        Some(Ty::Named { path, args })
                            if path.last().map(String::as_str) == Some("HashSet")
                                && args.len() == 1 =>
                        {
                            args.clone()
                        }
                        _ => vec![Ty::Infer],
                    };
                } else if tys.len() != 1 {
                    self.err(span, "E_TYPE", "HashSet::new needs HashSet<T>".into());
                }
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "HashSet::new takes no arguments".into());
                }
                let ty = Ty::Named {
                    path: vec!["HashSet".into()],
                    args: tys,
                };
                self.exprs.insert(callee.id, ty.clone());
                return ty;
            }
            if path.segs.len() == 2 && path.segs[0].name == "Json" {
                let ctor = path.segs[1].name.as_str();
                if matches!(
                    ctor,
                    "obj" | "arr" | "null" | "str" | "int" | "float" | "bool"
                ) {
                    self.reject_named_args(arg_names, span);
                    let fname = format!("Json::{ctor}");
                    let spec = match ctor {
                        "str" => Some((Ty::String, Need::R)),
                        "int" => Some((Ty::Int, Need::Read)),
                        "float" => Some((Ty::Float, Need::Read)),
                        "bool" => Some((Ty::Bool, Need::Read)),
                        _ => None,
                    };
                    match spec {
                        None => {
                            self.expect_args(args, 0, span, &fname);
                        }
                        Some((want, need)) => {
                            if self.expect_args(args, 1, span, &fname) {
                                let t = self.check_expr(&args[0], Some(&want), need);
                                self.unify(&want, &t, args[0].span, &fname);
                            }
                        }
                    }
                    self.exprs.insert(callee.id, Ty::Json);
                    return Ty::Json;
                }
            }
            if path.segs.len() == 2 && path.segs[0].name == "Mutex" && path.segs[1].name == "new" {
                self.reject_named_args(arg_names, span);
                let mut inner = if let Some(t) = path.segs[0].tys.first() {
                    let ty = self.index.scoped_ty(t, &self.generics, &self.mod_path);
                    self.validate_ty(&ty, span);
                    ty
                } else {
                    match expected {
                        Some(Ty::Named { path, args })
                            if path.last().map(String::as_str) == Some("Mutex")
                                && args.len() == 1 =>
                        {
                            args[0].clone()
                        }
                        _ => Ty::Infer,
                    }
                };
                if path.segs[0].tys.len() > 1 {
                    self.err(
                        span,
                        "E_TYPE",
                        "Mutex::new takes at most 1 type argument".into(),
                    );
                }
                if self.expect_args(args, 1, span, "Mutex::new") {
                    let hint = if inner == Ty::Infer {
                        None
                    } else {
                        Some(&inner)
                    };
                    let got = self.check_expr(&args[0], hint, Need::Own);
                    if inner == Ty::Infer {
                        inner = got;
                    } else {
                        self.unify(&inner, &got, args[0].span, "Mutex::new");
                    }
                }
                self.mark_clone_ty(&inner);
                let ty = named1("Mutex", inner);
                self.exprs.insert(callee.id, ty.clone());
                return ty;
            }
            if path.segs.len() == 2
                && path.segs[0].name == "AtomicInt"
                && path.segs[1].name == "new"
            {
                self.reject_named_args(arg_names, span);
                if self.expect_args(args, 1, span, "AtomicInt::new") {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, "AtomicInt::new");
                }
                let ty = Ty::Named {
                    path: vec!["AtomicInt".into()],
                    args: vec![],
                };
                self.exprs.insert(callee.id, ty.clone());
                return ty;
            }
            if path.segs.len() == 2 && path.segs[0].name == "HttpResponse" {
                let ctor = path.segs[1].name.as_str();
                if matches!(ctor, "ok" | "json" | "with_status") {
                    self.reject_named_args(arg_names, span);
                    let fname = format!("HttpResponse::{ctor}");
                    match ctor {
                        "ok" | "json" => {
                            let want = if ctor == "ok" { Ty::String } else { Ty::Json };
                            if self.expect_args(args, 1, span, &fname) {
                                let t = self.check_expr(&args[0], Some(&want), Need::R);
                                self.unify(&want, &t, args[0].span, &fname);
                            }
                        }
                        "with_status" if self.expect_args(args, 2, span, &fname) => {
                            let c = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                            self.unify(&Ty::Int, &c, args[0].span, &fname);
                            let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                            self.unify(&Ty::String, &b, args[1].span, &fname);
                        }
                        _ => {}
                    }
                    let ty = Ty::Named {
                        path: vec!["HttpResponse".into()],
                        args: vec![],
                    };
                    self.exprs.insert(callee.id, ty.clone());
                    return ty;
                }
            }
            if path.segs.len() == 1 && self.lookup_local(&path.segs[0].name).is_some() {
                self.reject_named_args(arg_names, span);
                return self.call_value(callee, args, span);
            }
            let names: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
            match lookup_any(self.index, &self.index.root, &self.mod_path, &names) {
                Some(Found::Fn(id)) => {
                    self.resolved_funcs.insert(callee.id, id);
                    let fact = self.index.funcs[id].fact;
                    let at = path.segs.last().map(|seg| seg.span).unwrap_or(span);
                    let func = self.index.funcs[id].clone();
                    let ret = if let Some(resolved) =
                        self.resolve_call_args(&func, args, arg_names, span)
                    {
                        let subst = self.infer_call_resolved(&func, &resolved, span);
                        self.resolved_calls
                            .insert(call_id, resolved.into_iter().map(|(e, _)| e).collect());
                        apply(&func.ret, &subst)
                    } else {
                        func.ret.clone()
                    };
                    self.note_use(at, fact, &ret, None);
                    self.exprs.insert(callee.id, ret.clone());
                    return ret;
                }
                Some(Found::Private(what)) => {
                    self.err_fix(
                        span,
                        "E_MODE",
                        format!("{what} is private"),
                        Some("pub".into()),
                    );
                    return Ty::Unit;
                }
                _ => {}
            }
            let guess = if names.len() == 1 {
                let builtins = [
                    "println",
                    "print",
                    "eprintln",
                    "arg",
                    "args",
                    "env",
                    "read_string",
                    "read_bytes",
                    "write_string",
                    "write_bytes",
                    "read_line",
                    "words",
                    "keys",
                    "to_string",
                    "exit",
                    "assert",
                    "assert_eq",
                    "exists",
                    "list_dir",
                    "mkdir",
                    "remove_file",
                    "cwd",
                    "time_ms",
                    "sleep_ms",
                    "exec",
                    "bit_and",
                    "bit_or",
                    "bit_not",
                    "json_parse",
                    "json_stringify",
                    "spawn",
                    "channel",
                    "cpu_count",
                    "par_map",
                    "tcp_listen",
                    "tcp_connect",
                    "udp_bind",
                    "walk_dir",
                    "temp_dir",
                    "is_dir",
                    "is_file",
                    "remove_dir_all",
                    "stdin_read_all",
                    "env_vars",
                    "http_get",
                    "http_post",
                    "http_request",
                    "path_join",
                    "path_parent",
                    "path_basename",
                    "path_ext",
                    "copy_file",
                    "rename_file",
                    "env_set",
                    "sha256",
                    "hex_encode",
                    "base64_encode",
                    "base64_decode",
                    "rand_int",
                    "now_iso",
                    "glob_match",
                    "regex_find",
                    "spawn_process",
                    "http_serve",
                    "flag_str",
                    "flag_int",
                    "flag_bool",
                    "log_info",
                    "log_warn",
                    "log_err",
                ];
                let user_fns = self
                    .index
                    .funcs
                    .iter()
                    .filter(|f| f.path.len() == 1)
                    .map(|f| f.path[0].as_str());
                nearest_in(builtins.into_iter().chain(user_fns), &names[0])
            } else {
                None
            };
            self.err_fix(
                span,
                "E_UNDEF",
                format!("undefined function {}", names.join("::")),
                guess,
            );
            return Ty::Unit;
        }
        if let ExprKind::Field { expr, name, at } = &callee.kind {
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
            self.note_method(&base, name, *at);
            return self.check_method(&base, expr, name, args, arg_names, span, callee.id, call_id);
        }
        self.reject_named_args(arg_names, span);
        self.call_value(callee, args, span)
    }

    pub(super) fn reject_named_args(&mut self, arg_names: &[Option<String>], span: Span) {
        if arg_names.iter().any(Option::is_some) {
            self.err(
                span,
                "E_TYPE",
                "named arguments are not supported for this call".into(),
            );
        }
    }

    /// Matches positional/named args against parameter slots and fills in defaults.
    /// Stores the final ordered argument list in `resolved_calls` for codegen.
    pub(super) fn resolve_call_args(
        &mut self,
        func: &FuncInfo,
        args: &[Expr],
        arg_names: &[Option<String>],
        span: Span,
    ) -> Option<Vec<(Expr, bool)>> {
        let mut seen_named = false;
        for (i, name_opt) in arg_names.iter().enumerate() {
            if name_opt.is_some() {
                seen_named = true;
            } else if seen_named {
                self.err(
                    args[i].span,
                    "E_TYPE",
                    "positional argument after named argument".into(),
                );
                return None;
            }
        }
        let params = &func.params;
        let mut slots: Vec<Option<(Expr, bool)>> = vec![None; params.len()];
        for (i, arg) in args.iter().enumerate() {
            match arg_names.get(i).and_then(Option::as_deref) {
                None => {
                    if i >= params.len() {
                        self.err(
                            arg.span,
                            "E_TYPE",
                            format!(
                                "expected at most {} arguments, found {}",
                                params.len(),
                                args.len()
                            ),
                        );
                        return None;
                    }
                    slots[i] = Some((arg.clone(), false));
                }
                Some(name) => {
                    let Some(idx) = params.iter().position(|p| p.name == name) else {
                        self.err(arg.span, "E_TYPE", format!("unknown argument {name}"));
                        return None;
                    };
                    if slots[idx].is_some() {
                        self.err(arg.span, "E_TYPE", format!("duplicate argument {name}"));
                        return None;
                    }
                    slots[idx] = Some((arg.clone(), false));
                }
            }
        }
        for (idx, p) in params.iter().enumerate() {
            if slots[idx].is_none() {
                if let Some(def) = &p.default {
                    slots[idx] = Some((def.clone(), true));
                } else {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("missing required argument {}", p.name),
                    );
                    return None;
                }
            }
        }
        Some(slots.into_iter().map(Option::unwrap).collect())
    }

    /// Typechecks resolved call arguments left-to-right, building a generic substitution map
    /// and verifying trait bounds once type variables are bound.
    pub(super) fn infer_call_resolved(
        &mut self,
        func: &FuncInfo,
        args: &[(Expr, bool)],
        span: Span,
    ) -> HashMap<String, Ty> {
        if func.params.len() != args.len() {
            self.err(
                span,
                "E_TYPE",
                format!(
                    "expected {} arguments, found {}",
                    func.params.len(),
                    args.len()
                ),
            );
        }
        let mut subst = HashMap::new();
        for (p, (a, is_default)) in func.params.iter().zip(args.iter()) {
            let need = match p.mode {
                Mode::R => Need::R,
                Mode::W => Need::W,
                Mode::Own => Need::Own,
            };
            // Unbound callee parameters are inference holes at this call, not
            // rigid type parameters belonging to the caller's definition.
            let mut hints = subst.clone();
            for name in &func.generics {
                hints.entry(name.clone()).or_insert(Ty::Infer);
            }
            let want = apply(&p.ty, &hints);
            let got = if *is_default {
                // Default expressions are evaluated in the callee's world, not the caller's locals.
                let saved_scopes = std::mem::take(&mut self.scopes);
                self.scopes.push(HashMap::new());
                let t = self.check_expr(a, Some(&want), need);
                self.scopes = saved_scopes;
                t
            } else {
                self.check_expr(a, Some(&want), need)
            };
            bind_subst(&p.ty, &got, &mut subst);
            // Recheck the whole argument after inference. Repeated parameters
            // inside a composite type must agree with the first binding.
            let want = apply(&p.ty, &subst);
            if let Ty::Dyn(tr) = &want {
                self.coerce_dyn(a, &got, tr, a.span, need);
            } else if !Self::ty_matches(&want, &got) {
                self.err(
                    a.span,
                    "E_TYPE",
                    format!("expected {}, found {}", want.korr(), got.korr()),
                );
            } else if !*is_default
                && got != want
                && Self::has_infer(&got)
                && !Self::has_infer(&want)
            {
                self.refine_local(a, want);
            }
        }
        for (tvar, bounds) in &func.generic_bounds {
            let Some(concrete) = subst.get(tvar) else {
                continue;
            };
            if matches!(concrete, Ty::Infer | Ty::Never) {
                continue;
            }
            for trait_name in bounds {
                if !self.type_implements_trait(concrete, trait_name) {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("{} does not implement {trait_name}", concrete.korr()),
                    );
                }
            }
        }
        subst
    }

    pub(super) fn type_implements_trait(&self, ty: &Ty, trait_name: &str) -> bool {
        if let Ty::Param(tvar) = ty {
            return self
                .generic_bounds
                .iter()
                .find(|(n, _)| n == tvar)
                .is_some_and(|(_, bs)| bs.iter().any(|b| b == trait_name));
        }
        self.index
            .impl_traits
            .iter()
            .any(|it| it.trait_name == trait_name && Self::impl_target_matches(&it.target_ty, ty))
    }

    fn impl_target_matches(target: &Ty, concrete: &Ty) -> bool {
        match (target, concrete) {
            (Ty::Named { path: p1, args: a1 }, Ty::Named { path: p2, args: a2 }) => {
                (p1 == p2)
                    && a1.len() == a2.len()
                    && a1.iter().zip(a2).all(|(x, y)| Self::ty_matches(x, y))
            }
            _ => target == concrete,
        }
    }

    fn call_value(&mut self, callee: &Expr, args: &[Expr], span: Span) -> Ty {
        let mut pre_arg_tys: Option<Vec<Ty>> = None;
        let callee_hint = if let ExprKind::Closure { params, .. } = &callee.kind {
            if params.len() == args.len() {
                let mut tys = Vec::with_capacity(args.len());
                for ((_, ann, _), arg) in params.iter().zip(args.iter()) {
                    let hint = ann
                        .as_ref()
                        .map(|t| self.index.scoped_ty(t, &self.generics, &self.mod_path));
                    let got = self.check_expr(arg, hint.as_ref(), Need::Own);
                    if let Some(w) = &hint {
                        self.unify(w, &got, arg.span, "call");
                    }
                    tys.push(got);
                }
                let hint_ty = Ty::Closure {
                    params: tys.clone(),
                    ret: None,
                };
                pre_arg_tys = Some(tys);
                Some(hint_ty)
            } else {
                None
            }
        } else {
            None
        };
        let ty = self.check_expr(callee, callee_hint.as_ref(), Need::R);
        let (params, ret) = match ty {
            Ty::Fn { params, ret } => (params, *ret),
            Ty::Closure {
                params,
                ret: Some(ret),
            } => (params, *ret),
            other => {
                self.err(span, "E_TYPE", format!("cannot call {}", other.korr()));
                return Ty::Unit;
            }
        };
        if params.len() != args.len() {
            self.err(
                span,
                "E_TYPE",
                format!("expected {} arguments, found {}", params.len(), args.len()),
            );
        }
        if let Some(arg_tys) = pre_arg_tys {
            for ((want, got), arg) in params.iter().zip(arg_tys.iter()).zip(args.iter()) {
                self.unify(want, got, arg.span, "call");
            }
        } else {
            for (want, arg) in params.iter().zip(args.iter()) {
                let got = self.check_expr(arg, Some(want), Need::Own);
                self.unify(want, &got, arg.span, "call");
            }
        }
        ret
    }

    pub(super) fn is_displayable(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Bool
            | Ty::Byte
            | Ty::Int
            | Ty::Long
            | Ty::Uint
            | Ty::Ulong
            | Ty::Float
            | Ty::String => true,
            Ty::Named { path, .. } => self.user_struct_or_enum_path(path).is_some(),
            _ => false,
        }
    }

    /// Checks `a ?? b` on `Option` or `Result`, Special-casing bare `None ?? b` so `None` gets its type from `b`.
    fn check_coalesce(&mut self, left: &Expr, right: &Expr, span: Span) -> Ty {
        if bare_none(left) {
            let alt = self.check_expr(right, None, Need::Own);
            if let ExprKind::Path(p) = &left.kind {
                if p.segs.len() == 1 {
                    let expect = self.option_of(alt.clone());
                    let got = self.check_expr(left, Some(&expect), Need::Own);
                    self.unify(&expect, &got, left.span, "??");
                }
            }
            return alt;
        }
        let got = self.check_expr(left, None, Need::Own);
        let inner = match &got {
            Ty::Named { path, args }
                if path.last().map(String::as_str) == Some("Option") && args.len() == 1 =>
            {
                Some(args[0].clone())
            }
            Ty::Result(ok, _) => Some((**ok).clone()),
            _ => None,
        };
        let Some(inner) = inner else {
            self.err(
                span,
                "E_TYPE",
                format!("?? needs Option or Result, found {}", got.korr()),
            );
            self.check_expr(right, None, Need::Own);
            return got;
        };
        let hint = if inner == Ty::Infer {
            None
        } else {
            Some(&inner)
        };
        let alt = self.check_expr(right, hint, Need::Own);
        if inner == Ty::Infer {
            return alt;
        }
        self.unify(&inner, &alt, right.span, "??");
        inner
    }

    fn check_map_lit(&mut self, entries: &[(Expr, Expr)], expected: Option<&Ty>, span: Span) -> Ty {
        let hinted = match expected {
            Some(Ty::Named { path, args })
                if path.last().map(String::as_str) == Some("HashMap") && args.len() == 2 =>
            {
                Some(args[1].clone())
            }
            _ => None,
        };
        let mut val = hinted.unwrap_or(Ty::Infer);
        for (k, v) in entries {
            let kt = self.check_expr(k, Some(&Ty::String), Need::Own);
            self.unify(&Ty::String, &kt, k.span, "map key");
            let hint = if val == Ty::Infer {
                None
            } else {
                Some(val.clone())
            };
            let vt = self.check_expr(v, hint.as_ref(), Need::Own);
            if val == Ty::Infer && vt != Ty::Infer {
                val = vt;
            } else if val != Ty::Infer {
                self.unify(&val, &vt, v.span, "map value");
            }
        }
        if val == Ty::Infer {
            self.err(span, "E_TYPE", "cannot infer map value type".into());
            val = Ty::Int;
        }
        Ty::Named {
            path: vec!["HashMap".into()],
            args: vec![Ty::String, val],
        }
    }

    /// Checks a closure expression; `movable` (`move |...|`) forces outer captures to `Need::Own`.
    fn check_closure(
        &mut self,
        movable: bool,
        params: &[(String, Option<Type>, Span)],
        body: &Expr,
        expected: Option<&Ty>,
    ) -> Ty {
        let hinted: Vec<Ty> = match expected {
            Some(Ty::Closure { params, .. }) | Some(Ty::Fn { params, .. }) => params.clone(),
            _ => Vec::new(),
        };
        let ret_hint = match expected {
            Some(Ty::Fn { ret, .. }) => Some((**ret).clone()),
            _ => None,
        };
        let mut tys = Vec::new();
        self.push_scope();
        for (i, (name, ann, span)) in params.iter().enumerate() {
            let ty = if let Some(t) = ann {
                let ty = self.index.scoped_ty(t, &self.generics, &self.mod_path);
                self.validate_ty(&ty, t.span);
                ty
            } else if let Some(t) = hinted.get(i) {
                t.clone()
            } else {
                self.err(
                    body.span,
                    "E_TYPE",
                    format!("closure parameter {name} needs a type"),
                );
                Ty::Unit
            };
            tys.push(ty.clone());
            self.bind_local(name, ty, Mode::Own, false, *span);
        }
        let prev = self.capture;
        self.capture = Some(if movable { Need::Own } else { Need::R });
        let ret = self.check_expr(body, ret_hint.as_ref(), Need::Own);
        if let Some(want) = &ret_hint {
            self.unify(want, &ret, body.span, "closure");
        }
        self.capture = prev;
        self.pop_scope();
        if matches!(expected, Some(Ty::Fn { .. })) {
            Ty::Fn {
                params: tys,
                ret: Box::new(ret),
            }
        } else {
            Ty::Closure {
                params: tys,
                ret: Some(Box::new(ret)),
            }
        }
    }

    fn check_struct(
        &mut self,
        path: &Path,
        fields: &[(String, Expr)],
        base: Option<&Expr>,
        expected: Option<&Ty>,
        span: Span,
    ) -> Ty {
        let names: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
        let id = match lookup_any(self.index, &self.index.root, &self.mod_path, &names) {
            Some(Found::Struct(id)) => id,
            Some(Found::Private(what)) => {
                self.err_fix(
                    span,
                    "E_MODE",
                    format!("{what} is private"),
                    Some("pub".into()),
                );
                return Ty::Unit;
            }
            _ => {
                self.err(
                    span,
                    "E_UNDEF",
                    format!("undefined struct {}", names.join("::")),
                );
                return Ty::Unit;
            }
        };
        let info = self.index.structs[id].clone();
        let mut subst = HashMap::new();
        if let Some(Ty::Named {
            path: expected_path,
            args,
        }) = expected
        {
            if (expected_path == &info.path) && args.len() == info.generics.len() {
                for (name, ty) in info.generics.iter().zip(args) {
                    if *ty != Ty::Infer {
                        subst.insert(name.clone(), ty.clone());
                    }
                }
            }
        }
        for (fname, fexpr) in fields {
            if !info.fields.iter().any(|(n, _)| n == fname) {
                self.check_expr(fexpr, None, Need::Own);
                self.err(
                    fexpr.span,
                    "E_TYPE",
                    format!("{} has no field {fname}", info.path.last().unwrap()),
                );
            }
        }
        for (fname, fty) in &info.fields {
            match fields.iter().find(|(n, _)| n == fname) {
                Some((_, e)) => {
                    let want = apply(fty, &subst);
                    let got = self.check_expr(e, Some(&want), Need::Own);
                    bind_subst(fty, &got, &mut subst);
                    self.unify(&apply(fty, &subst), &got, e.span, "field");
                }
                None if base.is_none() => {
                    self.err(span, "E_TYPE", format!("missing field {fname}"))
                }
                None => {}
            }
        }
        let clone_base = if let Some(base_expr) = base {
            let expected_base_ty = Ty::Named {
                path: info.path.clone(),
                args: info
                    .generics
                    .iter()
                    .map(|name| subst.get(name).cloned().unwrap_or(Ty::Infer))
                    .collect(),
            };
            let borrowed = self.expr_is_borrowed_place(base_expr);
            let got = self.check_expr(
                base_expr,
                Some(&expected_base_ty),
                if borrowed { Need::R } else { Need::Own },
            );
            self.unify(&expected_base_ty, &got, base_expr.span, "struct update");
            if let Ty::Named { args, .. } = &got {
                for (name, arg) in info.generics.iter().zip(args) {
                    bind_subst(&Ty::Param(name.clone()), arg, &mut subst);
                }
            }
            borrowed || matches!(base_expr.kind, ExprKind::Index { .. })
        } else {
            false
        };
        let args: Vec<Ty> = info
            .generics
            .iter()
            .map(|name| subst.get(name).cloned().unwrap_or(Ty::Infer))
            .collect();
        for (name, ty) in info.generics.iter().zip(&args) {
            if *ty == Ty::Infer {
                self.err(
                    span,
                    "E_TYPE",
                    format!(
                        "cannot infer type parameter {name} for {}",
                        info.path.last().unwrap()
                    ),
                );
            }
        }
        let ty = Ty::Named {
            path: info.path.clone(),
            args,
        };
        if clone_base && !self.index.is_copy(&ty) {
            self.mark_clone_ty(&ty);
        }
        ty
    }

    pub(super) fn check_index(&mut self, expr: &Expr, index: &Expr, need: Need, span: Span) -> Ty {
        let base = self.check_expr(expr, None, need);
        let idx = self.check_expr(index, Some(&Ty::Int), Need::Read);
        self.unify(&Ty::Int, &idx, index.span, "index");
        match base {
            Ty::Vec(inner) | Ty::Array(inner, _) => *inner,
            other => {
                self.err(
                    span,
                    "E_TYPE",
                    format!("{} cannot be indexed", other.korr()),
                );
                Ty::Unit
            }
        }
    }

    pub(super) fn field_ty(&mut self, base: &Ty, name: &str, span: Span) -> Ty {
        let Ty::Named { path, args } = base else {
            self.err(
                span,
                "E_TYPE",
                format!("{} has no field {name}", base.korr()),
            );
            return Ty::Unit;
        };
        let Some(s) = self.index.structs.iter().find(|s| &s.path == path) else {
            self.err(
                span,
                "E_TYPE",
                format!("{} has no field {name}", base.korr()),
            );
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
}

#[cfg(test)]
mod tests {
    #[test]
    fn addition_checks_each_operand_once() {
        let source = "fn sum(value r int) int\n  value + value + value + value + value + value + value + value\n";
        let checked = crate::check::check_source(source, &|_| None);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);
        let uses = checked
            .facts
            .iter()
            .filter(|fact| !fact.is_def && fact.name == "value")
            .count();
        assert_eq!(
            uses, 8,
            "addition must not recursively recheck its operands"
        );
    }
}
