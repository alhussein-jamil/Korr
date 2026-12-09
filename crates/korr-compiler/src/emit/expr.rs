//! Expressions, calls, stdlib methods, binary/unary ops, comprehensions, and interpolation.

use crate::ast::*;
use crate::check::{Checked, Ty, UnionLift};

use super::items::ty_mentions;
use super::stmt::{drop_pat_views, emit_for_pat, emit_if_inline, emit_match, emit_pat};
use super::{escape, path_in, qualify_union_enum, EmitScope};

// ============================================================================
//  PLACES, VIEWS & UNION COERCIONS — borrow lowering and sub-union lifts
// ============================================================================

/// Emit an expression used as a place: no clone on indexed reads.
pub(super) fn emit_place(ck: &Checked, e: &Expr, prefix: &[String], scope: &EmitScope) -> String {
    match &e.kind {
        // A mutable parameter is a reference in Rust. Keep that reference for
        // places/reborrows; value expressions dereference Copy parameters.
        ExprKind::Path(path) if ck.place_mode.get(&e.id) == Some(&Mode::W) => {
            emit_path(ck, path, prefix, scope)
        }
        ExprKind::Index { expr, index } => {
            format!(
                "{}[({}) as usize]",
                emit_place(ck, expr, prefix, scope),
                emit_expr(ck, index, prefix, scope)
            )
        }
        ExprKind::Field { expr, name, .. } => {
            format!("{}.{}", emit_place(ck, expr, prefix, scope), name)
        }
        _ => emit_expr(ck, e, prefix, scope),
    }
}

fn is_view_str(e: &Expr, scope: &EmitScope) -> bool {
    matches!(&e.kind, ExprKind::Path(p) if p.segs.len() == 1 && matches!(scope.views.get(&p.segs[0].name), Some(Ty::String)))
}

fn is_view_vec(e: &Expr, scope: &EmitScope) -> bool {
    matches!(&e.kind, ExprKind::Path(p) if p.segs.len() == 1 && matches!(scope.views.get(&p.segs[0].name), Some(Ty::Vec(_))))
}

pub(super) fn emit_as_str(ck: &Checked, e: &Expr, prefix: &[String], scope: &EmitScope) -> String {
    if let ExprKind::Str(s) = &e.kind {
        format!("\"{}\"", escape(s))
    } else if is_view_str(e, scope) {
        emit_expr(ck, e, prefix, scope)
    } else {
        format!("{}.as_str()", emit_expr(ck, e, prefix, scope))
    }
}

fn emit_as_str_method_arg(ck: &Checked, e: &Expr, prefix: &[String], scope: &EmitScope) -> String {
    if is_view_str(e, scope) {
        emit_expr(ck, e, prefix, scope)
    } else {
        format!("{}.as_str()", emit_expr(ck, e, prefix, scope))
    }
}

fn emit_as_slice(ck: &Checked, e: &Expr, prefix: &[String], scope: &EmitScope) -> String {
    if is_view_vec(e, scope) {
        emit_expr(ck, e, prefix, scope)
    } else {
        format!("{}.as_slice()", emit_expr(ck, e, prefix, scope))
    }
}

fn emit_as_ref(ck: &Checked, e: &Expr, prefix: &[String], scope: &EmitScope) -> String {
    if matches!(ck.place_mode.get(&e.id), Some(Mode::R | Mode::W)) {
        emit_place(ck, e, prefix, scope)
    } else {
        format!("&{}", emit_expr(ck, e, prefix, scope))
    }
}

// Lifts a narrow error/union into a wider `(A | B | C)` union enum via `.map_err(...)`.
fn emit_union_lift_fn(lift: &UnionLift, prefix: &[String]) -> String {
    match lift {
        UnionLift::Member { enum_name, variant } => {
            format!("{}::{variant}", qualify_union_enum(enum_name, prefix))
        }
        UnionLift::SubUnion {
            from_enum,
            to_enum,
            variants,
        } => {
            let fq_from = qualify_union_enum(from_enum, prefix);
            let fq_to = qualify_union_enum(to_enum, prefix);
            let arms = variants
                .iter()
                .map(|v| format!("{fq_from}::{v}(__x) => {fq_to}::{v}(__x)"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("|__e| match __e {{ {arms} }}")
        }
    }
}

fn emit_union_lift_val(lift: &UnionLift, val: &str, prefix: &[String]) -> String {
    match lift {
        UnionLift::Member { enum_name, variant } => {
            format!(
                "{}::{variant}({val})",
                qualify_union_enum(enum_name, prefix)
            )
        }
        UnionLift::SubUnion {
            from_enum,
            to_enum,
            variants,
        } => {
            let fq_from = qualify_union_enum(from_enum, prefix);
            let fq_to = qualify_union_enum(to_enum, prefix);
            let arms = variants
                .iter()
                .map(|v| format!("{fq_from}::{v}(__x) => {fq_to}::{v}(__x)"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("match {val} {{ {arms} }}")
        }
    }
}

// ============================================================================
//  EXPRESSIONS — literals, ops, closures, comprehensions, and struct updates
// ============================================================================

pub(super) fn emit_expr(ck: &Checked, e: &Expr, prefix: &[String], scope: &EmitScope) -> String {
    let raw = emit_expr_inner(ck, e, prefix, scope);
    if ck.dyn_box.contains(&e.id) {
        if let Some(tr) = ck.dyn_box_traits.get(&e.id) {
            format!("(Box::new({raw}) as Box<dyn {tr}>)")
        } else {
            format!("Box::new({raw})")
        }
    } else {
        raw
    }
}

fn emit_expr_inner(ck: &Checked, e: &Expr, prefix: &[String], scope: &EmitScope) -> String {
    match &e.kind {
        ExprKind::Int(n) => match ck.exprs.get(&e.id) {
            Some(Ty::Byte) => format!("{n}_u8"),
            Some(Ty::Long) => format!("{n}_i64"),
            Some(Ty::Uint) => format!("{n}_u32"),
            Some(Ty::Ulong) => format!("{n}_u64"),
            _ => n.to_string(),
        },
        ExprKind::Float(n) => {
            let mut s = format!("{n}");
            if !s.contains('.') {
                s.push_str(".0");
            }
            if ck.exprs.get(&e.id) == Some(&Ty::Float) {
                format!("{s}_f64")
            } else {
                s
            }
        }
        ExprKind::Str(s) => format!("String::from(\"{}\")", escape(s)),
        ExprKind::Interp(parts) => emit_interp(ck, parts, prefix, scope),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Path(p) => {
            if let Some(cref) = ck.resolved_consts.get(&e.id) {
                if cref.is_fn {
                    if let Some(lid) = cref.local_id {
                        let last = p.segs.last().map(|s| s.name.as_str()).unwrap_or("");
                        return format!("__korr_const_{last}_{lid}()");
                    }
                    let mut segs: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
                    if let Some(last) = segs.pop() {
                        segs.push(format!("__korr_const_{last}"));
                    }
                    return format!("{}()", segs.join("::"));
                }
                return emit_path(ck, p, prefix, scope);
            }
            if p.segs.len() == 1 {
                if let Some(q) = qualify_variant(ck, e, &p.segs[0].name, prefix) {
                    return q;
                }
            }
            let path = emit_path(ck, p, prefix, scope);
            if ck.place_mode.get(&e.id) == Some(&Mode::W)
                && ck.exprs.get(&e.id).is_some_and(|ty| ck.index.is_copy(ty))
            {
                format!("*({path})")
            } else {
                path
            }
        }
        ExprKind::Unary { op, expr } => {
            let x = emit_expr(ck, expr, prefix, scope);
            match op {
                // Integer negation wraps (two's complement) rather than panicking on MIN in debug builds.
                UnOp::Neg
                    if matches!(
                        ck.exprs.get(&expr.id),
                        Some(Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong)
                    ) =>
                {
                    let ty = ck
                        .exprs
                        .get(&expr.id)
                        .map(|t| t.rust())
                        .unwrap_or_else(|| "i32".into());
                    format!("{ty}::wrapping_neg({x})")
                }
                UnOp::Neg => format!("-({x})"),
                UnOp::Not => format!("!({x})"),
            }
        }
        ExprKind::Binary { op, left, right } => {
            let strlit = |x: &Expr| match &x.kind {
                ExprKind::Str(s) => Some(format!("\"{}\"", escape(s))),
                _ => None,
            };
            let l = strlit(left).unwrap_or_else(|| emit_expr(ck, left, prefix, scope));
            let r = strlit(right).unwrap_or_else(|| emit_expr(ck, right, prefix, scope));
            if *op == BinOp::Eq
                && (ck.exprs.get(&left.id) == Some(&Ty::String)
                    || ck.exprs.get(&right.id) == Some(&Ty::String))
            {
                let lh = emit_as_str(ck, left, prefix, scope);
                let rh = emit_as_str(ck, right, prefix, scope);
                format!("{lh} == {rh}")
            } else if *op == BinOp::Ne
                && (ck.exprs.get(&left.id) == Some(&Ty::String)
                    || ck.exprs.get(&right.id) == Some(&Ty::String))
            {
                let lh = emit_as_str(ck, left, prefix, scope);
                let rh = emit_as_str(ck, right, prefix, scope);
                format!("{lh} != {rh}")
            } else if matches!(op, BinOp::Eq | BinOp::Ne)
                && (is_view_vec(left, scope) || is_view_vec(right, scope))
            {
                let lh = emit_as_slice(ck, left, prefix, scope);
                let rh = emit_as_slice(ck, right, prefix, scope);
                format!("{lh} {} {rh}", bin(*op))
            } else if *op == BinOp::Add
                && (ck.exprs.get(&left.id) == Some(&Ty::String)
                    || ck.exprs.get(&right.id) == Some(&Ty::String))
            {
                format!("format!(\"{{}}{{}}\", {l}, {r})")
            } else if matches!(
                (ck.exprs.get(&e.id), op),
                (
                    Some(Ty::Array(_, _)),
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div
                )
            ) {
                let Some(Ty::Array(elem, n)) = ck.exprs.get(&e.id) else {
                    unreachable!()
                };
                let l_val = l;
                let r_val = r;
                let l_elem = if matches!(ck.exprs.get(&left.id), Some(Ty::Array(_, _))) {
                    "__l[__i]"
                } else {
                    "__l"
                };
                let r_elem = if matches!(ck.exprs.get(&right.id), Some(Ty::Array(_, _))) {
                    "__r[__i]"
                } else {
                    "__r"
                };
                let body = if elem.integer() {
                    emit_int_binop(Some(elem), *op, l_elem, r_elem).unwrap()
                } else {
                    format!("{l_elem} {} {r_elem}", bin(*op))
                };
                format!(
                    "{{ let __l = {l_val}; let __r = {r_val}; std::array::from_fn::<_, {n}, _>(|__i| {body}) }}"
                )
            } else if let Some(text) = emit_int_binop(ck.exprs.get(&e.id), *op, &l, &r) {
                text
            } else {
                let p = bin_prec(*op);
                let l_wrap = match &left.kind {
                    ExprKind::Binary { op: lop, .. }
                        if bin_prec(*lop) < p || (bin_prec(*lop) == p && p == 3) =>
                    {
                        format!("({l})")
                    }
                    ExprKind::Coalesce { .. } => format!("({l})"),
                    _ => l,
                };
                let r_wrap = match &right.kind {
                    // Preserve explicit right nesting, including floating-point
                    // addition/multiplication, which are not associative.
                    ExprKind::Binary { op: rop, .. } if bin_prec(*rop) <= p => {
                        format!("({r})")
                    }
                    ExprKind::Coalesce { .. } => format!("({r})"),
                    _ => r,
                };
                format!("{l_wrap} {} {r_wrap}", bin(*op))
            }
        }
        ExprKind::Call { callee, args, .. } => {
            let resolved = ck
                .resolved_calls
                .get(&e.id)
                .map(Vec::as_slice)
                .unwrap_or(args);
            emit_call(ck, callee, resolved, e, prefix, scope)
        }
        ExprKind::Field { expr, name, .. } => {
            format!("{}.{}", emit_place(ck, expr, prefix, scope), name)
        }
        ExprKind::Index { .. } => {
            // Indexing a non-Copy element (like `Vec<String>[i]`) clones out of the slot
            // so Korr's value-ish indexing doesn't trip Rust's "cannot move out of index".
            let place = emit_place(ck, e, prefix, scope);
            match ck.exprs.get(&e.id) {
                Some(ty) if !ck.index.is_copy(ty) => format!("{place}.clone()"),
                _ => place,
            }
        }
        ExprKind::Cast { expr, ty } => {
            let inner = emit_expr(ck, expr, prefix, scope);
            let wrapped = if matches!(
                expr.kind,
                ExprKind::Binary { .. } | ExprKind::Unary { .. } | ExprKind::Coalesce { .. }
            ) {
                format!("({inner})")
            } else {
                inner
            };
            format!(
                "{wrapped} as {}",
                ck.index
                    .scoped_ty(ty, &scope.generics, prefix)
                    .rust_in(prefix)
            )
        }
        ExprKind::Try(inner) => {
            let s = emit_expr(ck, inner, prefix, scope);
            let wrap = || {
                if matches!(
                    inner.kind,
                    ExprKind::If(_) | ExprKind::Match { .. } | ExprKind::Coalesce { .. }
                ) {
                    format!("({s})")
                } else {
                    s.clone()
                }
            };
            if ck.try_coerce.contains(&e.id) {
                format!("{}.map_err(|e| format!(\"{{e:?}}\"))?", wrap())
            } else if let Some(lift) = ck.try_union_lift.get(&e.id) {
                format!("{}.map_err({})?", wrap(), emit_union_lift_fn(lift, prefix))
            } else {
                format!("{s}?")
            }
        }
        ExprKind::Struct { path, fields, base } => {
            let name = match ck.exprs.get(&e.id) {
                Some(Ty::Named { path, .. }) => path_in(path, prefix),
                _ => emit_path(ck, path, prefix, scope),
            };
            let mut parts: Vec<String> = fields
                .iter()
                .map(|(n, v)| format!("{n}: {}", emit_expr(ck, v, prefix, scope)))
                .collect();
            if let Some(base_expr) = base {
                parts.push(format!(
                    "..{}",
                    emit_struct_base(ck, base_expr, prefix, scope)
                ));
            }
            format!("{name} {{ {} }}", parts.join(", "))
        }
        ExprKind::Range {
            start,
            end,
            inclusive,
        } => {
            let a = emit_expr(ck, start, prefix, scope);
            let b = emit_expr(ck, end, prefix, scope);
            let dots = if *inclusive { "..=" } else { ".." };
            format!("({a}{dots}{b})")
        }
        ExprKind::Tuple(xs) => {
            let inner = xs
                .iter()
                .map(|x| emit_expr(ck, x, prefix, scope))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
        ExprKind::Map(entries) => {
            let pairs = entries
                .iter()
                .map(|(k, v)| {
                    format!(
                        "({}, {})",
                        emit_expr(ck, k, prefix, scope),
                        emit_expr(ck, v, prefix, scope)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("std::collections::HashMap::from([{pairs}])")
        }
        ExprKind::Coalesce { left, right } => {
            let l = emit_expr(ck, left, prefix, scope);
            let r = emit_expr(ck, right, prefix, scope);
            // `Err(_)` / `None` both lower to `.unwrap_or_else(...)`; infer-errored Results need a cast
            // so rustc doesn't stall on an unconstrained `E` type parameter.
            let (recv, lazy) = match ck.exprs.get(&left.id) {
                Some(Ty::Result(ok, err)) if **err == Ty::Infer && **ok != Ty::Infer => (
                    format!("(({l}) as Result<{}, ()>)", ok.rust()),
                    format!("|_| {r}"),
                ),
                Some(Ty::Result(_, _)) => (format!("({l})"), format!("|_| {r}")),
                _ => (format!("({l})"), format!("|| {r}")),
            };
            format!("{recv}.unwrap_or_else({lazy})")
        }
        ExprKind::Closure {
            movable,
            params,
            body,
        } => {
            let inferred_tys: Option<&[Ty]> = match ck.exprs.get(&e.id) {
                Some(Ty::Fn { params, .. } | Ty::Closure { params, .. }) => Some(params.as_slice()),
                _ => None,
            };
            let ps = params
                .iter()
                .enumerate()
                .map(|(idx, (n, _, _))| {
                    if let Some(ty) = inferred_tys.and_then(|ts| ts.get(idx)) {
                        if !matches!(
                            ty,
                            Ty::Infer | Ty::Param(_) | Ty::Fn { .. } | Ty::Closure { .. }
                        ) {
                            return format!("{n}: {}", ty.rust_in(prefix));
                        }
                    }
                    n.clone()
                })
                .collect::<Vec<_>>()
                .join(", ");
            let kw = if *movable { "move " } else { "" };
            let mut body_views = scope.clone();
            for (n, _, _) in params {
                body_views.views.remove(n);
            }
            format!("{kw}|{ps}| {}", emit_expr(ck, body, prefix, &body_views))
        }
        ExprKind::Repeat { value, count } => {
            if let Some(Ty::Array(_, n)) = ck.exprs.get(&e.id) {
                format!("[{}; {n}]", emit_expr(ck, value, prefix, scope))
            } else {
                format!(
                    "vec![{}; ({}) as usize]",
                    emit_expr(ck, value, prefix, scope),
                    emit_expr(ck, count, prefix, scope)
                )
            }
        }
        ExprKind::List(items) => {
            let xs = items
                .iter()
                .map(|i| emit_expr(ck, i, prefix, scope))
                .collect::<Vec<_>>()
                .join(", ");
            if matches!(ck.exprs.get(&e.id), Some(Ty::Array(_, _))) {
                format!("[{xs}]")
            } else {
                format!("vec![{xs}]")
            }
        }
        ExprKind::ListComp {
            expr,
            pat,
            iter,
            cond,
        } => {
            let it = emit_expr(ck, iter, prefix, scope);
            let iter_code = match ck.exprs.get(&iter.id) {
                Some(Ty::Vec(_) | Ty::Array(_, _)) => {
                    if matches!(
                        iter.kind,
                        ExprKind::Path(_)
                            | ExprKind::Field { .. }
                            | ExprKind::Call { .. }
                            | ExprKind::List(_)
                            | ExprKind::Repeat { .. }
                            | ExprKind::Index { .. }
                    ) && ck.place_mode.get(&iter.id) != Some(&Mode::W)
                    {
                        format!("{it}.iter().cloned()")
                    } else {
                        format!("({it}).iter().cloned()")
                    }
                }
                _ => it,
            };
            let pat_s = emit_for_pat(pat);
            let mut inner_views = scope.clone();
            drop_pat_views(pat, &mut inner_views);
            let elem_s = emit_expr(ck, expr, prefix, &inner_views);
            if let Some(c) = cond {
                let cond_s = emit_expr(ck, c, prefix, &inner_views);
                format!(
                    "{{ let mut __v = Vec::new(); for {pat_s} in {iter_code} {{ if {cond_s} {{ __v.push({elem_s}); }} }} __v }}"
                )
            } else {
                format!(
                    "{{ let mut __v = Vec::new(); for {pat_s} in {iter_code} {{ __v.push({elem_s}); }} __v }}"
                )
            }
        }
        ExprKind::Let { pat, expr } => {
            format!(
                "let {} = {}",
                emit_pat(pat, ck.exprs.get(&expr.id), prefix),
                emit_expr(ck, expr, prefix, scope)
            )
        }
        ExprKind::If(s) => {
            if let StmtKind::If { cond, then, els } = &s.kind {
                emit_if_inline(ck, cond, then, els, prefix, true, scope, "", s.span).0
            } else {
                String::new()
            }
        }
        ExprKind::Match { expr, arms } => emit_match(ck, expr, arms, prefix, scope),
    }
}

fn qualify_variant(ck: &Checked, e: &Expr, name: &str, prefix: &[String]) -> Option<String> {
    let ty = ck.exprs.get(&e.id)?;
    let Ty::Named { path, .. } = ty else {
        return None;
    };
    let en = ck.index.enums.iter().find(|en| &en.path == path)?;
    let var = en.variants.iter().find(|v| v.0 == name)?;
    if !var.1.is_empty() {
        return None;
    }
    Some(format!("{}::{name}", path_in(&en.path, prefix)))
}

// ============================================================================
//  STDLIB METHODS & CALL LOWERING — builtins, traits, and mode passing
// ============================================================================

fn emit_std_method(
    ck: &Checked,
    recv: &Expr,
    name: &str,
    args: &[Expr],
    prefix: &[String],
    scope: &EmitScope,
) -> Option<String> {
    let base = ck.exprs.get(&recv.id)?;
    let raw = emit_place(ck, recv, prefix, scope);
    let r = match &recv.kind {
        ExprKind::Unary { .. } | ExprKind::Binary { .. } | ExprKind::Cast { .. } => {
            format!("({raw})")
        }
        _ => raw,
    };
    let a: Vec<String> = args
        .iter()
        .map(|e| emit_expr(ck, e, prefix, scope))
        .collect();
    let a0 = a.first().cloned().unwrap_or_default();
    let a1 = a.get(1).cloned().unwrap_or_default();
    let str_arg = |i: usize| {
        args.get(i)
            .map(|e| emit_as_str_method_arg(ck, e, prefix, scope))
            .unwrap_or_default()
    };
    let map_key_arg = |i: usize| {
        args.get(i)
            .map(|e| {
                let s = emit_expr(ck, e, prefix, scope);
                if is_view_str(e, scope) || is_view_vec(e, scope) {
                    s
                } else {
                    format!("&{s}")
                }
            })
            .unwrap_or_default()
    };
    let text = match (base, name) {
        (Ty::String, "trim") => format!("{r}.trim().to_string()"),
        (Ty::String, "is_digit") => {
            format!("{{ let s = &{r}; s.chars().all(|c| c.is_ascii_digit()) && !s.is_empty() }}")
        }
        (Ty::String, "is_alpha") => {
            format!("{{ let s = &{r}; s.chars().all(|c| c.is_alphabetic()) && !s.is_empty() }}")
        }
        (Ty::String, "is_empty") => format!("{r}.is_empty()"),
        (Ty::String, "to_upper") => format!("{r}.to_uppercase()"),
        (Ty::String, "to_lower") => format!("{r}.to_lowercase()"),
        (Ty::String, "contains" | "starts_with" | "ends_with") => {
            format!("{r}.{name}({})", str_arg(0))
        }
        (Ty::String, "push_str") => format!("{r}.push_str({})", str_arg(0)),
        (Ty::String, "replace") => format!("{r}.replace({}, {})", str_arg(0), str_arg(1)),
        (Ty::String, "split") => {
            format!(
                "{r}.split({}).map(|s| s.to_string()).collect::<Vec<_>>()",
                str_arg(0)
            )
        }
        (Ty::String, "lines") => format!("{r}.lines().map(|s| s.to_string()).collect::<Vec<_>>()"),
        (Ty::String, "chars") => format!("{r}.chars().map(|c| c.to_string()).collect::<Vec<_>>()"),
        (Ty::String, "parse_int") => format!("{r}.parse::<i32>().map_err(|e| e.to_string())"),
        (Ty::String, "parse_float") => format!("{r}.parse::<f64>().map_err(|e| e.to_string())"),
        (Ty::String, "slice") => format!(
            "{{ let __a = ({a0}).max(0) as usize; let __b = ({a1}).max(0) as usize; {r}.chars().skip(__a).take(__b.saturating_sub(__a)).collect::<String>() }}"
        ),
        (Ty::String, "index_of") => format!("{r}.find({}).map(|i| i as i32)", str_arg(0)),
        (Ty::String, "repeat") => format!("{r}.repeat(({a0}).max(0) as usize)"),
        (Ty::String, "bytes") => format!("{r}.as_bytes().to_vec()"),
        (Ty::Vec(_), "push") => format!("{r}.push({a0})"),
        (Ty::Vec(_), "join") => format!("{r}.join({})", str_arg(0)),
        (Ty::Vec(_), "pop") => format!("{r}.pop()"),
        (Ty::Vec(_), "is_empty") => format!("{r}.is_empty()"),
        (Ty::Vec(_), "get") => format!("{r}.get(({a0}) as usize).cloned()"),
        (Ty::Vec(_), "first") => format!("{r}.first().cloned()"),
        (Ty::Vec(_), "last") => format!("{r}.last().cloned()"),
        (Ty::Vec(_), "clear") => format!("{r}.clear()"),
        (Ty::Vec(_), "dedup") => format!("{r}.dedup()"),
        (Ty::Vec(_), "retain") => format!("{r}.retain(|x| ({a0})(x.clone()))"),
        (Ty::Vec(_), "chunk") => {
            format!("{r}.chunks(({a0}).max(1) as usize).map(|c| c.to_vec()).collect::<Vec<_>>()")
        }
        (Ty::Vec(_), "slice") => format!(
            "{{ let __v = &{r}; let __a = (({a0}).max(0) as usize).min(__v.len()); let __b = (({a1}).max(0) as usize).min(__v.len()); if __a <= __b {{ __v[__a..__b].to_vec() }} else {{ Vec::new() }} }}"
        ),
        (Ty::Vec(_), "insert") => format!("{r}.insert(({a0}) as usize, {a1})"),
        (Ty::Vec(_), "remove") => format!("{r}.remove(({a0}) as usize)"),
        (Ty::Vec(_), "contains") => {
            let arg_ref = if args.first().is_some_and(|e| is_view_str(e, scope)) {
                format!("{a0}.to_string()")
            } else if args.first().is_some_and(|e| is_view_vec(e, scope)) {
                format!("{a0}.to_vec()")
            } else {
                a0.clone()
            };
            format!("{r}.contains(&{arg_ref})")
        }
        (Ty::Vec(_), "sort") => format!("{r}.sort()"),
        (Ty::Vec(_), "sort_by") => {
            let cmp = args
                .first()
                .map(|a| emit_expr(ck, a, prefix, scope))
                .unwrap_or_default();
            format!(
                "{r}.sort_by(|a, b| {{ let c = ({cmp})(a.clone(), b.clone()); if c < 0 {{ std::cmp::Ordering::Less }} else if c > 0 {{ std::cmp::Ordering::Greater }} else {{ std::cmp::Ordering::Equal }} }})"
            )
        }
        (Ty::Vec(_), "reverse") => format!("{r}.reverse()"),
        (Ty::Vec(_), "extend") => format!("{r}.extend({a0})"),
        (Ty::Vec(_), "as_ptr") | (Ty::Array(_, _), "as_ptr") => format!("{r}.as_ptr()"),
        (Ty::Vec(_), "as_mut_ptr") | (Ty::Array(_, _), "as_mut_ptr") => {
            format!("{r}.as_mut_ptr()")
        }
        (Ty::Array(_, _), "len") => format!("({r}.len() as i32)"),
        (Ty::Named { path, .. }, "get") if path.len() == 1 && path.last().map(String::as_str) == Some("HashMap") => {
            format!("{r}.get({}).cloned()", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "insert")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.insert({a0}, {a1})")
        }
        (Ty::Named { path, .. }, "remove")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.remove({})", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "contains_key")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.contains_key({})", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "keys") if path.len() == 1 && path.last().map(String::as_str) == Some("HashMap") => {
            format!("{r}.keys().cloned().collect::<Vec<_>>()")
        }
        (Ty::Named { path, .. }, "values")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.values().cloned().collect::<Vec<_>>()")
        }
        (Ty::Named { path, .. }, "get_or_insert")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HashMap") =>
        {
            format!("{r}.entry({a0}).or_insert({a1}).clone()")
        }
        (Ty::Named { path, .. }, "insert")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HashSet") =>
        {
            format!("{r}.insert({a0})")
        }
        (Ty::Named { path, .. }, "remove")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HashSet") =>
        {
            format!("{r}.remove({})", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "contains")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HashSet") =>
        {
            format!("{r}.contains({})", map_key_arg(0))
        }
        (Ty::Named { path, .. }, "iter") if path.len() == 1 && path.last().map(String::as_str) == Some("HashSet") => {
            format!("{r}.iter().cloned()")
        }
        (Ty::Json, "get") => format!("{r}.get({})", str_arg(0)),
        (Ty::Json, "at") => format!("{r}.at({a0})"),
        (Ty::Json, "as_str") => format!("{r}.as_str()"),
        (Ty::Json, "as_int") => format!("{r}.as_int()"),
        (Ty::Json, "as_float") => format!("{r}.as_float()"),
        (Ty::Json, "as_bool") => format!("{r}.as_bool()"),
        (Ty::Json, "is_null") => format!("{r}.is_null()"),
        (Ty::Json, "len") => format!("{r}.len()"),
        (Ty::Json, "set") => format!("{r}.set({}, {a1})", str_arg(0)),
        (Ty::Json, "push") => format!("{r}.push({a0})"),
        (Ty::Named { path, .. }, "unwrap_or")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Option") =>
        {
            format!("{r}.unwrap_or({a0})")
        }
        (Ty::Named { path, .. }, "is_some")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Option") =>
        {
            format!("{r}.is_some()")
        }
        (Ty::Named { path, .. }, "is_none")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Option") =>
        {
            format!("{r}.is_none()")
        }
        (Ty::Named { path, .. }, "ok_or") if path.len() == 1 && path.last().map(String::as_str) == Some("Option") => {
            format!("{r}.ok_or({a0})")
        }
        (Ty::Result(_, _), "unwrap_or") => format!("{r}.unwrap_or({a0})"),
        (Ty::Result(_, _), "map_err") => format!("{r}.map_err(|_| {a0})"),
        (Ty::Result(_, _), "is_ok") => format!("{r}.is_ok()"),
        (Ty::Result(_, _), "is_err") => format!("{r}.is_err()"),
        (Ty::Float, "abs") => format!("{r}.abs()"),
        (Ty::Float, "min") => format!("{r}.min({a0})"),
        (Ty::Float, "max") => format!("{r}.max({a0})"),
        (Ty::Float, "pow") => format!("{r}.powi({a0})"),
        (Ty::Float, "sqrt" | "floor" | "ceil" | "round" | "sin" | "cos" | "tan" | "exp") => {
            format!("{r}.{name}()")
        }
        (Ty::Float, "log") => format!("{r}.ln()"),
        (Ty::Float, "clamp") => format!("f64::clamp({r}, {a0}, {a1})"),
        (ty, "abs") if ty.numeric() => format!("{}::wrapping_abs({r})", ty.rust()),
        (ty, "min") if ty.numeric() => format!("{r}.min({a0})"),
        (ty, "max") if ty.numeric() => format!("{r}.max({a0})"),
        (ty, "pow") if ty.numeric() => format!("{r}.pow({a0} as u32)"),
        (ty, "clamp") if ty.numeric() => format!("{}::clamp({r}, {a0}, {a1})", ty.rust()),
        (Ty::Vec(_), "iter") => format!("{r}.iter().cloned()"),
        (Ty::Iter(_), "map" | "any" | "all") => format!("{r}.{name}({a0})"),
        (Ty::Iter(_), "filter") => match args.first().map(|e| &e.kind) {
            Some(ExprKind::Closure {
                movable,
                params,
                body,
            }) => {
                let p = params.first().map(|(n, _, _)| n.as_str()).unwrap_or("x");
                let kw = if *movable { "move " } else { "" };
                let mut body_views = scope.clone();
                for (n, _, _) in params {
                    body_views.views.remove(n);
                }
                format!(
                    "{r}.filter({kw}|{p}| {{ let {p} = {p}.clone(); {} }})",
                    emit_expr(ck, body, prefix, &body_views)
                )
            }
            _ => format!("{r}.filter({a0})"),
        },
        (Ty::Iter(elem), "sum") => format!("{r}.sum::<{}>()", elem.rust()),
        (Ty::Iter(_), "count") => format!("({r}.count() as i32)"),
        (Ty::Iter(_), "collect") => format!("{r}.collect::<Vec<_>>()"),
        (Ty::Iter(_), "enumerate") => format!("{r}.enumerate().map(|(i, x)| ((i as i32), x))"),
        (Ty::Iter(_), "zip") => {
            let other = if args
                .first()
                .is_some_and(|e| matches!(ck.exprs.get(&e.id), Some(Ty::Vec(_))))
            {
                format!("{a0}.iter().cloned()")
            } else {
                a0
            };
            format!("{r}.zip({other})")
        }
        (Ty::Iter(_), "fold") => format!("{r}.fold({a0}, {a1})"),
        (Ty::Iter(_), "rev") => format!("{r}.rev()"),
        (Ty::Named { path, .. }, "join") if path.len() == 1 && path.last().map(String::as_str) == Some("Handle") => {
            format!("{r}.join().unwrap_or_else(|_| panic!(\"thread panicked\"))")
        }
        (Ty::Named { path, .. }, "send") if path.len() == 1 && path.last().map(String::as_str) == Some("Sender") => {
            format!("{r}.send({a0}).is_ok()")
        }
        (Ty::Named { path, .. }, "recv") if path.len() == 1 && path.last().map(String::as_str) == Some("Receiver") => {
            format!("{r}.recv().ok()")
        }
        (Ty::Named { path, .. }, "try_recv")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Receiver") =>
        {
            format!("{r}.try_recv().ok()")
        }
        (Ty::Named { path, .. }, "recv_timeout")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Receiver") =>
        {
            format!("{r}.recv_timeout(std::time::Duration::from_millis(({a0}).max(0) as u64)).ok()")
        }
        (Ty::Named { path, .. }, "accept")
            if path.len() == 1 && path.last().map(String::as_str) == Some("TcpListener") =>
        {
            format!("{r}.accept()")
        }
        (Ty::Named { path, .. }, "local_addr")
            if path.len() == 1 && path.last().map(String::as_str) == Some("TcpListener") =>
        {
            format!("{r}.local_addr()")
        }
        (Ty::Named { path, .. }, "write")
            if path.len() == 1 && path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.write(&{a0})")
        }
        (Ty::Named { path, .. }, "read_line")
            if path.len() == 1 && path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.read_line()")
        }
        (Ty::Named { path, .. }, "read_all")
            if path.len() == 1 && path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.read_all()")
        }
        (Ty::Named { path, .. }, "peer_addr")
            if path.len() == 1 && path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.peer_addr()")
        }
        (Ty::Named { path, .. }, "set_read_timeout")
            if path.len() == 1 && path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.set_read_timeout({a0})")
        }
        (Ty::Named { path, .. }, "set_write_timeout")
            if path.len() == 1 && path.last().map(String::as_str) == Some("TcpStream") =>
        {
            format!("{r}.set_write_timeout({a0})")
        }
        (Ty::Named { path, .. }, "local_addr")
            if path.len() == 1 && path.last().map(String::as_str) == Some("UdpSocket") =>
        {
            format!("{r}.local_addr()")
        }
        (Ty::Named { path, .. }, "send_to")
            if path.len() == 1 && path.last().map(String::as_str) == Some("UdpSocket") =>
        {
            format!("{r}.send_to({}, {})", str_arg(0), str_arg(1))
        }
        (Ty::Named { path, .. }, "recv_from")
            if path.len() == 1 && path.last().map(String::as_str) == Some("UdpSocket") =>
        {
            format!("{r}.recv_from()")
        }
        (Ty::Named { path, .. }, "status")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HttpResponse") =>
        {
            format!("{r}.status()")
        }
        (Ty::Named { path, .. }, "body")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HttpResponse") =>
        {
            format!("{r}.body()")
        }
        (Ty::Named { path, .. }, "header")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HttpResponse") =>
        {
            format!("{r}.header({})", str_arg(0))
        }
        (Ty::Named { path, .. }, "method" | "path" | "query" | "body")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HttpRequest") =>
        {
            format!("{r}.{name}()")
        }
        (Ty::Named { path, .. }, "header")
            if path.len() == 1 && path.last().map(String::as_str) == Some("HttpRequest") =>
        {
            format!("{r}.header({})", str_arg(0))
        }
        (Ty::Named { path, .. }, "pid" | "wait" | "kill" | "stdout_read")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Child") =>
        {
            format!("{r}.{name}()")
        }
        (Ty::Named { path, .. }, "stdin_write")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Child") =>
        {
            format!("{r}.stdin_write({})", str_arg(0))
        }
        (Ty::Named { path, .. }, "lock_get" | "clone")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Mutex") =>
        {
            format!("{r}.{name}()")
        }
        (Ty::Named { path, .. }, "lock_set")
            if path.len() == 1 && path.last().map(String::as_str) == Some("Mutex") =>
        {
            format!("{r}.lock_set({a0})")
        }
        (Ty::Named { path, .. }, "load" | "clone")
            if path.len() == 1 && path.last().map(String::as_str) == Some("AtomicInt") =>
        {
            format!("{r}.{name}()")
        }
        (Ty::Named { path, .. }, "store" | "fetch_add")
            if path.len() == 1 && path.last().map(String::as_str) == Some("AtomicInt") =>
        {
            format!("{r}.{name}({a0})")
        }
        _ => return None,
    };
    Some(text)
}

fn path_takes_ref_first(ck: &Checked, expr: &Expr) -> bool {
    let ExprKind::Path(p) = &expr.kind else {
        return false;
    };
    let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
    ck.funcs_named(&names)
        .and_then(|f| f.params.first())
        .is_some_and(|param| param.mode == Mode::R && !ck.index.is_copy(&param.ty))
}

fn channel_type_arg(ck: &Checked, call: &Expr) -> String {
    let Some(Ty::Tuple(parts)) = ck.exprs.get(&call.id) else {
        return "_".into();
    };
    let Some(left) = parts.first() else {
        return "_".into();
    };
    match left {
        Ty::Named { args, .. } => args.first().map(Ty::rust).unwrap_or_else(|| "_".into()),
        _ => "_".into(),
    }
}

fn emit_call(
    ck: &Checked,
    callee: &Expr,
    args: &[Expr],
    call: &Expr,
    prefix: &[String],
    scope: &EmitScope,
) -> String {
    if let ExprKind::Path(p) = &callee.kind {
        if p.segs.len() == 1 {
            let name = p.segs[0].name.as_str();
            let rendered: Vec<String> = args
                .iter()
                .map(|a| emit_expr(ck, a, prefix, scope))
                .collect();
            let fmt_print = |mac: &str| {
                if rendered.is_empty() {
                    format!("{mac}!()")
                } else {
                    let fmt = vec!["{}"; rendered.len()].join(" ");
                    format!("{mac}!(\"{fmt}\", {})", rendered.join(", "))
                }
            };
            let builtin = match name {
                "assert_eq" => {
                    if args.len() >= 2
                        && (is_view_str(&args[0], scope) || is_view_str(&args[1], scope))
                    {
                        Some(format!(
                            "assert_eq!({}, {})",
                            emit_as_str(ck, &args[0], prefix, scope),
                            emit_as_str(ck, &args[1], prefix, scope)
                        ))
                    } else if args.len() >= 2
                        && (is_view_vec(&args[0], scope) || is_view_vec(&args[1], scope))
                    {
                        Some(format!(
                            "assert_eq!({}, {})",
                            emit_as_slice(ck, &args[0], prefix, scope),
                            emit_as_slice(ck, &args[1], prefix, scope)
                        ))
                    } else {
                        Some(
                            format!(
                                "assert_eq!({}, {});",
                                rendered.first().cloned().unwrap_or_default(),
                                rendered.get(1).cloned().unwrap_or_default()
                            )
                            .trim_end_matches(';')
                            .to_string(),
                        )
                    }
                }
                "println" | "print" => Some(fmt_print("println")),
                "arg" => Some(format!(
                    "korr_arg({})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "read_string" => Some(format!(
                    "korr_read_string(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "words" => Some(format!(
                    "korr_words(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "to_string" => Some(format!(
                    "format!(\"{{}}\", {})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "keys" => Some(format!(
                    "korr_keys(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "write_string" => Some(format!(
                    "korr_write_string(&{}, &{})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "read_line" => Some("korr_read_line()".into()),
                "args" => Some("korr_args()".into()),
                "env" => Some(format!(
                    "korr_env(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "read_bytes" => Some(format!(
                    "korr_read_bytes(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "write_bytes" => Some(format!(
                    "korr_write_bytes(&{}, &{})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "exists" => Some(format!(
                    "korr_exists(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "list_dir" => Some(format!(
                    "korr_list_dir(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "mkdir" => Some(format!(
                    "korr_mkdir(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "remove_file" => Some(format!(
                    "korr_remove_file(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "cwd" => Some("korr_cwd()".into()),
                "time_ms" => Some("korr_time_ms()".into()),
                "sleep_ms" => Some(format!(
                    "korr_sleep_ms({})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "exec" => Some(format!(
                    "korr_exec(&{}, &{})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "bit_and" => Some(format!(
                    "({} & {})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "bit_or" => Some(format!(
                    "({} | {})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "bit_not" => Some(format!(
                    "(!{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "json_parse" => Some(format!(
                    "korr_json_parse(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "json_stringify" => Some(format!(
                    "korr_json_stringify(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "eprintln" => Some(fmt_print("eprintln")),
                "exit" => Some(format!(
                    "std::process::exit({})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "spawn" => Some(format!(
                    "std::thread::spawn(move || {{{}}}())",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "cpu_count" => Some("korr_cpu_count()".into()),
                "par_map" => {
                    let xs = args
                        .first()
                        .map(|a| emit_as_slice(ck, a, prefix, scope))
                        .unwrap_or_else(|| "&[]".into());
                    let f = rendered.get(1).cloned().unwrap_or_default();
                    Some(format!("korr_par_map({xs}, {f})"))
                }
                "channel" => Some(format!("korr_channel::<{}>()", channel_type_arg(ck, call))),
                "ptr_read" => Some(format!(
                    "std::ptr::read({})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "ptr_write" => Some(format!(
                    "std::ptr::write({}, {})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "size_of" => {
                    let ty_s = p
                        .segs
                        .first()
                        .and_then(|s| s.tys.first())
                        .map(|t| {
                            ck.index
                                .scoped_ty(t, &scope.generics, prefix)
                                .rust_in(prefix)
                        })
                        .unwrap_or_else(|| "()".into());
                    Some(format!("(std::mem::size_of::<{ty_s}>() as i32)"))
                }
                "tcp_listen" => Some(format!(
                    "korr_tcp_listen(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "tcp_connect" => Some(format!(
                    "korr_tcp_connect(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "http_get" => Some(format!(
                    "korr_http_get(&{})",
                    rendered.first().cloned().unwrap_or_default()
                )),
                "http_post" => Some(format!(
                    "korr_http_post(&{}, &{})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "http_request" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"GET\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    let s2 = args
                        .get(2)
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    let h3 = args
                        .get(3)
                        .map(|a| emit_as_ref(ck, a, prefix, scope))
                        .unwrap_or_else(|| "&std::collections::HashMap::new()".into());
                    Some(format!("korr_http_request({s0}, {s1}, {s2}, {h3})"))
                }
                "path_join" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_path_join({s0}, {s1})"))
                }
                "path_parent" | "path_basename" | "path_ext" | "sha256" | "base64_encode"
                | "base64_decode" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_{name}({s0})"))
                }
                "copy_file" | "rename_file" | "env_set" | "glob_match" | "regex_find" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_{name}({s0}, {s1})"))
                }
                "hex_encode" => {
                    let bs = args
                        .first()
                        .map(|a| emit_as_slice(ck, a, prefix, scope))
                        .unwrap_or_else(|| "&[]".into());
                    Some(format!("korr_hex_encode({bs})"))
                }
                "rand_int" => Some(format!(
                    "korr_rand_int({}, {})",
                    rendered.first().cloned().unwrap_or_default(),
                    rendered.get(1).cloned().unwrap_or_default()
                )),
                "now_iso" => Some("korr_now_iso()".into()),
                "udp_bind" | "walk_dir" | "is_dir" | "is_file" | "remove_dir_all" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_{name}({s0})"))
                }
                "temp_dir" => Some("korr_temp_dir()".into()),
                "stdin_read_all" => Some("korr_stdin_read_all()".into()),
                "env_vars" => Some("korr_env_vars()".into()),
                "spawn_process" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_slice(ck, a, prefix, scope))
                        .unwrap_or_else(|| "&[]".into());
                    Some(format!("korr_spawn_process({s0}, {s1})"))
                }
                "http_serve" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    let h = args
                        .get(1)
                        .map(|a| {
                            let raw = emit_expr(ck, a, prefix, scope);
                            if path_takes_ref_first(ck, a) {
                                format!("|__req| {raw}(&__req)")
                            } else {
                                raw
                            }
                        })
                        .unwrap_or_default();
                    Some(format!("korr_http_serve({s0}, {h})"))
                }
                "flag_str" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    let s1 = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_flag_str({s0}, {s1})"))
                }
                "flag_int" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    let d = rendered.get(1).cloned().unwrap_or_else(|| "0".into());
                    Some(format!("korr_flag_int({s0}, {d})"))
                }
                "flag_bool" => {
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_flag_bool({s0})"))
                }
                "log_info" | "log_warn" | "log_err" => {
                    let lvl = match name {
                        "log_info" => "INFO",
                        "log_warn" => "WARN",
                        _ => "ERROR",
                    };
                    let s0 = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    Some(format!("korr_log(\"{lvl}\", {s0})"))
                }
                _ => None,
            };
            if let Some(text) = builtin {
                return text;
            }
        }
        if p.segs.len() == 1 && p.segs[0].name == "assert" {
            let a = args
                .first()
                .map(|a| emit_expr(ck, a, prefix, scope))
                .unwrap_or_default();
            return format!("assert!({a})");
        }
        if p.segs.len() == 1 && p.segs[0].name == "Err" {
            if let Some(lift) = ck.err_union_wrap.get(&call.id) {
                let val = args
                    .first()
                    .map(|a| emit_expr(ck, a, prefix, scope))
                    .unwrap_or_default();
                return format!("Err({})", emit_union_lift_val(lift, &val, prefix));
            }
        }
        if let Some(text) = emit_variant_call(ck, p, args, call, prefix, scope) {
            return text;
        }
        if p.segs.len() == 2 && p.segs[0].name == "Json" {
            let ctor = p.segs[1].name.as_str();
            match ctor {
                "obj" | "arr" | "null" => return format!("KorrJson::{ctor}()"),
                "str" => {
                    let s = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    return format!("KorrJson::str({s})");
                }
                "int" | "float" | "bool" => {
                    let a = args
                        .first()
                        .map(|a| emit_expr(ck, a, prefix, scope))
                        .unwrap_or_default();
                    return format!("KorrJson::{ctor}({a})");
                }
                _ => {}
            }
        }
        if p.segs.len() == 2 && p.segs[0].name == "Mutex" && p.segs[1].name == "new" {
            let v = args
                .first()
                .map(|a| emit_expr(ck, a, prefix, scope))
                .unwrap_or_default();
            if let Some(t) = p.segs[0].tys.first() {
                return format!(
                    "KorrMutex::<{}>::new({v})",
                    ck.index
                        .scoped_ty(t, &scope.generics, prefix)
                        .rust_in(prefix)
                );
            }
            return format!("KorrMutex::new({v})");
        }
        if p.segs.len() == 2 && p.segs[0].name == "AtomicInt" && p.segs[1].name == "new" {
            let v = args
                .first()
                .map(|a| emit_expr(ck, a, prefix, scope))
                .unwrap_or_else(|| "0".into());
            return format!("KorrAtomicInt::new({v})");
        }
        if p.segs.len() == 2 && p.segs[0].name == "HttpResponse" {
            let ctor = p.segs[1].name.as_str();
            match ctor {
                "ok" => {
                    let s = args
                        .first()
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    return format!("KorrHttpResponse::ok({s})");
                }
                "json" => {
                    let j = args
                        .first()
                        .map(|a| emit_as_ref(ck, a, prefix, scope))
                        .unwrap_or_default();
                    return format!("KorrHttpResponse::json({j})");
                }
                "with_status" => {
                    let code = args
                        .first()
                        .map(|a| emit_expr(ck, a, prefix, scope))
                        .unwrap_or_else(|| "200".into());
                    let s = args
                        .get(1)
                        .map(|a| emit_as_str(ck, a, prefix, scope))
                        .unwrap_or_else(|| "\"\"".into());
                    return format!("KorrHttpResponse::with_status({code}, {s})");
                }
                _ => {}
            }
        }
    }
    if let ExprKind::Field { expr, name, .. } = &callee.kind {
        if let Some(text) = emit_std_method(ck, expr, name, args, prefix, scope) {
            return text;
        }
    }
    let args_s = args
        .iter()
        .enumerate()
        .map(|(i, a)| emit_arg(ck, callee, call.id, i, a, prefix, scope))
        .collect::<Vec<_>>()
        .join(", ");
    let mut callee_s = emit_expr(ck, callee, prefix, scope);
    if let ExprKind::Path(p) = &callee.kind {
        if p.segs.len() >= 2 {
            let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
            if let Some(func) = ck.funcs_named(&names) {
                if func.abi.as_deref() == Some("Rust") {
                    callee_s = if !prefix.is_empty() && func.path.starts_with(prefix) {
                        func.path[prefix.len()..].join("::")
                    } else {
                        func.path.join("::")
                    };
                }
            }
        }
    }
    if let Some(ty) = ck.exprs.get(&call.id) {
        if callee_s.ends_with(".get") {
            return format!("{callee_s}(&{args_s}).cloned()");
        }
        if callee_s.ends_with(".len") {
            callee_s = match ty {
                Ty::Long => format!("({callee_s}() as i64)"),
                Ty::Uint => format!("({callee_s}() as u32)"),
                Ty::Ulong => format!("({callee_s}() as u64)"),
                _ => format!("({callee_s}() as i32)"),
            };
            return callee_s;
        }
    }
    if is_extern_c(ck, callee, prefix) {
        if let ExprKind::Path(p) = &callee.kind {
            if p.segs.len() == 1 && p.segs[0].name == "abs" {
                let arg = args
                    .first()
                    .map(|a| emit_expr(ck, a, prefix, scope))
                    .unwrap_or_else(|| "0".into());
                let ty = args
                    .first()
                    .and_then(|a| ck.exprs.get(&a.id))
                    .map(|t| t.rust())
                    .unwrap_or_else(|| "i32".to_string());
                return format!("{ty}::wrapping_abs({arg})");
            }
        }
        return format!("unsafe {{ {callee_s}({args_s}) }}");
    }
    if matches!(callee.kind, ExprKind::Closure { .. }) {
        format!("({callee_s})({args_s})")
    } else {
        format!("{callee_s}({args_s})")
    }
}

fn needs_field_clone(ck: &Checked, e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Path(_) => matches!(ck.place_mode.get(&e.id), Some(Mode::R | Mode::W)),
        ExprKind::Index { .. } => true,
        ExprKind::Field { expr, .. } => needs_field_clone(ck, expr),
        _ => false,
    }
}

fn emit_struct_base(ck: &Checked, base: &Expr, prefix: &[String], scope: &EmitScope) -> String {
    let s = emit_expr(ck, base, prefix, scope);
    let is_copy = ck.exprs.get(&base.id).is_some_and(|t| ck.index.is_copy(t));
    let mode = ck.place_mode.get(&base.id).copied();
    match (is_copy, mode) {
        (false, Some(Mode::R | Mode::W)) => format!("{s}.clone()"),
        _ if !is_copy
            && matches!(base.kind, ExprKind::Field { .. })
            && needs_field_clone(ck, base) =>
        {
            format!("{s}.clone()")
        }
        _ => s,
    }
}

fn emit_variant_call(
    ck: &Checked,
    p: &Path,
    args: &[Expr],
    call: &Expr,
    prefix: &[String],
    scope: &EmitScope,
) -> Option<String> {
    let Ty::Named { path, .. } = ck.exprs.get(&call.id)? else {
        return None;
    };
    let vname = p.segs.last()?.name.as_str();
    let en = ck.index.enums.iter().find(|e| &e.path == path)?;
    let en_name = en.path.last()?;
    let var = en.variants.iter().find(|v| v.0 == vname)?;
    let rendered = args
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let s = emit_expr(ck, a, prefix, scope);
            if var.1.get(i).is_some_and(|ft| ty_mentions(ft, en_name)) {
                format!("Box::new({s})")
            } else {
                s
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let qual = format!("{}::{vname}", path_in(&en.path, prefix));
    Some(format!("{qual}({rendered})"))
}

fn emit_arg(
    ck: &Checked,
    callee: &Expr,
    call_id: u32,
    index: usize,
    arg: &Expr,
    prefix: &[String],
    scope: &EmitScope,
) -> String {
    let info = arg_param_info(ck, callee, call_id, index);
    let mode = info.as_ref().map(|(m, _, _, _)| *m);
    if ck.dyn_box.contains(&arg.id) {
        let boxed = emit_expr(ck, arg, prefix, scope);
        return if mode == Some(Mode::R) {
            format!("&{boxed}")
        } else {
            boxed
        };
    }
    let is_param = info.as_ref().is_some_and(|(_, p, _, _)| *p);
    let param_ty = info.as_ref().map(|(_, _, t, _)| t);
    let lowered_target = info.as_ref().is_some_and(|(_, _, _, l)| *l);
    let text = if matches!(mode, Some(Mode::R | Mode::W)) {
        emit_place(ck, arg, prefix, scope)
    } else {
        emit_expr(ck, arg, prefix, scope)
    };
    match mode {
        Some(Mode::W) => {
            if ck.place_mode.get(&arg.id) == Some(&Mode::W) {
                text
            } else {
                format!("&mut {text}")
            }
        }
        Some(Mode::R) => {
            let ty = ck.exprs.get(&arg.id);
            let is_view = is_view_str(arg, scope) || is_view_vec(arg, scope);
            if lowered_target && !is_param && matches!(param_ty, Some(Ty::String | Ty::Vec(_))) {
                if is_view
                    || ck.place_mode.get(&arg.id) == Some(&Mode::R)
                    || ck.place_mode.get(&arg.id) == Some(&Mode::W)
                {
                    text
                } else {
                    format!("&{text}")
                }
            } else if is_view {
                if is_view_str(arg, scope) {
                    format!("&{text}.to_string()")
                } else {
                    format!("&{text}.to_vec()")
                }
            } else if is_param {
                let already_ref = ck.place_mode.get(&arg.id) == Some(&Mode::W)
                    || (ck.place_mode.get(&arg.id) == Some(&Mode::R)
                        && ty.is_some_and(|t| !ck.index.is_copy(t)));
                if already_ref {
                    text
                } else {
                    format!("&{text}")
                }
            } else if ck.place_mode.get(&arg.id) == Some(&Mode::W)
                && ty.is_some_and(|ty| ck.index.is_copy(ty))
            {
                emit_expr(ck, arg, prefix, scope)
            } else if ck.place_mode.get(&arg.id) == Some(&Mode::R)
                || ck.place_mode.get(&arg.id) == Some(&Mode::W)
            {
                text
            } else if ty.is_some_and(|t| !ck.index.is_copy(t)) {
                format!("&{text}")
            } else {
                text
            }
        }
        _ => text,
    }
}

fn arg_param_info(
    ck: &Checked,
    callee: &Expr,
    call_id: u32,
    index: usize,
) -> Option<(Mode, bool, Ty, bool)> {
    if let Some(func) = ck.trait_calls.get(&call_id) {
        return func
            .params
            .get(index + 1)
            .map(|p| (p.mode, matches!(p.ty, Ty::Param(_)), p.ty.clone(), false));
    }
    if let ExprKind::Field { expr, name, .. } = &callee.kind {
        if let Some(Ty::Named { path, .. }) = ck.exprs.get(&expr.id) {
            let func = ck.index.funcs.iter().find(|f| {
                f.path.len() >= 2
                    && f.path[..f.path.len() - 1] == *path
                    && f.path.last().map(String::as_str) == Some(name.as_str())
            })?;
            return func.params.get(index + 1).map(|p| {
                (
                    p.mode,
                    matches!(p.ty, Ty::Param(_)),
                    p.ty.clone(),
                    !func.is_trait,
                )
            });
        }
        return None;
    }
    let ExprKind::Path(p) = &callee.kind else {
        return None;
    };
    let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
    let func = ck
        .resolved_funcs
        .get(&callee.id)
        .and_then(|id| ck.index.funcs.get(*id))
        .or_else(|| ck.funcs_named(&names))?;
    func.params.get(index).map(|p| {
        (
            p.mode,
            matches!(p.ty, Ty::Param(_)),
            p.ty.clone(),
            func.abi.is_none() && !func.is_trait,
        )
    })
}

fn is_extern_c(ck: &Checked, callee: &Expr, _prefix: &[String]) -> bool {
    let ExprKind::Path(p) = &callee.kind else {
        return false;
    };
    let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
    ck.funcs_named(&names).and_then(|f| f.abi.as_deref()) == Some("C")
}

fn emit_path(ck: &Checked, p: &Path, prefix: &[String], scope: &EmitScope) -> String {
    let body = p
        .segs
        .iter()
        .map(|s| {
            if s.tys.is_empty() {
                s.name.clone()
            } else {
                let args = s
                    .tys
                    .iter()
                    .map(|t| {
                        ck.index
                            .scoped_ty(t, &scope.generics, prefix)
                            .rust_in(prefix)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}::<{args}>", s.name)
            }
        })
        .collect::<Vec<_>>()
        .join("::");
    if p.segs
        .first()
        .is_some_and(|s| s.name == "HashMap" || s.name == "HashSet")
    {
        format!("std::collections::{body}")
    } else {
        body
    }
}

// ============================================================================
//  INTEGER ARITHMETIC — wrapping math, div-by-zero, and operator precedence
// ============================================================================

fn int_suffix(ty: &Ty) -> &'static str {
    match ty {
        Ty::Byte => "u8",
        Ty::Long => "i64",
        Ty::Uint => "u32",
        Ty::Ulong => "u64",
        _ => "i32",
    }
}

// Korr integer ops wrap on overflow (`wrapping_*`) and exit(1) cleanly on `/ 0` or `% 0`.
pub(super) fn emit_int_binop(ty: Option<&Ty>, op: BinOp, l: &str, r: &str) -> Option<String> {
    let ty = ty?;
    if !ty.integer() {
        return None;
    }
    if !matches!(
        op,
        BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::Rem
            | BinOp::Shl
            | BinOp::Shr
            | BinOp::BitXor
    ) {
        return None;
    }
    let rust = ty.rust();
    let suf = int_suffix(ty);
    Some(match op {
        BinOp::Add => format!("{rust}::wrapping_add({l}, {r})"),
        BinOp::Sub => format!("{rust}::wrapping_sub({l}, {r})"),
        BinOp::Mul => format!("{rust}::wrapping_mul({l}, {r})"),
        BinOp::Div => format!("korr_div_{suf}({l}, {r})"),
        BinOp::Rem => format!("korr_rem_{suf}({l}, {r})"),
        BinOp::Shl => format!("{rust}::wrapping_shl({l}, ({r}) as u32)"),
        BinOp::Shr => format!("{rust}::wrapping_shr({l}, ({r}) as u32)"),
        BinOp::BitXor => format!("({l} ^ {r})"),
        _ => return None,
    })
}

fn bin_prec(op: BinOp) -> u8 {
    match op {
        BinOp::Or => 1,
        BinOp::And => 2,
        BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 3,
        BinOp::BitXor => 4,
        BinOp::Shl | BinOp::Shr => 5,
        BinOp::Add | BinOp::Sub => 6,
        BinOp::Mul | BinOp::Div | BinOp::Rem => 7,
    }
}

fn bin(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Gt => ">",
        BinOp::Le => "<=",
        BinOp::Ge => ">=",
        BinOp::And => "&&",
        BinOp::Or => "||",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::BitXor => "^",
    }
}

// ============================================================================
//  STRING INTERPOLATION & LITERAL FORMATTING — format!() lowering
// ============================================================================

fn emit_interp(ck: &Checked, parts: &[InterpPart], prefix: &[String], scope: &EmitScope) -> String {
    if parts.iter().all(|p| matches!(p, InterpPart::Lit(_))) {
        let mut text = String::new();
        for part in parts {
            if let InterpPart::Lit(s) = part {
                text.push_str(s);
            }
        }
        return format!("String::from(\"{}\")", rust_string(&text));
    }
    let mut fmt = String::new();
    let mut args = Vec::new();
    for part in parts {
        match part {
            InterpPart::Lit(s) => fmt.push_str(&format_lit(s)),
            InterpPart::Hole(e) => {
                fmt.push_str("{}");
                args.push(emit_expr(ck, e, prefix, scope));
            }
        }
    }
    format!("format!(\"{fmt}\", {})", args.join(", "))
}

fn rust_string(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

fn format_lit(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}
