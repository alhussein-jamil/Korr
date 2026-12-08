//! Statements, blocks, control flow, match arms, patterns, and assignment updates.

use crate::ast::*;
use crate::check::{ty_of, union_rust_name, union_variant_name, Checked, Ty};

use super::expr::{emit_as_str, emit_expr, emit_int_binop, emit_place};
use super::items::ty_mentions;
use super::{escape, qualify_union_enum, Out, ViewMap};

// ============================================================================
//  STATEMENTS & CONTROL FLOW — blocks, bindings, loops, and select
// ============================================================================

// Rebinding a name shadows any outer `&str` / `&[T]` view with a fresh local.
pub(super) fn drop_pat_views(pat: &Pat, views: &mut ViewMap) {
    match pat {
        Pat::Wild | Pat::Lit(_) | Pat::Range { .. } => {}
        Pat::Bind(n, _) => {
            views.remove(n);
        }
        Pat::Variant { fields, .. } | Pat::Tuple(fields, _) | Pat::Or(fields) => {
            for f in fields {
                drop_pat_views(f, views);
            }
        }
        Pat::Struct { fields, .. } => {
            for (fname, sub) in fields {
                match sub {
                    None => {
                        views.remove(fname);
                    }
                    Some(p) => drop_pat_views(p, views),
                }
            }
        }
    }
}

pub(super) fn emit_block(
    out: &mut Out,
    ck: &Checked,
    b: &Block,
    prefix: &[String],
    value: bool,
    views: &ViewMap,
) {
    let mut cur_views = views.clone();
    let last = b.stmts.len().saturating_sub(1);
    for (i, stmt) in b.stmts.iter().enumerate() {
        let tail = value && i == last;
        emit_stmt(out, ck, stmt, prefix, tail, &mut cur_views);
    }
}

fn emit_stmt(
    out: &mut Out,
    ck: &Checked,
    s: &Stmt,
    prefix: &[String],
    tail: bool,
    views: &mut ViewMap,
) {
    out.pending = Some((s.span.line, s.span.col));
    match &s.kind {
        StmtKind::Let {
            mutable,
            pat,
            ty,
            init,
            ..
        } => {
            let lhs = emit_let_pat(pat, *mutable);
            let init = emit_expr(ck, init, prefix, views);
            if let Some(t) = ty {
                let resolved = ty_of(t, &[]);
                out.line(&format!("let {lhs}: {} = {init};", resolved.rust()));
            } else {
                out.line(&format!("let {lhs} = {init};"));
            }
            drop_pat_views(pat, views);
        }
        StmtKind::Const { name, ty, expr, .. } => {
            let resolved_ty = ty
                .as_ref()
                .map(|t| ty_of(t, &[]))
                .or_else(|| ck.exprs.get(&expr.id).cloned())
                .unwrap_or(Ty::Unit);
            let val = emit_expr(ck, expr, prefix, views);
            if ck.const_is_fn.contains(&expr.id) {
                out.line(&format!(
                    "#[allow(dead_code, non_snake_case)] fn __korr_const_{name}_{}() -> {} {{ {val} }}",
                    expr.id,
                    resolved_ty.rust()
                ));
            } else {
                out.line(&format!("const {name}: {} = {val};", resolved_ty.rust()));
            }
        }
        StmtKind::Defer(expr) => {
            // RAII drop guard runs the deferred expr when the enclosing Rust block unwinds or returns.
            let val = emit_expr(ck, expr, prefix, views);
            out.line(&format!(
                "let _korr_defer_{} = KorrDefer(Some(|| {{ let _ = {val}; }}));",
                expr.id
            ));
        }
        StmtKind::Return(e) => {
            let e = emit_expr(ck, e, prefix, views);
            out.line(&format!("return {e};"));
        }
        StmtKind::For {
            name,
            start,
            end,
            inclusive,
            parallel,
            body,
            ..
        } => {
            let a = emit_expr(ck, start, prefix, views);
            let b = emit_expr(ck, end, prefix, views);
            let mut inner_views = views.clone();
            inner_views.remove(name);
            if let Some(threads_opt) = parallel {
                let t_expr = threads_opt
                    .as_ref()
                    .map(|t| emit_expr(ck, t, prefix, views))
                    .unwrap_or_else(|| "korr_cpu_count()".into());
                let end_adj = if *inclusive { " + 1" } else { "" };
                let loop_range = if *inclusive {
                    "(__lo as i32)..=((__hi - 1) as i32)"
                } else {
                    "(__lo as i32)..(__hi as i32)"
                };
                out.line("{");
                out.level += 1;
                out.line(&format!("let __start = ({a}) as i64;"));
                out.line(&format!("let __end = ({b}) as i64{end_adj};"));
                out.line("let __total = __end - __start;");
                out.line("if __total > 0 {");
                out.level += 1;
                out.line(&format!(
                    "let __threads = ({t_expr} as i64).clamp(1, __total);"
                ));
                out.line("let __worker = |__lo: i64, __hi: i64| {");
                out.level += 1;
                out.line(&format!("for {name} in {loop_range} {{"));
                out.level += 1;
                emit_block(out, ck, body, prefix, false, &inner_views);
                out.level -= 1;
                out.line("}");
                out.level -= 1;
                out.line("};");
                out.line("if __threads == 1 {");
                out.level += 1;
                out.line("__worker(__start, __end);");
                out.level -= 1;
                out.line("} else {");
                out.level += 1;
                out.line("let __base = __total / __threads;");
                out.line("let __rem = __total % __threads;");
                out.line("let __work = &__worker;");
                out.line("std::thread::scope(|__s| {");
                out.level += 1;
                out.line("for __t in 0..__threads {");
                out.level += 1;
                out.line("let __lo = __start + __t * __base + __t.min(__rem);");
                out.line("let __hi = __lo + __base + if __t < __rem { 1 } else { 0 };");
                out.line("__s.spawn(move || __work(__lo, __hi));");
                out.level -= 1;
                out.line("}");
                out.level -= 1;
                out.line("});");
                out.level -= 1;
                out.line("}");
                out.level -= 1;
                out.line("}");
                out.level -= 1;
                out.line("}");
            } else {
                let dots = if *inclusive { "..=" } else { ".." };
                out.line(&format!("for {name} in {a}{dots}{b} {{"));
                out.level += 1;
                emit_block(out, ck, body, prefix, false, &inner_views);
                out.level -= 1;
                out.line("}");
            }
        }
        StmtKind::ForIn { pat, iter, body } => {
            let it = emit_expr(ck, iter, prefix, views);
            let name = emit_for_pat(pat);
            out.line(&format!("for {name} in {it} {{"));
            out.level += 1;
            let mut inner_views = views.clone();
            drop_pat_views(pat, &mut inner_views);
            emit_block(out, ck, body, prefix, false, &inner_views);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Break => out.line("break;"),
        StmtKind::Continue => out.line("continue;"),
        StmtKind::While { cond, body } => {
            let c = emit_expr(ck, cond, prefix, views);
            out.line(&format!("while {c} {{"));
            out.level += 1;
            emit_block(out, ck, body, prefix, false, views);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Loop { body } => {
            out.line("loop {");
            out.level += 1;
            emit_block(out, ck, body, prefix, false, views);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Unsafe { body } => {
            out.line("unsafe {");
            out.level += 1;
            emit_block(out, ck, body, prefix, tail, views);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::If { cond, then, els } => emit_if(out, ck, cond, then, els, prefix, tail, views),
        StmtKind::Assign { place, op, expr } => {
            let p = emit_place(ck, place, prefix, views);
            let e = emit_expr(ck, expr, prefix, views);
            if *op == AssignOp::Add && ck.exprs.get(&place.id) == Some(&Ty::String) {
                out.line(&format!("{p}.push_str(&{e});"));
            } else if *op != AssignOp::Eq
                && matches!(ck.exprs.get(&place.id), Some(Ty::Array(_, _)))
            {
                if let Some(Ty::Array(elem, n)) = ck.exprs.get(&place.id) {
                    let rhs_val = if ck.place_mode.get(&expr.id) == Some(&Mode::W) {
                        format!("*({e})")
                    } else {
                        e
                    };
                    let lhs_ref = if ck.place_mode.get(&place.id) == Some(&Mode::W) {
                        format!("&mut (*({p}))")
                    } else {
                        format!("&mut ({p})")
                    };
                    let rhs_elem = if matches!(ck.exprs.get(&expr.id), Some(Ty::Array(_, _))) {
                        "__rhs[__i]"
                    } else {
                        "__rhs"
                    };
                    let step = if elem.integer() {
                        let upd = emit_int_binop(
                            Some(elem),
                            assign_bin(op).unwrap(),
                            "__lhs[__i]",
                            rhs_elem,
                        )
                        .unwrap();
                        format!("__lhs[__i] = {upd};")
                    } else {
                        let sym = assign_sym(op);
                        format!("__lhs[__i] {sym} {rhs_elem};")
                    };
                    out.line(&format!(
                        "{{ let __rhs = {rhs_val}; let __lhs = {lhs_ref}; for __i in 0..{n} {{ {step} }} }}"
                    ));
                }
            } else if place_stable(place) {
                if let Some(text) = emit_int_update(&p, e.as_str(), op, ck.exprs.get(&place.id)) {
                    out.line(&text);
                } else {
                    let sym = assign_sym(op);
                    out.line(&format!("{p} {sym} {e};"));
                }
            } else if let Some(text) = emit_index_update(ck, place, op, &e, prefix, views) {
                out.line(&text);
            } else {
                let sym = assign_sym(op);
                out.line(&format!("{p} {sym} {e};"));
            }
        }
        StmtKind::Select { arms } => {
            // Poll channels in a 1ms sleep loop; not epoll, but zero dependencies and works everywhere.
            out.line("{");
            out.level += 1;
            out.line("let __korr_select_start = std::time::Instant::now();");
            out.line("loop {");
            out.level += 1;
            for arm in arms {
                match &arm.kind {
                    SelectArmKind::Recv { ident, channel, .. } => {
                        let ch = emit_place(ck, channel, prefix, views);
                        out.line(&format!("if let Ok({ident}) = {ch}.try_recv() {{"));
                        out.level += 1;
                        let mut arm_views = views.clone();
                        arm_views.remove(ident);
                        emit_block(out, ck, &arm.body, prefix, false, &arm_views);
                        out.line("break;");
                        out.level -= 1;
                        out.line("}");
                    }
                    SelectArmKind::Timeout(ms) => {
                        let ms_s = emit_expr(ck, ms, prefix, views);
                        out.line(&format!(
                            "if __korr_select_start.elapsed() >= std::time::Duration::from_millis(({ms_s}).max(0) as u64) {{"
                        ));
                        out.level += 1;
                        emit_block(out, ck, &arm.body, prefix, false, views);
                        out.line("break;");
                        out.level -= 1;
                        out.line("}");
                    }
                }
            }
            out.line("std::thread::sleep(std::time::Duration::from_millis(1));");
            out.level -= 1;
            out.line("}");
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Expr(e) => {
            let text = emit_expr(ck, e, prefix, views);
            if tail && !ck.dropped.contains(&e.id) {
                out.line(&text);
            } else {
                out.line(&format!("{text};"));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_if(
    out: &mut Out,
    ck: &Checked,
    cond: &Expr,
    then: &Block,
    els: &Option<Else>,
    prefix: &[String],
    tail: bool,
    views: &ViewMap,
) {
    let c = emit_expr(ck, cond, prefix, views);
    out.line(&format!("if {c} {{"));
    out.level += 1;
    emit_block(out, ck, then, prefix, tail, views);
    out.level -= 1;
    match els {
        None => out.line("}"),
        Some(Else::Block(b)) => {
            out.line("} else {");
            out.level += 1;
            emit_block(out, ck, b, prefix, tail, views);
            out.level -= 1;
            out.line("}");
        }
        Some(Else::If(inner)) => {
            if let StmtKind::If { cond, then, els } = &inner.kind {
                let (rest, inner_map) = emit_if_inline(
                    ck,
                    cond,
                    then,
                    els,
                    prefix,
                    tail,
                    views,
                    &out.kr_file,
                    inner.span,
                );
                let base_rs_line = out.next_line();
                out.line(&format!("}} else {rest}"));
                for (r, f, l) in inner_map {
                    out.map.push((base_rs_line + r - 1, f, l));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_if_inline(
    ck: &Checked,
    cond: &Expr,
    then: &Block,
    els: &Option<Else>,
    prefix: &[String],
    tail: bool,
    views: &ViewMap,
    kr_file: &str,
    span: Span,
) -> (String, Vec<(u32, String, u32)>) {
    let mut nested = Out::new(false, kr_file);
    nested.pending = Some((span.line, span.col));
    emit_if(&mut nested, ck, cond, then, els, prefix, tail, views);
    (nested.buf.trim_end().to_string(), nested.map)
}

// ============================================================================
//  MATCH ARMS & PATTERNS — destructuring, rebinds, and arm emission
// ============================================================================

pub(super) fn emit_match(
    ck: &Checked,
    expr: &Expr,
    arms: &[Arm],
    prefix: &[String],
    views: &ViewMap,
) -> String {
    let scrut_ty = ck.exprs.get(&expr.id);
    let borrowed = ck.place_mode.get(&expr.id) == Some(&Mode::R)
        && scrut_ty.is_some_and(|t| !ck.index.is_copy(t));
    let scrut_s = if scrut_ty == Some(&Ty::String) {
        emit_as_str(ck, expr, prefix, views)
    } else {
        emit_expr(ck, expr, prefix, views)
    };
    let mut s = format!("match {scrut_s} {{\n");
    for arm in arms {
        s.push_str("        ");
        s.push_str(&emit_pat(&arm.pat, scrut_ty, prefix));
        let mut arm_views = views.clone();
        drop_pat_views(&arm.pat, &mut arm_views);
        if let Some(guard) = &arm.guard {
            s.push_str(" if ");
            s.push_str(&emit_expr(ck, guard, prefix, &arm_views));
        }
        s.push_str(" => ");
        let rebinds = match_rebinds(ck, &arm.pat, scrut_ty, borrowed);
        if let Some(block) = &arm.block {
            let mut nested = Out::new(false, "");
            emit_block(&mut nested, ck, block, prefix, true, &arm_views);
            s.push_str("{\n");
            if !rebinds.is_empty() {
                s.push_str("        ");
                s.push_str(&rebinds);
                s.push('\n');
            }
            s.push_str(&nested.buf);
            s.push_str("    }");
        } else {
            let body = emit_expr(ck, &arm.expr, prefix, &arm_views);
            if rebinds.is_empty() {
                s.push_str(&body);
            } else {
                s.push_str(&format!("{{ {rebinds} {body} }}"));
            }
        }
        s.push_str(",\n");
    }
    s.push_str("    }");
    s
}

// When matching on a borrowed enum or boxed recursive variant, Rust binds pattern
// variables as `&T` or `Box<T>`. Rebind Copy/boxed fields so Korr arm bodies see `T` / `&T`.
fn match_rebinds(ck: &Checked, pat: &Pat, scrut_ty: Option<&Ty>, borrowed: bool) -> String {
    match pat {
        Pat::Or(ps) => ps
            .first()
            .map(|p| match_rebinds(ck, p, scrut_ty, borrowed))
            .unwrap_or_default(),
        Pat::Struct { path, fields, .. } => {
            if !borrowed {
                return String::new();
            }
            let Some(st) = ck.index.structs.iter().find(|s| match scrut_ty {
                Some(Ty::Named { path: tp, .. }) => &s.path == tp || s.path.last() == tp.last(),
                _ => s.path.ends_with(path) || s.path.last() == path.last(),
            }) else {
                return String::new();
            };
            let mut out = String::new();
            for (fname, sub) in fields {
                if let Some((_, fty)) = st.fields.iter().find(|(n, _)| n == fname) {
                    match sub {
                        None => {
                            if ck.index.is_copy(fty) {
                                out.push_str(&format!("let {fname} = *{fname}; "));
                            }
                        }
                        Some(Pat::Bind(b, _)) => {
                            if ck.index.is_copy(fty) {
                                out.push_str(&format!("let {b} = *{b}; "));
                            }
                        }
                        Some(other) => {
                            out.push_str(&match_rebinds(ck, other, Some(fty), borrowed));
                        }
                    }
                }
            }
            out
        }
        Pat::Tuple(xs, _) => {
            if !borrowed {
                return String::new();
            }
            let Some(Ty::Tuple(ts)) = scrut_ty else {
                return String::new();
            };
            let mut out = String::new();
            for (p, t) in xs.iter().zip(ts.iter()) {
                if let Pat::Bind(b, _) = p {
                    if ck.index.is_copy(t) {
                        out.push_str(&format!("let {b} = *{b}; "));
                    }
                } else {
                    out.push_str(&match_rebinds(ck, p, Some(t), borrowed));
                }
            }
            out
        }
        Pat::Variant { name, fields, .. } => {
            if let Some(Ty::Union(members)) = scrut_ty {
                if borrowed {
                    if let Some(m) = members
                        .iter()
                        .find(|m| union_variant_name(m) == *name || m.korr() == *name)
                    {
                        if ck.index.is_copy(m) {
                            if let Some(Pat::Bind(b, _)) = fields.first() {
                                return format!("let {b} = *{b}; ");
                            }
                        }
                    }
                }
                return String::new();
            }
            let Some(Ty::Named { path, .. }) = scrut_ty else {
                return String::new();
            };
            let Some(en) = ck
                .index
                .enums
                .iter()
                .find(|e| &e.path == path || e.path.last() == path.last())
            else {
                return String::new();
            };
            let Some(en_name) = en.path.last() else {
                return String::new();
            };
            let Some(var) = en.variants.iter().find(|v| v.0 == *name) else {
                return String::new();
            };
            let mut out = String::new();
            for (p, fty) in fields.iter().zip(var.1.iter()) {
                if let Pat::Bind(b, _) = p {
                    let boxed = ty_mentions(fty, en_name);
                    if borrowed {
                        if boxed {
                            out.push_str(&format!("let {b} = &**{b}; "));
                        } else if ck.index.is_copy(fty) {
                            out.push_str(&format!("let {b} = *{b}; "));
                        }
                    } else if boxed {
                        out.push_str(&format!("let {b} = *{b}; "));
                    }
                }
            }
            out
        }
        _ => String::new(),
    }
}

fn emit_let_pat(pat: &Pat, mutable: bool) -> String {
    let m = if mutable { "mut " } else { "" };
    match pat {
        Pat::Bind(n, _) => format!("{m}{n}"),
        Pat::Tuple(xs, _) => {
            let inner = xs
                .iter()
                .map(|p| emit_let_pat(p, mutable))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
        Pat::Struct { path, fields, rest } => {
            let mut parts: Vec<String> = fields
                .iter()
                .map(|(fname, sub)| match sub {
                    None => format!("{m}{fname}"),
                    Some(p) => format!("{fname}: {}", emit_let_pat(p, mutable)),
                })
                .collect();
            if *rest {
                parts.push("..".into());
            }
            format!("{} {{ {} }}", path.join("::"), parts.join(", "))
        }
        Pat::Wild => "_".into(),
        _ => "_".into(),
    }
}

pub(super) fn emit_for_pat(pat: &Pat) -> String {
    match pat {
        Pat::Bind(n, _) => n.clone(),
        Pat::Tuple(xs, _) => {
            let inner = xs.iter().map(emit_for_pat).collect::<Vec<_>>().join(", ");
            format!("({inner})")
        }
        Pat::Wild => "_".into(),
        _ => "_".into(),
    }
}

pub(super) fn emit_pat(pat: &Pat, scrut: Option<&Ty>, prefix: &[String]) -> String {
    match pat {
        Pat::Wild => "_".into(),
        Pat::Bind(n, _) => n.clone(),
        Pat::Tuple(xs, _) => {
            let inner = xs
                .iter()
                .map(|p| emit_pat(p, None, prefix))
                .collect::<Vec<_>>()
                .join(", ");
            format!("({inner})")
        }
        Pat::Or(xs) => xs
            .iter()
            .map(|p| emit_pat(p, scrut, prefix))
            .collect::<Vec<_>>()
            .join(" | "),
        Pat::Range {
            start,
            end,
            inclusive,
        } => {
            if *inclusive {
                format!("{start}..={end}")
            } else {
                format!("{start}..{end}")
            }
        }
        Pat::Struct { path, fields, rest } => {
            let struct_path = if let Some(Ty::Named { path: tp, .. }) = scrut {
                let rel = if !prefix.is_empty() && tp.starts_with(prefix) {
                    &tp[prefix.len()..]
                } else {
                    tp.as_slice()
                };
                if rel.is_empty() {
                    path.join("::")
                } else {
                    rel.join("::")
                }
            } else {
                path.join("::")
            };
            let mut parts: Vec<String> = fields
                .iter()
                .map(|(fname, sub)| match sub {
                    None => fname.clone(),
                    Some(p) => format!("{fname}: {}", emit_pat(p, None, prefix)),
                })
                .collect();
            if *rest {
                parts.push("..".into());
            }
            format!("{struct_path} {{ {} }}", parts.join(", "))
        }
        Pat::Lit(e) => match &e.kind {
            ExprKind::Int(n) => n.to_string(),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Str(s) => {
                if scrut == Some(&Ty::String) {
                    format!("\"{}\"", escape(s))
                } else {
                    format!("String::from(\"{}\")", escape(s))
                }
            }
            _ => "_".into(),
        },
        Pat::Variant { name, fields, .. } => {
            if let Some(Ty::Union(members)) = scrut {
                let matched = members
                    .iter()
                    .find(|m| union_variant_name(m) == *name || m.korr() == *name);
                let vname = matched
                    .map(union_variant_name)
                    .unwrap_or_else(|| name.clone());
                let enum_name = qualify_union_enum(&union_rust_name(members), prefix);
                let fs = fields
                    .iter()
                    .map(|p| emit_pat(p, matched, prefix))
                    .collect::<Vec<_>>()
                    .join(", ");
                return format!("{enum_name}::{vname}({fs})");
            }
            let (enum_prefix, field_scruts): (String, Vec<Option<&Ty>>) = match scrut {
                Some(Ty::Result(ok, err)) => {
                    let inner = if name == "Ok" {
                        Some(ok.as_ref())
                    } else if name == "Err" {
                        Some(err.as_ref())
                    } else {
                        None
                    };
                    (String::new(), vec![inner])
                }
                Some(Ty::Named { path, args }) => {
                    let rel = if !prefix.is_empty() && path.starts_with(prefix) {
                        &path[prefix.len()..]
                    } else {
                        path.as_slice()
                    };
                    let pref = if rel.is_empty() {
                        String::new()
                    } else {
                        format!("{}::", rel.join("::"))
                    };
                    let inner =
                        if path.last().map(String::as_str) == Some("Option") && name == "Some" {
                            vec![args.first()]
                        } else {
                            vec![]
                        };
                    (pref, inner)
                }
                _ => (String::new(), vec![]),
            };
            if fields.is_empty() {
                format!("{enum_prefix}{name}")
            } else {
                let fs = fields
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let inner = field_scruts.get(i).copied().flatten();
                        emit_pat(p, inner, prefix)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{enum_prefix}{name}({fs})")
            }
        }
    }
}

// ============================================================================
//  ASSIGNMENT HELPERS — place stability, compound updates, and index slots
// ============================================================================

fn place_stable(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Path(_) => true,
        ExprKind::Field { expr, .. } => place_stable(expr),
        _ => false,
    }
}

fn assign_sym(op: &AssignOp) -> &'static str {
    match op {
        AssignOp::Eq => "=",
        AssignOp::Add => "+=",
        AssignOp::Sub => "-=",
        AssignOp::Mul => "*=",
        AssignOp::Div => "/=",
        AssignOp::Rem => "%=",
    }
}

// `v[i] += 1` evaluates `i` once into `korr_slot` so side-effecting index exprs aren't run twice.
fn emit_index_update(
    ck: &Checked,
    place: &Expr,
    op: &AssignOp,
    rhs: &str,
    prefix: &[String],
    views: &ViewMap,
) -> Option<String> {
    let ExprKind::Index { expr, index } = &place.kind else {
        return None;
    };
    let ty = ck.exprs.get(&place.id)?;
    let base = emit_place(ck, expr, prefix, views);
    let ix = emit_expr(ck, index, prefix, views);
    let updated = emit_int_binop(Some(ty), assign_bin(op)?, "*korr_slot", rhs)?;
    Some(format!(
        "{{ let korr_slot = &mut {base}[({ix}) as usize]; *korr_slot = {updated}; }}"
    ))
}

fn assign_bin(op: &AssignOp) -> Option<BinOp> {
    Some(match op {
        AssignOp::Add => BinOp::Add,
        AssignOp::Sub => BinOp::Sub,
        AssignOp::Mul => BinOp::Mul,
        AssignOp::Div => BinOp::Div,
        AssignOp::Rem => BinOp::Rem,
        AssignOp::Eq => return None,
    })
}

fn emit_int_update(place: &str, rhs: &str, op: &AssignOp, ty: Option<&Ty>) -> Option<String> {
    let text = emit_int_binop(ty, assign_bin(op)?, place, rhs)?;
    Some(format!("{place} = {text};"))
}
