//! Cranelift JIT for `@test` functions.
//!
//! Values are `i64` (pointers for strings, vectors, structs, enums, and results)
//! or `f64`. Host helpers are the `korr_*` symbols in `korr-rt`.

use std::cell::Cell;
use std::collections::HashMap;
use std::mem::transmute;

use cranelift::codegen::ir::MemFlagsData;
use cranelift::prelude::*;
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{default_libcall_names, FuncId, Linkage, Module};

use crate::ast::{
    self, AssignOp, BinOp, Block as AstBlock, Else, Expr, ExprKind, Pat, SelectArmKind, Stmt,
    StmtKind, UnOp,
};
use crate::check::{apply, bind_subst, Checked, FuncInfo, Ty};
use crate::diag::to_json;

// Runtime assertion helpers use a process-wide latch. Serialize execution,
// while keeping independent JIT compilation parallel, so concurrent API calls
// cannot reset or consume one another's assertion failures.
static JIT_EXECUTION: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
    static JIT_RUNTIME_TRAP: Cell<bool> = const { Cell::new(false) };
}

// ============================================================================
//  JIT ELIGIBILITY — bail out early if the program needs features we don't lower yet
// ============================================================================

fn ty_has_union(ty: &Ty) -> bool {
    match ty {
        Ty::Union(_) => true,
        Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) => ty_has_union(t),
        Ty::Result(a, b) => ty_has_union(a) || ty_has_union(b),
        Ty::Tuple(xs) => xs.iter().any(ty_has_union),
        Ty::Named { args, .. } => args.iter().any(ty_has_union),
        Ty::Fn { params, ret } => params.iter().any(ty_has_union) || ty_has_union(ret),
        Ty::Closure { params, ret } => {
            params.iter().any(ty_has_union) || ret.as_ref().is_some_and(|r| ty_has_union(r))
        }
        _ => false,
    }
}

// Unsupported constructs fall back to native compilation.
fn supports_jit(ck: &Checked) -> bool {
    if !ck.index.traits.is_empty()
        || !ck.index.impl_traits.is_empty()
        || !ck.dyn_box.is_empty()
        || !ck.try_union_lift.is_empty()
        || !ck.err_union_wrap.is_empty()
    {
        return false;
    }
    for f in &ck.index.funcs {
        if !f.generic_bounds.is_empty()
            || f.params.iter().any(|p| ty_has_union(&p.ty))
            || ty_has_union(&f.ret)
        {
            return false;
        }
        if let Some(body) = &f.body {
            if !block_jit_ok(ck, body) {
                return false;
            }
        }
    }
    true
}

fn is_jit_const_primitive(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong | Ty::Float | Ty::Bool
    )
}

fn is_jit_array_elem(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong | Ty::Float | Ty::Bool
    )
}

fn find_const_item_expr(items: &[ast::Item], expr_id: u32) -> Option<&Expr> {
    for item in items {
        match item {
            ast::Item::Const(c) if c.expr.id == expr_id => return Some(&c.expr),
            ast::Item::Mod(m) => {
                if let Some(nested) = &m.items {
                    if let Some(found) = find_const_item_expr(nested, expr_id) {
                        return Some(found);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn find_const_expr<'a>(ck: &'a Checked, p: &ast::Path) -> Option<&'a Expr> {
    if let Some(last) = p.segs.last() {
        if let Some(fact) = ck.facts.iter().find(|f| {
            !f.is_def
                && f.kind == crate::check::F_CONST
                && f.line == last.span.line
                && f.col == last.span.col
                && f.name == last.name
        }) {
            if let Some(ci) = ck.index.consts.iter().find(|c| c.fact == fact.def) {
                return find_const_item_expr(&ck.program.items, ci.expr_id);
            }
        }
    }
    let segs: Vec<&str> = p.segs.iter().map(|s| s.name.as_str()).collect();
    let ci = ck.index.consts.iter().find(|c| {
        let cp: Vec<&str> = c.path.iter().map(String::as_str).collect();
        cp == segs || (segs.len() == 1 && cp.last() == Some(&segs[0]))
    })?;
    find_const_item_expr(&ck.program.items, ci.expr_id)
}

fn block_jit_ok(ck: &Checked, b: &AstBlock) -> bool {
    b.stmts.iter().all(|s| stmt_jit_ok(ck, s))
}

fn stmt_jit_ok(ck: &Checked, s: &Stmt) -> bool {
    match &s.kind {
        StmtKind::Let { pat, init, .. } => matches!(pat, Pat::Bind(_, _)) && expr_jit_ok(ck, init),
        StmtKind::Const { expr, .. } => {
            ck.exprs.get(&expr.id).is_some_and(is_jit_const_primitive) && expr_jit_ok(ck, expr)
        }
        StmtKind::Defer(expr) => expr_jit_ok(ck, expr),
        StmtKind::Unsafe { .. } | StmtKind::Select { .. } => false,
        StmtKind::Return(e) | StmtKind::Expr(e) => expr_jit_ok(ck, e),
        StmtKind::While { cond, body } => expr_jit_ok(ck, cond) && block_jit_ok(ck, body),
        StmtKind::Loop { body } => block_jit_ok(ck, body),
        StmtKind::For {
            start,
            end,
            parallel,
            body,
            ..
        } => {
            parallel.is_none()
                && expr_jit_ok(ck, start)
                && expr_jit_ok(ck, end)
                && block_jit_ok(ck, body)
        }
        StmtKind::ForIn { pat, iter, body } => {
            matches!(pat, Pat::Bind(_, _) | Pat::Wild)
                && matches!(
                    ck.exprs.get(&iter.id),
                    Some(Ty::Vec(elem)) if ty_jit_ok(elem)
                )
                && expr_jit_ok(ck, iter)
                && block_jit_ok(ck, body)
        }
        StmtKind::Break | StmtKind::Continue => true,
        StmtKind::If { cond, then, els } => {
            expr_jit_ok(ck, cond)
                && block_jit_ok(ck, then)
                && match els {
                    None => true,
                    Some(Else::Block(b)) => block_jit_ok(ck, b),
                    Some(Else::If(inner)) => stmt_jit_ok(ck, inner),
                }
        }
        StmtKind::Assign { place, op, expr } => {
            // Writable binding reassignment requires caller-slot writeback.
            // Heap field/index mutation is supported; rebinding an alias is not.
            !(matches!(place.kind, ExprKind::Path(_))
                && ck.place_mode.get(&place.id) == Some(&ast::Mode::W))
                && (*op == AssignOp::Eq
                    || !matches!(ck.exprs.get(&place.id), Some(Ty::Array(_, _))))
                && expr_jit_ok(ck, place)
                && expr_jit_ok(ck, expr)
        }
    }
}

fn is_jit_lit_pat_expr(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Float(_) | ExprKind::Str(_) => true,
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => matches!(expr.kind, ExprKind::Int(_) | ExprKind::Float(_)),
        _ => false,
    }
}

fn pat_jit_ok(pat: &Pat) -> bool {
    match pat {
        Pat::Wild | Pat::Bind(_, _) => true,
        Pat::Lit(e) => is_jit_lit_pat_expr(e),
        Pat::Variant { fields, .. } => fields.len() <= 1 && fields.iter().all(pat_jit_ok),
        Pat::Tuple(_, _) | Pat::Or(_) | Pat::Range { .. } | Pat::Struct { .. } => false,
    }
}

fn ty_jit_ok(ty: &Ty) -> bool {
    match ty {
        Ty::Unit
        | Ty::Never
        | Ty::Bool
        | Ty::Int
        | Ty::Long
        | Ty::Uint
        | Ty::Ulong
        | Ty::Float
        | Ty::String
        | Ty::Param(_) => true,
        Ty::Vec(elem) => ty_jit_ok(elem),
        Ty::Array(elem, _) => is_jit_array_elem(elem),
        Ty::Result(ok, err) => {
            (matches!(ok.as_ref(), Ty::Infer) || ty_jit_ok(ok))
                && (matches!(err.as_ref(), Ty::Infer) || ty_jit_ok(err))
        }
        Ty::Named { path, args } => match path.last().map(String::as_str) {
            Some(
                "HashSet" | "TcpListener" | "TcpStream" | "UdpSocket" | "HttpResponse" | "Handle"
                | "Sender" | "Receiver",
            ) => false,
            Some("HashMap") => supported_map(ty),
            Some("Option") => args.iter().all(|a| matches!(a, Ty::Infer) || ty_jit_ok(a)),
            _ => args.iter().all(ty_jit_ok),
        },
        Ty::Union(_)
        | Ty::Tuple(_)
        | Ty::Iter(_)
        | Ty::Closure { .. }
        | Ty::Fn { .. }
        | Ty::Byte
        | Ty::Json
        | Ty::Dyn(_)
        | Ty::Ptr { .. }
        | Ty::Infer => false,
    }
}

fn is_jit_interp_ty(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::String | Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong | Ty::Float | Ty::Bool
    )
}

fn is_jit_eq_ty(ty: &Ty) -> bool {
    match ty {
        t if is_jit_const_primitive(t) || matches!(t, Ty::String) => true,
        Ty::Result(ok, err) => is_jit_eq_ty(ok) && is_jit_eq_ty(err),
        Ty::Named { path, args } if path.last().map(String::as_str) == Some("Option") => {
            args.iter().all(is_jit_eq_ty)
        }
        _ => false,
    }
}

fn expr_jit_ok(ck: &Checked, e: &Expr) -> bool {
    expr_jit_ok_seen(ck, e, &mut Vec::new())
}

fn expr_jit_ok_seen(ck: &Checked, e: &Expr, seen: &mut Vec<u32>) -> bool {
    if let Some(ty) = ck.exprs.get(&e.id) {
        if !ty_jit_ok(ty) {
            return false;
        }
    }
    match &e.kind {
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_) => true,
        ExprKind::Path(p) => {
            if let Some(cref) = ck.resolved_consts.get(&e.id) {
                if !ck.exprs.get(&e.id).is_some_and(is_jit_const_primitive) {
                    return false;
                }
                if cref.local_id.is_some() {
                    return true;
                }
                let Some(cexpr) = find_const_expr(ck, p) else {
                    return false;
                };
                if seen.contains(&cexpr.id) {
                    return false;
                }
                seen.push(cexpr.id);
                let ok = expr_jit_ok_seen(ck, cexpr, seen);
                seen.pop();
                return ok;
            }
            true
        }
        ExprKind::Try(expr) => !ck.try_coerce.contains(&e.id) && expr_jit_ok_seen(ck, expr, seen),
        ExprKind::Unary { expr, .. } | ExprKind::Cast { expr, .. } => {
            expr_jit_ok_seen(ck, expr, seen)
        }
        ExprKind::Binary { op, left, right } => {
            let comparison_supported = match op {
                BinOp::Eq | BinOp::Ne => ck.exprs.get(&left.id).is_some_and(is_jit_eq_ty),
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => ck
                    .exprs
                    .get(&left.id)
                    .is_some_and(|ty| ty.numeric() || *ty == Ty::Bool),
                _ => true,
            };
            comparison_supported
                && !matches!(ck.exprs.get(&e.id), Some(Ty::Array(_, _)))
                && expr_jit_ok_seen(ck, left, seen)
                && expr_jit_ok_seen(ck, right, seen)
        }
        ExprKind::Field { expr, .. } => expr_jit_ok_seen(ck, expr, seen),
        ExprKind::Index { expr, index } => {
            let recv_ok = match ck.exprs.get(&expr.id) {
                Some(Ty::Vec(elem)) => ck.index.is_copy(elem) || **elem == Ty::String,
                Some(Ty::Array(elem, _)) => is_jit_array_elem(elem),
                _ => false,
            };
            recv_ok && expr_jit_ok_seen(ck, expr, seen) && expr_jit_ok_seen(ck, index, seen)
        }
        ExprKind::Struct { fields, base, .. } => {
            base.is_none() && fields.iter().all(|(_, v)| expr_jit_ok_seen(ck, v, seen))
        }
        ExprKind::Match { expr, arms } => {
            expr_jit_ok_seen(ck, expr, seen)
                && arms.iter().all(|a| {
                    pat_jit_ok(&a.pat)
                        && match &a.block {
                            Some(b) => block_jit_ok(ck, b),
                            None => expr_jit_ok_seen(ck, &a.expr, seen),
                        }
                        && a.guard
                            .as_ref()
                            .is_none_or(|g| expr_jit_ok_seen(ck, g, seen))
                })
        }
        ExprKind::Interp(parts) => parts.iter().all(|part| match part {
            crate::ast::InterpPart::Lit(_) => true,
            crate::ast::InterpPart::Hole(h) => {
                ck.exprs.get(&h.id).is_some_and(is_jit_interp_ty) && expr_jit_ok_seen(ck, h, seen)
            }
        }),
        ExprKind::Call { callee, args, .. } => {
            if ck.trait_calls.contains_key(&e.id) {
                return false;
            }
            let args = ck
                .resolved_calls
                .get(&e.id)
                .map(Vec::as_slice)
                .unwrap_or(args);
            if let ExprKind::Path(p) = &callee.kind {
                let names: Vec<_> = p.segs.iter().map(|s| s.name.as_str()).collect();
                let known = match names.as_slice() {
                    ["assert_eq"] => {
                        args.len() == 2 && ck.exprs.get(&args[0].id).is_some_and(is_jit_eq_ty)
                    }
                    ["print" | "println"] => match args {
                        [] => true,
                        [arg] => ck.exprs.get(&arg.id).is_some_and(is_jit_interp_ty),
                        _ => false,
                    },
                    ["assert" | "Ok" | "Err" | "Some"]
                    | ["Option", "Some"]
                    | ["Vec" | "HashMap", "new"] => true,
                    _ => {
                        if let Some(&id) = ck.resolved_funcs.get(&callee.id) {
                            let func = &ck.index.funcs[id];
                            !is_method(ck, func)
                                && matches!(func.abi.as_deref(), None | Some("C"))
                                && !(func.abi.is_some()
                                    && func.params.iter().any(|param| param.mode == ast::Mode::W))
                        } else if let Some(Ty::Named { path, .. }) = ck.exprs.get(&e.id) {
                            ck.index.enums.iter().any(|en| {
                                en.path == *path
                                    && en.variants.iter().any(|(name, fields)| {
                                        Some(name.as_str()) == names.last().copied()
                                            && fields.len() <= 1
                                    })
                            })
                        } else {
                            false
                        }
                    }
                };
                return known && args.iter().all(|arg| expr_jit_ok_seen(ck, arg, seen));
            }
            if let ExprKind::Field { expr, name, .. } = &callee.kind {
                if !method_jit_ok(ck, expr, name) {
                    return false;
                }
                return expr_jit_ok_seen(ck, expr, seen)
                    && args.iter().all(|a| expr_jit_ok_seen(ck, a, seen));
            }
            expr_jit_ok_seen(ck, callee, seen) && args.iter().all(|a| expr_jit_ok_seen(ck, a, seen))
        }
        ExprKind::List(items) => {
            let elem_ok = match ck.exprs.get(&e.id) {
                Some(Ty::Array(elem, _)) => is_jit_array_elem(elem),
                Some(Ty::Vec(elem)) => ty_jit_ok(elem),
                _ => false,
            };
            elem_ok && items.iter().all(|it| expr_jit_ok_seen(ck, it, seen))
        }
        ExprKind::Repeat { value, count } => {
            matches!(
                ck.exprs.get(&e.id),
                Some(Ty::Array(elem, _)) if is_jit_array_elem(elem)
            ) && expr_jit_ok_seen(ck, value, seen)
                && expr_jit_ok_seen(ck, count, seen)
        }
        ExprKind::If(_)
        | ExprKind::Closure { .. }
        | ExprKind::Tuple(_)
        | ExprKind::Map(_)
        | ExprKind::Coalesce { .. }
        | ExprKind::Let { .. }
        | ExprKind::Range { .. }
        | ExprKind::ListComp { .. } => false,
    }
}

// HashMap<String|Int|Long, Int|Long> is the sweet spot we can lower cleanly.
fn hashmap_args(ty: &Ty) -> Option<&[Ty]> {
    match ty {
        Ty::Named { path, args }
            if path.last().map(String::as_str) == Some("HashMap") && args.len() == 2 =>
        {
            Some(args)
        }
        _ => None,
    }
}

fn map_key_is_str(ty: &Ty) -> Option<bool> {
    let args = hashmap_args(ty)?;
    if !matches!(args[1], Ty::Int | Ty::Long) {
        return None;
    }
    match &args[0] {
        Ty::String => Some(true),
        Ty::Int | Ty::Long => Some(false),
        _ => None,
    }
}

fn supported_map(ty: &Ty) -> bool {
    map_key_is_str(ty).is_some()
}

fn method_jit_ok(ck: &Checked, recv: &Expr, name: &str) -> bool {
    if matches!(name, "spawn" | "channel") {
        return false;
    }
    match ck.exprs.get(&recv.id) {
        Some(Ty::String) => matches!(
            name,
            "len"
                | "is_empty"
                | "contains"
                | "starts_with"
                | "ends_with"
                | "trim"
                | "to_upper"
                | "to_lower"
        ),
        Some(Ty::Vec(elem)) => {
            matches!(name, "push" | "pop" | "len" | "is_empty" | "get" | "set")
                && (name != "get" || ck.index.is_copy(elem) || **elem == Ty::String)
        }
        Some(Ty::Result(_, _)) => matches!(name, "is_ok" | "is_err" | "unwrap_or"),
        Some(Ty::Json) => false,
        Some(ty @ Ty::Named { path, .. }) if path.last().map(String::as_str) == Some("HashMap") => {
            supported_map(ty)
                && matches!(name, "insert" | "get" | "contains_key" | "remove" | "len")
        }
        Some(Ty::Named { path, .. }) if path.last().map(String::as_str) == Some("Option") => {
            matches!(name, "is_some" | "is_none" | "unwrap_or")
        }
        Some(Ty::Named { path, .. })
            if matches!(
                path.last().map(String::as_str),
                Some(
                    "HashSet"
                        | "TcpListener"
                        | "TcpStream"
                        | "UdpSocket"
                        | "HttpResponse"
                        | "Handle"
                        | "Sender"
                        | "Receiver"
                )
            ) =>
        {
            false
        }
        Some(t) if *t == Ty::Float || t.numeric() => false,
        Some(Ty::Array(elem, _)) => is_jit_array_elem(elem) && name == "len",
        Some(Ty::Param(_)) => false,
        _ => false,
    }
}

// ============================================================================
//  JIT ENTRYPOINT & MODULE SETUP — compile @test functions and run them in-process
// ============================================================================

fn test_selected(func: &FuncInfo, only: Option<&str>) -> bool {
    func.test && only.is_none_or(|name| func.path.last().map(String::as_str) == Some(name))
}

pub(crate) fn run_tests(ck: &Checked, only: Option<&str>) -> Result<(), String> {
    if !ck.errors.is_empty() {
        return Err(to_json(&ck.errors));
    }
    if only.is_some_and(|name| {
        !ck.index
            .funcs
            .iter()
            .any(|f| f.test && f.path.last().map(String::as_str) == Some(name))
    }) {
        return Err(format!("no test {}", only.unwrap_or("")));
    }
    if !supports_jit(ck) {
        return Err("JIT_FALLBACK".into());
    }
    // Non-PIC + no colocated libcalls keeps JIT relocations simple on all hosts.
    let mut flag_builder = settings::builder();
    flag_builder
        .set("use_colocated_libcalls", "false")
        .expect("flag");
    flag_builder.set("is_pic", "false").expect("flag");
    let isa = cranelift_native::builder()
        .expect("host")
        .finish(settings::Flags::new(flag_builder))
        .expect("isa");
    let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
    register_hosts(&mut builder);
    let mut module = JITModule::new(builder);

    let mut jobs: Vec<Job> = Vec::new();
    for func in ck.index.funcs.iter().filter(|f| test_selected(f, only)) {
        discover(ck, func, &HashMap::new(), &mut jobs);
    }
    let mut ctx = module.make_context();
    let mut func_ctx = FunctionBuilderContext::new();
    let mut ids: HashMap<String, FuncId> = HashMap::new();
    let mut imports: HashMap<String, FuncId> = HashMap::new();
    declare_imports(ck, &mut module, &mut imports);
    for job in &jobs {
        let func = &ck.index.funcs[job.func];
        let sig = signature_of(&mut module, func, &job.subst);
        let id = module
            .declare_function(&job.key, Linkage::Local, &sig)
            .map_err(|e| e.to_string())?;
        ids.insert(job.key.clone(), id);
    }
    for job in &jobs {
        define_job(
            &mut module,
            &mut ctx,
            &mut func_ctx,
            ck,
            job,
            &ids,
            &imports,
        )?;
    }
    module.finalize_definitions().map_err(|e| e.to_string())?;

    let _execution = JIT_EXECUTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for func in ck.index.funcs.iter().filter(|f| test_selected(f, only)) {
        let key = job_key(func, &HashMap::new());
        let id = ids[&key];
        let ptr = module.get_finalized_function(id);
        korr_rt::reset_assert();
        JIT_RUNTIME_TRAP.with(|trap| trap.set(false));
        // SAFETY: `ptr` was just finalized by Cranelift with a `() -> ()` C signature.
        let code: extern "C" fn() = unsafe { transmute(ptr) };
        code();
        if korr_rt::assert_failed() {
            let failure = format!("assert failed in {}", func.path.last().unwrap());
            return if JIT_RUNTIME_TRAP.with(Cell::get) {
                Err(format!("RUNTIME_TRAP: {failure} (index out of bounds)"))
            } else {
                Err(failure)
            };
        }
    }
    Ok(())
}

// ============================================================================
//  MONOMORPHIZATION & CALL DISCOVERY — chase reachable callees and specialize generics
// ============================================================================

/// One concrete specialization of a Korr function to compile into the JIT module.
struct Job {
    key: String,
    func: usize,
    subst: HashMap<String, Ty>,
}

fn is_method(ck: &Checked, func: &FuncInfo) -> bool {
    let Some(parent) = func.path.get(func.path.len().wrapping_sub(2)) else {
        return false;
    };
    ck.index
        .structs
        .iter()
        .any(|s| s.path.last() == Some(parent))
        || ck.index.enums.iter().any(|e| e.path.last() == Some(parent))
}

// Canonical mangled key (`foo::bar[T=Int,U=String]`) so each generic instantiation
// gets compiled once and deduplicated across the call graph.
fn job_key(func: &FuncInfo, subst: &HashMap<String, Ty>) -> String {
    let mut parts: Vec<_> = subst
        .iter()
        .map(|(k, v)| format!("{k}={}", v.korr()))
        .collect();
    parts.sort();
    format!("{}[{}]", func.path.join("::"), parts.join(","))
}

fn discover(ck: &Checked, func: &FuncInfo, subst: &HashMap<String, Ty>, jobs: &mut Vec<Job>) {
    let key = job_key(func, subst);
    if jobs.iter().any(|j| j.key == key) {
        return;
    }
    let idx = ck
        .index
        .funcs
        .iter()
        .position(|f| f.path == func.path)
        .unwrap();
    jobs.push(Job {
        key,
        func: idx,
        subst: subst.clone(),
    });
    let Some(body) = &func.body else {
        return;
    };
    let mut more: Vec<(usize, HashMap<String, Ty>)> = Vec::new();
    walk_block(ck, body, subst, &mut more);
    for (id, sub) in more {
        discover(ck, &ck.index.funcs[id], &sub, jobs);
    }
}

fn walk_block(
    ck: &Checked,
    b: &ast::Block,
    subst: &HashMap<String, Ty>,
    out: &mut Vec<(usize, HashMap<String, Ty>)>,
) {
    for s in &b.stmts {
        walk_stmt(ck, s, subst, out);
    }
}

fn walk_stmt(
    ck: &Checked,
    s: &Stmt,
    subst: &HashMap<String, Ty>,
    out: &mut Vec<(usize, HashMap<String, Ty>)>,
) {
    match &s.kind {
        StmtKind::Let { init, .. } => walk_expr(ck, init, subst, out),
        StmtKind::Const { expr, .. } | StmtKind::Defer(expr) => walk_expr(ck, expr, subst, out),
        StmtKind::Return(e) | StmtKind::Expr(e) => walk_expr(ck, e, subst, out),
        StmtKind::While { cond, body } => {
            walk_expr(ck, cond, subst, out);
            walk_block(ck, body, subst, out);
        }
        StmtKind::Loop { body } | StmtKind::Unsafe { body } => walk_block(ck, body, subst, out),
        StmtKind::For {
            start, end, body, ..
        } => {
            walk_expr(ck, start, subst, out);
            walk_expr(ck, end, subst, out);
            walk_block(ck, body, subst, out);
        }
        StmtKind::Break | StmtKind::Continue => {}
        StmtKind::If { cond, then, els } => {
            walk_expr(ck, cond, subst, out);
            walk_block(ck, then, subst, out);
            match els {
                Some(Else::Block(b)) => walk_block(ck, b, subst, out),
                Some(Else::If(s)) => walk_stmt(ck, s, subst, out),
                None => {}
            }
        }
        StmtKind::Assign { place, expr, .. } => {
            walk_expr(ck, place, subst, out);
            walk_expr(ck, expr, subst, out);
        }
        StmtKind::ForIn { iter, body, .. } => {
            walk_expr(ck, iter, subst, out);
            walk_block(ck, body, subst, out);
        }
        StmtKind::Select { arms } => {
            for arm in arms {
                match &arm.kind {
                    SelectArmKind::Recv { channel, .. } => walk_expr(ck, channel, subst, out),
                    SelectArmKind::Timeout(ms) => walk_expr(ck, ms, subst, out),
                }
                walk_block(ck, &arm.body, subst, out);
            }
        }
    }
}

fn walk_expr(
    ck: &Checked,
    e: &Expr,
    subst: &HashMap<String, Ty>,
    out: &mut Vec<(usize, HashMap<String, Ty>)>,
) {
    match &e.kind {
        ExprKind::Call { callee, args, .. } => {
            let args = ck
                .resolved_calls
                .get(&e.id)
                .map(Vec::as_slice)
                .unwrap_or(args);
            if let Some((id, sub)) = call_target(ck, callee, args, subst) {
                out.push((id, sub));
            }
            walk_expr(ck, callee, subst, out);
            for a in args {
                walk_expr(ck, a, subst, out);
            }
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::Field { expr, .. }
        | ExprKind::Cast { expr, .. } => {
            walk_expr(ck, expr, subst, out);
        }
        ExprKind::Index { expr, index } => {
            walk_expr(ck, expr, subst, out);
            walk_expr(ck, index, subst, out);
        }
        ExprKind::Binary { left, right, .. } => {
            walk_expr(ck, left, subst, out);
            walk_expr(ck, right, subst, out);
        }
        ExprKind::Struct { fields, base, .. } => {
            for (_, v) in fields {
                walk_expr(ck, v, subst, out);
            }
            if let Some(b) = base {
                walk_expr(ck, b, subst, out);
            }
        }
        ExprKind::Match { expr, arms } => {
            walk_expr(ck, expr, subst, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    walk_expr(ck, g, subst, out);
                }
                walk_expr(ck, &arm.expr, subst, out);
                if let Some(b) = &arm.block {
                    walk_block(ck, b, subst, out);
                }
            }
        }
        ExprKind::Path(p) => {
            if let Some(cref) = ck.resolved_consts.get(&e.id) {
                if cref.local_id.is_none() {
                    if let Some(cexpr) = find_const_expr(ck, p) {
                        walk_expr(ck, cexpr, subst, out);
                    }
                }
            }
        }
        ExprKind::List(items) => {
            for it in items {
                walk_expr(ck, it, subst, out);
            }
        }
        ExprKind::ListComp {
            expr, iter, cond, ..
        } => {
            walk_expr(ck, iter, subst, out);
            if let Some(c) = cond {
                walk_expr(ck, c, subst, out);
            }
            walk_expr(ck, expr, subst, out);
        }
        ExprKind::Repeat { value, count } => {
            walk_expr(ck, value, subst, out);
            walk_expr(ck, count, subst, out);
        }
        ExprKind::Interp(parts) => {
            for part in parts {
                if let crate::ast::InterpPart::Hole(h) = part {
                    walk_expr(ck, h, subst, out);
                }
            }
        }
        _ => {}
    }
}

fn call_target(
    ck: &Checked,
    callee: &Expr,
    args: &[Expr],
    subst: &HashMap<String, Ty>,
) -> Option<(usize, HashMap<String, Ty>)> {
    let id = *ck.resolved_funcs.get(&callee.id)?;
    let func = &ck.index.funcs[id];
    if func.abi.is_some() || is_method(ck, func) {
        return None;
    }
    let mut sub = HashMap::new();
    for (param, arg) in func.params.iter().zip(args) {
        if let Some(got) = ck.exprs.get(&arg.id) {
            bind_subst(&param.ty, &apply(got, subst), &mut sub);
        }
    }
    Some((id, sub))
}

// ============================================================================
//  FUNCTION SIGNATURES & IR CONTEXT — lower one specialized function into Cranelift IR
// ============================================================================

fn signature_of(module: &mut JITModule, func: &FuncInfo, subst: &HashMap<String, Ty>) -> Signature {
    let mut sig = module.make_signature();
    for p in &func.params {
        let ty = apply(&p.ty, subst);
        sig.params.push(AbiParam::new(cl_ty(&ty)));
    }
    let ret = apply(&func.ret, subst);
    if !matches!(ret, Ty::Unit) {
        sig.returns.push(AbiParam::new(cl_ty(&ret)));
    }
    sig
}

// Everything that isn't a float rides in an `i64` (ints, bools, and heap pointers).
fn cl_ty(ty: &Ty) -> Type {
    if matches!(ty, Ty::Float) {
        types::F64
    } else {
        types::I64
    }
}

fn define_job(
    module: &mut JITModule,
    ctx: &mut cranelift::codegen::Context,
    func_ctx: &mut FunctionBuilderContext,
    ck: &Checked,
    job: &Job,
    ids: &HashMap<String, FuncId>,
    imports: &HashMap<String, FuncId>,
) -> Result<(), String> {
    let func = &ck.index.funcs[job.func];
    let sig = signature_of(module, func, &job.subst);
    let id = ids[&job.key];
    ctx.func.signature = sig;
    ctx.func.name = cranelift::codegen::ir::UserFuncName::user(0, job.func as u32);
    let cfg = module.target_config();
    {
        let mut bcx = FunctionBuilder::new(&mut ctx.func, func_ctx);
        let entry = bcx.create_block();
        bcx.append_block_params_for_function_params(entry);
        bcx.switch_to_block(entry);
        let params = bcx.block_params(entry).to_vec();
        let mut env = Env {
            ck,
            subst: &job.subst,
            ids,
            imports,
            locals: HashMap::new(),
            const_vars: HashMap::new(),
            loops: Vec::new(),
            defers: Vec::new(),
        };
        for (p, val) in func.params.iter().zip(params) {
            let ty = apply(&p.ty, &job.subst);
            let val = if p.mode == ast::Mode::Own {
                if let Ty::Array(elem, n) = &ty {
                    clone_array(module, &mut bcx, &mut env, val, elem, *n)
                } else {
                    val
                }
            } else {
                val
            };
            let val = if p.mode != ast::Mode::W && matches!(ty, Ty::Named { .. }) {
                copy_value(module, &mut bcx, &mut env, val, &ty)
            } else {
                val
            };
            let var = bcx.declare_var(cl_ty(&ty));
            bcx.def_var(var, val);
            env.locals.insert(p.name.clone(), var);
        }
        let tail = gen_block(
            module,
            &mut bcx,
            &mut env,
            func.body.as_ref().unwrap(),
            !matches!(func.ret, Ty::Unit),
        );
        if !terminated(&bcx) {
            match tail {
                Some(v) => {
                    bcx.ins().return_(&[v]);
                }
                None => {
                    bcx.ins().return_(&[]);
                }
            }
        }
        bcx.seal_all_blocks();
        bcx.finalize(cfg);
    }
    module
        .define_function(id, ctx)
        .map_err(|e| format!("{e:?}"))?;
    module.clear_context(ctx);
    Ok(())
}

/// Per-function lowering state: type substitutions, symbol tables, locals, and active loop/defer stacks.
struct Env<'a> {
    ck: &'a Checked,
    subst: &'a HashMap<String, Ty>,
    ids: &'a HashMap<String, FuncId>,
    imports: &'a HashMap<String, FuncId>,
    locals: HashMap<String, Variable>,
    const_vars: HashMap<u32, Variable>,
    /// Stack of `(continue_target, break_target, defer_depth)` for enclosing loops.
    loops: Vec<(Block, Block, usize)>,
    /// Per-block stack of deferred expressions (emitted LIFO on exit/return/break/continue).
    defers: Vec<Vec<Expr>>,
}

// ============================================================================
//  STATEMENTS & CONTROL FLOW — loops, branches, assignments, and block exits
// ============================================================================

fn emit_defer_frame(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    frame: &[Expr],
) {
    for expr in frame.iter().rev() {
        if terminated(bcx) {
            break;
        }
        let _ = gen_expr(module, bcx, env, expr);
    }
}

fn emit_defers_down_to(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    min_depth: usize,
) {
    let frames: Vec<Vec<Expr>> = env.defers[min_depth..].to_vec();
    for frame in frames.iter().rev() {
        emit_defer_frame(module, bcx, env, frame);
    }
}

fn gen_block(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    block: &ast::Block,
    value: bool,
) -> Option<Value> {
    let saved_locals = env.locals.clone();
    let saved_consts = env.const_vars.clone();
    env.defers.push(Vec::new());
    let last = block.stmts.len().saturating_sub(1);
    let mut tail = None;
    for (i, stmt) in block.stmts.iter().enumerate() {
        if terminated(bcx) {
            break;
        }
        tail = gen_stmt(module, bcx, env, stmt, value && i == last);
    }
    let frame = env.defers.pop().unwrap_or_default();
    if !terminated(bcx) {
        emit_defer_frame(module, bcx, env, &frame);
    }
    env.locals = saved_locals;
    env.const_vars = saved_consts;
    tail
}

fn gen_stmt(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    stmt: &Stmt,
    tail: bool,
) -> Option<Value> {
    match &stmt.kind {
        StmtKind::Let {
            pat, init, mode, ..
        } => {
            if let Pat::Bind(name, _) = pat {
                let ty = expr_ty(env, init);
                let var = bcx.declare_var(cl_ty(&ty));
                let mut v = gen_expr(module, bcx, env, init);
                if let Ty::Array(elem, n) = &ty {
                    if !matches!(
                        init.kind,
                        ExprKind::List(_) | ExprKind::Repeat { .. } | ExprKind::Call { .. }
                    ) {
                        v = clone_array(module, bcx, env, v, elem, *n);
                    }
                }
                if *mode != Some(ast::Mode::W) && matches!(ty, Ty::Named { .. }) {
                    v = copy_value(module, bcx, env, v, &ty);
                }
                bcx.def_var(var, v);
                env.locals.insert(name.clone(), var);
            }
            None
        }
        StmtKind::Const { name, expr, .. } => {
            let ty = expr_ty(env, expr);
            let var = bcx.declare_var(cl_ty(&ty));
            let v = gen_expr(module, bcx, env, expr);
            bcx.def_var(var, v);
            env.const_vars.insert(expr.id, var);
            env.locals.insert(name.clone(), var);
            None
        }
        StmtKind::Defer(expr) => {
            if let Some(frame) = env.defers.last_mut() {
                frame.push(expr.clone());
            }
            None
        }
        StmtKind::Return(e) => {
            let raw = gen_expr(module, bcx, env, e);
            let v = copy_value(module, bcx, env, raw, &expr_ty(env, e));
            let is_unit = matches!(expr_ty(env, e), Ty::Unit);
            emit_defers_down_to(module, bcx, env, 0);
            if !terminated(bcx) {
                if is_unit {
                    bcx.ins().return_(&[]);
                } else {
                    bcx.ins().return_(&[v]);
                }
            }
            None
        }
        StmtKind::Assign { place, op, expr } => {
            let mut rhs = gen_expr(module, bcx, env, expr);
            let ty = expr_ty(env, place);
            let v = match op {
                AssignOp::Eq => {
                    if let Ty::Array(elem, n) = &ty {
                        if !matches!(
                            expr.kind,
                            ExprKind::List(_) | ExprKind::Repeat { .. } | ExprKind::Call { .. }
                        ) {
                            rhs = clone_array(module, bcx, env, rhs, elem, *n);
                        }
                    }
                    if matches!(ty, Ty::Named { .. }) {
                        rhs = copy_value(module, bcx, env, rhs, &ty);
                    }
                    rhs
                }
                AssignOp::Add => {
                    let cur = gen_expr(module, bcx, env, place);
                    num_bin(module, bcx, env, BinOp::Add, cur, rhs, &ty)
                }
                AssignOp::Sub => {
                    let cur = gen_expr(module, bcx, env, place);
                    num_bin(module, bcx, env, BinOp::Sub, cur, rhs, &ty)
                }
                AssignOp::Mul => {
                    let cur = gen_expr(module, bcx, env, place);
                    num_bin(module, bcx, env, BinOp::Mul, cur, rhs, &ty)
                }
                AssignOp::Div => {
                    let cur = gen_expr(module, bcx, env, place);
                    num_bin(module, bcx, env, BinOp::Div, cur, rhs, &ty)
                }
                AssignOp::Rem => {
                    let cur = gen_expr(module, bcx, env, place);
                    num_bin(module, bcx, env, BinOp::Rem, cur, rhs, &ty)
                }
            };
            gen_store(module, bcx, env, place, v);
            None
        }
        StmtKind::ForIn { pat, iter, body } => {
            let elem_ty = match expr_ty(env, iter) {
                Ty::Vec(t) => *t,
                _ => Ty::Int,
            };
            let vec_ptr = gen_expr(module, bcx, env, iter);
            let len_v = call_import(module, bcx, env, "korr_vec_len", &[vec_ptr]);
            let idx_var = bcx.declare_var(types::I64);
            let zero = bcx.ins().iconst(types::I64, 0);
            bcx.def_var(idx_var, zero);
            let header = bcx.create_block();
            let body_bb = bcx.create_block();
            let step = bcx.create_block();
            let exit_bb = bcx.create_block();
            bcx.ins().jump(header, &[]);
            bcx.switch_to_block(header);
            let iv = bcx.use_var(idx_var);
            let cond = bcx.ins().icmp(IntCC::SignedLessThan, iv, len_v);
            bcx.ins().brif(cond, body_bb, &[], exit_bb, &[]);
            bcx.switch_to_block(body_bb);
            let saved_locals = env.locals.clone();
            if let Pat::Bind(name, _) = pat {
                let iv_b = bcx.use_var(idx_var);
                let raw = call_import(module, bcx, env, "korr_vec_get_i64", &[vec_ptr, iv_b]);
                let elem_v = unpack_vec_elem(bcx, raw, &elem_ty);
                let var = bcx.declare_var(cl_ty(&elem_ty));
                bcx.def_var(var, elem_v);
                env.locals.insert(name.clone(), var);
            }
            env.loops.push((step, exit_bb, env.defers.len()));
            let _ = gen_block(module, bcx, env, body, false);
            env.loops.pop();
            env.locals = saved_locals;
            if !terminated(bcx) {
                bcx.ins().jump(step, &[]);
            }
            bcx.switch_to_block(step);
            let cur = bcx.use_var(idx_var);
            let one = bcx.ins().iconst(types::I64, 1);
            let next = bcx.ins().iadd(cur, one);
            bcx.def_var(idx_var, next);
            bcx.ins().jump(header, &[]);
            bcx.switch_to_block(exit_bb);
            None
        }
        StmtKind::Break => {
            if let Some((_, exit_bb, defer_depth)) = env.loops.last().copied() {
                emit_defers_down_to(module, bcx, env, defer_depth);
                if !terminated(bcx) {
                    bcx.ins().jump(exit_bb, &[]);
                }
            }
            None
        }
        StmtKind::Continue => {
            if let Some((step, _, defer_depth)) = env.loops.last().copied() {
                emit_defers_down_to(module, bcx, env, defer_depth);
                if !terminated(bcx) {
                    bcx.ins().jump(step, &[]);
                }
            }
            None
        }
        StmtKind::For {
            name,
            start,
            end,
            inclusive,
            body,
            ..
        } => {
            let saved_locals = env.locals.clone();
            // Classic 4-block loop: header (bounds check) -> body -> step (i += 1) -> exit.
            // `continue` jumps to `step` so the induction variable still increments.
            let s = gen_expr(module, bcx, env, start);
            let end_v = gen_expr(module, bcx, env, end);
            let var = bcx.declare_var(types::I64);
            bcx.def_var(var, s);
            env.locals.insert(name.clone(), var);
            let header = bcx.create_block();
            let body_bb = bcx.create_block();
            let step = bcx.create_block();
            let exit_bb = bcx.create_block();
            bcx.ins().jump(header, &[]);
            bcx.switch_to_block(header);
            let iv = bcx.use_var(var);
            let cc = if *inclusive {
                IntCC::SignedLessThanOrEqual
            } else {
                IntCC::SignedLessThan
            };
            let flag = cmp_i(bcx, cc, iv, end_v);
            let cond = truth(bcx, flag);
            bcx.ins().brif(cond, body_bb, &[], exit_bb, &[]);
            bcx.switch_to_block(body_bb);
            env.loops.push((step, exit_bb, env.defers.len()));
            let _ = gen_block(module, bcx, env, body, false);
            env.loops.pop();
            if !terminated(bcx) {
                bcx.ins().jump(step, &[]);
            }
            bcx.switch_to_block(step);
            let cur = bcx.use_var(var);
            let one = bcx.ins().iconst(types::I64, 1);
            let next = bcx.ins().iadd(cur, one);
            bcx.def_var(var, next);
            bcx.ins().jump(header, &[]);
            bcx.switch_to_block(exit_bb);
            env.locals = saved_locals;
            None
        }
        StmtKind::While { cond, body } => {
            let header = bcx.create_block();
            let body_bb = bcx.create_block();
            let exit_bb = bcx.create_block();
            bcx.ins().jump(header, &[]);
            bcx.switch_to_block(header);
            let raw = gen_expr(module, bcx, env, cond);
            let c = truth(bcx, raw);
            bcx.ins().brif(c, body_bb, &[], exit_bb, &[]);
            bcx.switch_to_block(body_bb);
            env.loops.push((header, exit_bb, env.defers.len()));
            let _ = gen_block(module, bcx, env, body, false);
            env.loops.pop();
            if !terminated(bcx) {
                bcx.ins().jump(header, &[]);
            }
            bcx.switch_to_block(exit_bb);
            None
        }
        StmtKind::Loop { body } => {
            let header = bcx.create_block();
            let exit_bb = bcx.create_block();
            bcx.ins().jump(header, &[]);
            bcx.switch_to_block(header);
            env.loops.push((header, exit_bb, env.defers.len()));
            let _ = gen_block(module, bcx, env, body, false);
            env.loops.pop();
            if !terminated(bcx) {
                bcx.ins().jump(header, &[]);
            }
            bcx.switch_to_block(exit_bb);
            None
        }
        StmtKind::If { cond, then, els } => {
            let then_bb = bcx.create_block();
            let else_bb = bcx.create_block();
            let join = bcx.create_block();
            let raw = gen_expr(module, bcx, env, cond);
            let c = truth(bcx, raw);
            bcx.ins().brif(c, then_bb, &[], else_bb, &[]);
            let mut out_var: Option<Variable> = None;
            bcx.switch_to_block(then_bb);
            let tval = gen_block(module, bcx, env, then, tail);
            if !terminated(bcx) {
                if let (true, Some(tv)) = (tail, tval) {
                    let var = *out_var
                        .get_or_insert_with(|| bcx.declare_var(bcx.func.dfg.value_type(tv)));
                    bcx.def_var(var, tv);
                }
                bcx.ins().jump(join, &[]);
            }
            bcx.switch_to_block(else_bb);
            let eval = match els {
                Some(Else::Block(b)) => gen_block(module, bcx, env, b, tail),
                Some(Else::If(s)) => gen_stmt(module, bcx, env, s, tail),
                None => None,
            };
            if !terminated(bcx) {
                if let (true, Some(ev)) = (tail, eval) {
                    let var = *out_var
                        .get_or_insert_with(|| bcx.declare_var(bcx.func.dfg.value_type(ev)));
                    bcx.def_var(var, ev);
                }
                bcx.ins().jump(join, &[]);
            }
            bcx.switch_to_block(join);
            if tail {
                out_var.map(|var| bcx.use_var(var))
            } else {
                None
            }
        }
        StmtKind::Expr(e) => {
            let v = gen_expr(module, bcx, env, e);
            if tail && !matches!(expr_ty(env, e), Ty::Unit) {
                Some(copy_value(module, bcx, env, v, &expr_ty(env, e)))
            } else {
                None
            }
        }
        StmtKind::Unsafe { .. } | StmtKind::Select { .. } => None,
    }
}

fn gen_store(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    place: &Expr,
    val: Value,
) {
    match &place.kind {
        ExprKind::Path(p) if p.segs.len() == 1 => {
            let var = env.locals[&p.segs[0].name];
            bcx.def_var(var, val);
        }
        ExprKind::Field { expr, name, .. } => {
            let base = gen_expr(module, bcx, env, expr);
            let offset = field_offset(env, expr, name);
            bcx.ins().store(MemFlagsData::trusted(), val, base, offset);
        }
        ExprKind::Index { expr, index } => {
            let base = gen_expr(module, bcx, env, expr);
            let i = gen_expr(module, bcx, env, index);
            match expr_ty(env, expr) {
                Ty::Array(_, n) => gen_array_set(module, bcx, env, base, i, val, n),
                Ty::Vec(elem) => {
                    let packed = pack_vec_elem(bcx, val, &elem);
                    gen_vec_bounds_check(module, bcx, env, base, i);
                    call_import(module, bcx, env, "korr_vec_set_i64", &[base, i, packed]);
                }
                _ => {
                    call_import(module, bcx, env, "korr_vec_set_i64", &[base, i, val]);
                }
            }
        }
        _ => {}
    }
}

fn gen_array_repeat(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    value: &Expr,
    n: usize,
) -> Value {
    let val = gen_expr(module, bcx, env, value);
    let bytes = bcx.ins().iconst(types::I64, (n.max(1) * 8) as i64);
    let ptr = call_import(module, bcx, env, "korr_alloc", &[bytes]);
    if n <= 8 {
        for i in 0..n {
            bcx.ins()
                .store(MemFlagsData::trusted(), val, ptr, (i * 8) as i32);
        }
        return ptr;
    }
    let idx = bcx.declare_var(types::I64);
    let zero = bcx.ins().iconst(types::I64, 0);
    let limit = bcx.ins().iconst(types::I64, n as i64);
    let eight = bcx.ins().iconst(types::I64, 8);
    let one = bcx.ins().iconst(types::I64, 1);
    bcx.def_var(idx, zero);
    let header = bcx.create_block();
    let body = bcx.create_block();
    let exit = bcx.create_block();
    bcx.ins().jump(header, &[]);
    bcx.switch_to_block(header);
    let cur = bcx.use_var(idx);
    let cond = bcx.ins().icmp(IntCC::SignedLessThan, cur, limit);
    bcx.ins().brif(cond, body, &[], exit, &[]);
    bcx.switch_to_block(body);
    let cur_b = bcx.use_var(idx);
    let off = bcx.ins().imul(cur_b, eight);
    let slot = bcx.ins().iadd(ptr, off);
    bcx.ins().store(MemFlagsData::trusted(), val, slot, 0);
    let next = bcx.ins().iadd(cur_b, one);
    bcx.def_var(idx, next);
    bcx.ins().jump(header, &[]);
    bcx.switch_to_block(exit);
    ptr
}

fn gen_array_list(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    items: &[Expr],
    n: usize,
) -> Value {
    let bytes = bcx.ins().iconst(types::I64, (n.max(1) * 8) as i64);
    let ptr = call_import(module, bcx, env, "korr_alloc", &[bytes]);
    for (i, item) in items.iter().enumerate() {
        let val = gen_expr(module, bcx, env, item);
        bcx.ins()
            .store(MemFlagsData::trusted(), val, ptr, (i * 8) as i32);
    }
    ptr
}

fn clone_array(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    src: Value,
    elem_ty: &Ty,
    n: usize,
) -> Value {
    let bytes = bcx.ins().iconst(types::I64, (n.max(1) * 8) as i64);
    let dst = call_import(module, bcx, env, "korr_alloc", &[bytes]);
    let cl_elem = cl_ty(elem_ty);
    if n <= 8 {
        for i in 0..n {
            let off = (i * 8) as i32;
            let v = bcx.ins().load(cl_elem, MemFlagsData::trusted(), src, off);
            bcx.ins().store(MemFlagsData::trusted(), v, dst, off);
        }
        return dst;
    }
    let idx = bcx.declare_var(types::I64);
    let zero = bcx.ins().iconst(types::I64, 0);
    let limit = bcx.ins().iconst(types::I64, n as i64);
    let eight = bcx.ins().iconst(types::I64, 8);
    let one = bcx.ins().iconst(types::I64, 1);
    bcx.def_var(idx, zero);
    let header = bcx.create_block();
    let body = bcx.create_block();
    let exit = bcx.create_block();
    bcx.ins().jump(header, &[]);
    bcx.switch_to_block(header);
    let cur = bcx.use_var(idx);
    let cond = bcx.ins().icmp(IntCC::SignedLessThan, cur, limit);
    bcx.ins().brif(cond, body, &[], exit, &[]);
    bcx.switch_to_block(body);
    let cur_b = bcx.use_var(idx);
    let off = bcx.ins().imul(cur_b, eight);
    let s_slot = bcx.ins().iadd(src, off);
    let d_slot = bcx.ins().iadd(dst, off);
    let v = bcx.ins().load(cl_elem, MemFlagsData::trusted(), s_slot, 0);
    bcx.ins().store(MemFlagsData::trusted(), v, d_slot, 0);
    let next = bcx.ins().iadd(cur_b, one);
    bcx.def_var(idx, next);
    bcx.ins().jump(header, &[]);
    bcx.switch_to_block(exit);
    dst
}

// Copy aggregates need independent backing storage: JIT pointers must not turn
// Rust's by-value Copy semantics into aliases when a new owner mutates its copy.
fn copy_value(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    value: Value,
    ty: &Ty,
) -> Value {
    if let Ty::Array(elem, n) = ty {
        return clone_array(module, bcx, env, value, elem, *n);
    }
    let Ty::Named { path, args } = ty else {
        return value;
    };
    if !env.ck.index.is_copy(ty) {
        return value;
    }
    let Some(info) = env
        .ck
        .index
        .structs
        .iter()
        .find(|info| &info.path == path)
        .cloned()
    else {
        return value;
    };
    let subst: HashMap<_, _> = info
        .generics
        .into_iter()
        .zip(args.iter().cloned())
        .collect();
    let bytes = bcx
        .ins()
        .iconst(types::I64, (info.fields.len().max(1) * 8) as i64);
    let out = call_import(module, bcx, env, "korr_alloc", &[bytes]);
    for (index, (_, field)) in info.fields.iter().enumerate() {
        let ty = apply(field, &subst);
        let offset = (index * 8) as i32;
        let raw = bcx
            .ins()
            .load(cl_ty(&ty), MemFlagsData::trusted(), value, offset);
        let copied = copy_value(module, bcx, env, raw, &ty);
        bcx.ins()
            .store(MemFlagsData::trusted(), copied, out, offset);
    }
    out
}

fn gen_array_get(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    base: Value,
    idx: Value,
    elem_ty: &Ty,
    n: usize,
) -> Value {
    let cl_elem = cl_ty(elem_ty);
    let out = bcx.declare_var(cl_elem);
    let limit = bcx.ins().iconst(types::I64, n as i64);
    let in_bounds = bcx.ins().icmp(IntCC::UnsignedLessThan, idx, limit);
    let ok_bb = bcx.create_block();
    let oob_bb = bcx.create_block();
    let join = bcx.create_block();
    bcx.ins().brif(in_bounds, ok_bb, &[], oob_bb, &[]);
    bcx.switch_to_block(ok_bb);
    let eight = bcx.ins().iconst(types::I64, 8);
    let off = bcx.ins().imul(idx, eight);
    let slot = bcx.ins().iadd(base, off);
    let loaded = bcx.ins().load(cl_elem, MemFlagsData::trusted(), slot, 0);
    bcx.def_var(out, loaded);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(oob_bb);
    let zero_i = bcx.ins().iconst(types::I64, 0);
    call_import(module, bcx, env, "korr_bounds_fail", &[zero_i]);
    let fallback = if cl_elem == types::F64 {
        bcx.ins().f64const(0.0)
    } else {
        zero_i
    };
    bcx.def_var(out, fallback);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(join);
    bcx.use_var(out)
}

fn gen_array_set(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    base: Value,
    idx: Value,
    val: Value,
    n: usize,
) {
    let limit = bcx.ins().iconst(types::I64, n as i64);
    let in_bounds = bcx.ins().icmp(IntCC::UnsignedLessThan, idx, limit);
    let ok_bb = bcx.create_block();
    let oob_bb = bcx.create_block();
    let join = bcx.create_block();
    bcx.ins().brif(in_bounds, ok_bb, &[], oob_bb, &[]);
    bcx.switch_to_block(ok_bb);
    let eight = bcx.ins().iconst(types::I64, 8);
    let off = bcx.ins().imul(idx, eight);
    let slot = bcx.ins().iadd(base, off);
    bcx.ins().store(MemFlagsData::trusted(), val, slot, 0);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(oob_bb);
    let zero_i = bcx.ins().iconst(types::I64, 0);
    call_import(module, bcx, env, "korr_bounds_fail", &[zero_i]);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(join);
}

fn gen_vec_bounds_check(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    base: Value,
    idx: Value,
) {
    let len = call_import(module, bcx, env, "korr_vec_len", &[base]);
    let in_bounds = bcx.ins().icmp(IntCC::UnsignedLessThan, idx, len);
    let ok_bb = bcx.create_block();
    let oob_bb = bcx.create_block();
    let join = bcx.create_block();
    bcx.ins().brif(in_bounds, ok_bb, &[], oob_bb, &[]);
    bcx.switch_to_block(ok_bb);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(oob_bb);
    let zero = bcx.ins().iconst(types::I64, 0);
    call_import(module, bcx, env, "korr_bounds_fail", &[zero]);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(join);
}

// ============================================================================
//  EXPRESSIONS & ARITHMETIC — values, loads, structs, and trapped integer math
// ============================================================================

fn gen_str_lit(module: &mut JITModule, bcx: &mut FunctionBuilder, env: &Env, s: &str) -> Value {
    // Leak the literal bytes for the process lifetime so Cranelift can bake
    // raw `(ptr, len)` immediates straight into the IR.
    let leaked: &'static [u8] = Box::leak(s.as_bytes().to_vec().into_boxed_slice());
    let ptr = bcx.ins().iconst(types::I64, leaked.as_ptr() as i64);
    let len = bcx.ins().iconst(types::I64, leaked.len() as i64);
    call_import(module, bcx, env, "korr_str_new", &[ptr, len])
}

fn pack_vec_elem(bcx: &mut FunctionBuilder, val: Value, elem_ty: &Ty) -> Value {
    if matches!(elem_ty, Ty::Float) {
        bcx.ins().bitcast(types::I64, MemFlagsData::new(), val)
    } else {
        val
    }
}

fn unpack_vec_elem(bcx: &mut FunctionBuilder, raw: Value, elem_ty: &Ty) -> Value {
    if matches!(elem_ty, Ty::Float) {
        bcx.ins().bitcast(types::F64, MemFlagsData::new(), raw)
    } else {
        raw
    }
}

fn gen_vec_list(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    items: &[Expr],
    elem_ty: &Ty,
) -> Value {
    let eight = bcx.ins().iconst(types::I64, 8);
    let vec_ptr = call_import(module, bcx, env, "korr_vec_new", &[eight]);
    for item in items {
        let raw = gen_expr(module, bcx, env, item);
        let val = copy_value(module, bcx, env, raw, elem_ty);
        let packed = pack_vec_elem(bcx, val, elem_ty);
        call_import(module, bcx, env, "korr_vec_push_i64", &[vec_ptr, packed]);
    }
    vec_ptr
}

fn to_str_val(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    val: Value,
    ty: &Ty,
) -> Value {
    match ty {
        Ty::String => val,
        Ty::Int | Ty::Long => call_import(module, bcx, env, "korr_i64_to_str", &[val]),
        Ty::Uint | Ty::Ulong => call_import(module, bcx, env, "korr_u64_to_str", &[val]),
        Ty::Bool => call_import(module, bcx, env, "korr_bool_to_str", &[val]),
        Ty::Float => call_import(module, bcx, env, "korr_f64_to_str", &[val]),
        _ => gen_str_lit(module, bcx, env, ""),
    }
}

fn gen_interp(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    parts: &[crate::ast::InterpPart],
) -> Value {
    if parts.is_empty() {
        return gen_str_lit(module, bcx, env, "");
    }
    if parts
        .iter()
        .all(|p| matches!(p, crate::ast::InterpPart::Lit(_)))
    {
        let mut combined = String::new();
        for p in parts {
            if let crate::ast::InterpPart::Lit(s) = p {
                combined.push_str(s);
            }
        }
        return gen_str_lit(module, bcx, env, &combined);
    }
    let mut acc: Option<Value> = None;
    for part in parts {
        let piece = match part {
            crate::ast::InterpPart::Lit(s) => {
                if s.is_empty() {
                    continue;
                }
                gen_str_lit(module, bcx, env, s)
            }
            crate::ast::InterpPart::Hole(h) => {
                let v = gen_expr(module, bcx, env, h);
                let ty = expr_ty(env, h);
                to_str_val(module, bcx, env, v, &ty)
            }
        };
        acc = Some(match acc {
            None => piece,
            Some(prev) => call_import(module, bcx, env, "korr_str_concat", &[prev, piece]),
        });
    }
    acc.unwrap_or_else(|| gen_str_lit(module, bcx, env, ""))
}

fn gen_expr(module: &mut JITModule, bcx: &mut FunctionBuilder, env: &mut Env, e: &Expr) -> Value {
    match &e.kind {
        ExprKind::Int(n) => bcx.ins().iconst(types::I64, *n),
        ExprKind::Float(n) => bcx.ins().f64const(*n),
        ExprKind::Bool(b) => bcx.ins().iconst(types::I64, i64::from(*b)),
        ExprKind::Str(s) => gen_str_lit(module, bcx, env, s),
        ExprKind::Path(p) => {
            if let Some(cref) = env.ck.resolved_consts.get(&e.id) {
                if let Some(local_id) = cref.local_id {
                    if let Some(var) = env.const_vars.get(&local_id) {
                        return bcx.use_var(*var);
                    }
                } else if let Some(cexpr) = find_const_expr(env.ck, p) {
                    return gen_expr(module, bcx, env, cexpr);
                }
            }
            if p.segs.len() == 1 {
                if let Some(var) = env.locals.get(&p.segs[0].name) {
                    return bcx.use_var(*var);
                }
            }
            if let Some(last) = p.segs.last() {
                let ty = expr_ty(env, e);
                if let Some(tag) = unit_tag(env, &last.name, &ty) {
                    let bytes = bcx.ins().iconst(types::I64, 16);
                    let ptr = call_import(module, bcx, env, "korr_alloc", &[bytes]);
                    let tag_v = bcx.ins().iconst(types::I64, tag);
                    bcx.ins().store(MemFlagsData::trusted(), tag_v, ptr, 0);
                    return ptr;
                }
            }
            bcx.ins().iconst(types::I64, 0)
        }
        ExprKind::Unary { op, expr } => {
            let v = gen_expr(module, bcx, env, expr);
            match op {
                UnOp::Neg if matches!(expr_ty(env, expr), Ty::Float) => bcx.ins().fneg(v),
                UnOp::Neg => {
                    let z = bcx.ins().iconst(types::I64, 0);
                    let wide = bcx.ins().isub(z, v);
                    fit_int(bcx, wide, &expr_ty(env, expr))
                }
                UnOp::Not => {
                    let one = bcx.ins().iconst(types::I64, 1);
                    bcx.ins().bxor(v, one)
                }
            }
        }
        ExprKind::Binary { op, left, right } => {
            let lty = expr_ty(env, left);
            let rty = expr_ty(env, right);
            let l = gen_expr(module, bcx, env, left);
            if matches!(op, BinOp::And | BinOp::Or) {
                // Evaluate the right operand only when the left cannot decide the result.
                let rhs = bcx.create_block();
                let join = bcx.create_block();
                let out = bcx.declare_var(types::I64);
                bcx.def_var(out, l);
                if *op == BinOp::And {
                    bcx.ins().brif(l, rhs, &[], join, &[]);
                } else {
                    bcx.ins().brif(l, join, &[], rhs, &[]);
                }
                bcx.switch_to_block(rhs);
                let r = gen_expr(module, bcx, env, right);
                bcx.def_var(out, r);
                bcx.ins().jump(join, &[]);
                bcx.switch_to_block(join);
                return bcx.use_var(out);
            }
            let r = gen_expr(module, bcx, env, right);
            gen_bin(module, bcx, env, *op, l, r, (&lty, &rty))
        }
        ExprKind::Call { callee, args, .. } => {
            let resolved = env
                .ck
                .resolved_calls
                .get(&e.id)
                .map(Vec::as_slice)
                .unwrap_or(args);
            gen_call(module, bcx, env, callee, resolved, e)
        }
        ExprKind::Index { expr, index } => {
            let base = gen_expr(module, bcx, env, expr);
            let i = gen_expr(module, bcx, env, index);
            match expr_ty(env, expr) {
                Ty::Array(elem, n) => gen_array_get(module, bcx, env, base, i, &elem, n),
                Ty::Vec(elem) => {
                    gen_vec_bounds_check(module, bcx, env, base, i);
                    let raw = call_import(module, bcx, env, "korr_vec_get_i64", &[base, i]);
                    unpack_vec_elem(bcx, raw, &elem)
                }
                _ => call_import(module, bcx, env, "korr_vec_get_i64", &[base, i]),
            }
        }
        ExprKind::Field { expr, name, .. } => {
            let base = gen_expr(module, bcx, env, expr);
            let offset = field_offset(env, expr, name);
            bcx.ins().load(
                cl_ty(&expr_ty(env, e)),
                MemFlagsData::trusted(),
                base,
                offset,
            )
        }
        ExprKind::Cast { expr, .. } => {
            let value = gen_expr(module, bcx, env, expr);
            let from = expr_ty(env, expr);
            let to = expr_ty(env, e);
            match (&from, &to) {
                (Ty::Float, Ty::Float) => value,
                (Ty::Float, _) => {
                    // Rust casts saturate, truncate toward zero, and map NaN to zero.
                    let width = match to {
                        Ty::Int | Ty::Uint => types::I32,
                        _ => types::I64,
                    };
                    let converted = if matches!(to, Ty::Uint | Ty::Ulong) {
                        bcx.ins().fcvt_to_uint_sat(width, value)
                    } else {
                        bcx.ins().fcvt_to_sint_sat(width, value)
                    };
                    if width == types::I32 {
                        if to == Ty::Uint {
                            bcx.ins().uextend(types::I64, converted)
                        } else {
                            bcx.ins().sextend(types::I64, converted)
                        }
                    } else {
                        converted
                    }
                }
                (_, Ty::Float) => {
                    if matches!(from, Ty::Uint | Ty::Ulong) {
                        bcx.ins().fcvt_from_uint(types::F64, value)
                    } else {
                        bcx.ins().fcvt_from_sint(types::F64, value)
                    }
                }
                _ => fit_int(bcx, value, &to),
            }
        }
        ExprKind::Try(inner) => {
            // Result/Option layout: [tag @ +0, payload @ +8].
            // For Result: tag != 0 means Err -> early return.
            // For Option: tag == 0 means None -> early return.
            let inner_ty = expr_ty(env, inner);
            let ptr = gen_expr(module, bcx, env, inner);
            let tag = bcx.ins().load(types::I64, MemFlagsData::trusted(), ptr, 0);
            let err_bb = bcx.create_block();
            let ok_bb = bcx.create_block();
            let (is_early, payload_ty) = match &inner_ty {
                Ty::Named { path, args } if path.last().map(String::as_str) == Some("Option") => {
                    let z = bcx.ins().iconst(types::I64, 0);
                    let flag = bcx.ins().icmp(IntCC::Equal, tag, z);
                    (flag, args.first().cloned().unwrap_or(Ty::Int))
                }
                Ty::Result(ok, _) => (truth(bcx, tag), (**ok).clone()),
                _ => (truth(bcx, tag), Ty::Int),
            };
            bcx.ins().brif(is_early, err_bb, &[], ok_bb, &[]);
            bcx.switch_to_block(err_bb);
            emit_defers_down_to(module, bcx, env, 0);
            if !terminated(bcx) {
                bcx.ins().return_(&[ptr]);
            }
            bcx.switch_to_block(ok_bb);
            bcx.ins()
                .load(cl_ty(&payload_ty), MemFlagsData::trusted(), ptr, 8)
        }
        ExprKind::Struct { fields, .. } => {
            // Every field gets a uniform 8-byte slot so loads/stores never need per-type offsets.
            let size = (fields.len().max(1) * 8) as i64;
            let size_v = bcx.ins().iconst(types::I64, size);
            let ptr = call_import(module, bcx, env, "korr_alloc", &[size_v]);
            for (name, value) in fields {
                let raw = gen_expr(module, bcx, env, value);
                let val = copy_value(module, bcx, env, raw, &expr_ty(env, value));
                let offset = field_offset(env, e, name);
                bcx.ins().store(MemFlagsData::trusted(), val, ptr, offset);
            }
            ptr
        }
        ExprKind::Match { expr, arms } => gen_match(module, bcx, env, e, expr, arms),
        ExprKind::List(items) => match expr_ty(env, e) {
            Ty::Array(_, n) => gen_array_list(module, bcx, env, items, n),
            Ty::Vec(elem) => gen_vec_list(module, bcx, env, items, &elem),
            _ => bcx.ins().iconst(types::I64, 0),
        },
        ExprKind::Repeat { value, .. } => {
            if let Ty::Array(_, n) = expr_ty(env, e) {
                gen_array_repeat(module, bcx, env, value, n)
            } else {
                bcx.ins().iconst(types::I64, 0)
            }
        }
        ExprKind::Interp(parts) => gen_interp(module, bcx, env, parts),
        ExprKind::If(_)
        | ExprKind::Closure { .. }
        | ExprKind::Tuple(_)
        | ExprKind::Map(_)
        | ExprKind::Coalesce { .. }
        | ExprKind::Let { .. }
        | ExprKind::Range { .. }
        | ExprKind::ListComp { .. } => bcx.ins().iconst(types::I64, 0),
    }
}

fn gen_eq(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    l: Value,
    r: Value,
    ty: &Ty,
) -> Value {
    match ty {
        Ty::String => call_import(module, bcx, env, "korr_str_eq", &[l, r]),
        Ty::Float => cmp_f(bcx, FloatCC::Equal, l, r),
        Ty::Result(ok, err) => {
            let out = bcx.declare_var(types::I64);
            let zero = bcx.ins().iconst(types::I64, 0);
            bcx.def_var(out, zero);
            let tag_l = bcx.ins().load(types::I64, MemFlagsData::trusted(), l, 0);
            let tag_r = bcx.ins().load(types::I64, MemFlagsData::trusted(), r, 0);
            let same_tag = bcx.ins().icmp(IntCC::Equal, tag_l, tag_r);
            let same_bb = bcx.create_block();
            let ok_bb = bcx.create_block();
            let err_bb = bcx.create_block();
            let join = bcx.create_block();
            bcx.ins().brif(same_tag, same_bb, &[], join, &[]);
            bcx.switch_to_block(same_bb);
            let is_ok = bcx.ins().icmp(IntCC::Equal, tag_l, zero);
            bcx.ins().brif(is_ok, ok_bb, &[], err_bb, &[]);
            bcx.switch_to_block(ok_bb);
            let lp = bcx.ins().load(cl_ty(ok), MemFlagsData::trusted(), l, 8);
            let rp = bcx.ins().load(cl_ty(ok), MemFlagsData::trusted(), r, 8);
            let eq_ok = gen_eq(module, bcx, env, lp, rp, ok);
            bcx.def_var(out, eq_ok);
            bcx.ins().jump(join, &[]);
            bcx.switch_to_block(err_bb);
            let le = bcx.ins().load(cl_ty(err), MemFlagsData::trusted(), l, 8);
            let re = bcx.ins().load(cl_ty(err), MemFlagsData::trusted(), r, 8);
            let eq_err = gen_eq(module, bcx, env, le, re, err);
            bcx.def_var(out, eq_err);
            bcx.ins().jump(join, &[]);
            bcx.switch_to_block(join);
            bcx.use_var(out)
        }
        Ty::Named { path, args } if path.last().map(String::as_str) == Some("Option") => {
            let payload_ty = args.first().cloned().unwrap_or(Ty::Int);
            let out = bcx.declare_var(types::I64);
            let zero = bcx.ins().iconst(types::I64, 0);
            bcx.def_var(out, zero);
            let tag_l = bcx.ins().load(types::I64, MemFlagsData::trusted(), l, 0);
            let tag_r = bcx.ins().load(types::I64, MemFlagsData::trusted(), r, 0);
            let same_tag = bcx.ins().icmp(IntCC::Equal, tag_l, tag_r);
            let same_bb = bcx.create_block();
            let none_bb = bcx.create_block();
            let some_bb = bcx.create_block();
            let join = bcx.create_block();
            bcx.ins().brif(same_tag, same_bb, &[], join, &[]);
            bcx.switch_to_block(same_bb);
            let is_none = bcx.ins().icmp(IntCC::Equal, tag_l, zero);
            bcx.ins().brif(is_none, none_bb, &[], some_bb, &[]);
            bcx.switch_to_block(none_bb);
            let one = bcx.ins().iconst(types::I64, 1);
            bcx.def_var(out, one);
            bcx.ins().jump(join, &[]);
            bcx.switch_to_block(some_bb);
            let lp = bcx
                .ins()
                .load(cl_ty(&payload_ty), MemFlagsData::trusted(), l, 8);
            let rp = bcx
                .ins()
                .load(cl_ty(&payload_ty), MemFlagsData::trusted(), r, 8);
            let eq_p = gen_eq(module, bcx, env, lp, rp, &payload_ty);
            bcx.def_var(out, eq_p);
            bcx.ins().jump(join, &[]);
            bcx.switch_to_block(join);
            bcx.use_var(out)
        }
        _ => cmp_i(bcx, IntCC::Equal, l, r),
    }
}

fn gen_bin(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    op: BinOp,
    l: Value,
    r: Value,
    tys: (&Ty, &Ty),
) -> Value {
    let (lty, rty) = tys;
    if matches!(op, BinOp::Add) && (matches!(lty, Ty::String) || matches!(rty, Ty::String)) {
        let ls = to_str_val(module, bcx, env, l, lty);
        let rs = to_str_val(module, bcx, env, r, rty);
        return call_import(module, bcx, env, "korr_str_concat", &[ls, rs]);
    }
    let float = matches!(lty, Ty::Float) || matches!(rty, Ty::Float);
    if matches!(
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
        if float {
            if matches!(op, BinOp::Shl | BinOp::Shr | BinOp::BitXor) {
                return bcx.ins().iconst(types::I64, 0);
            }
            return num_bin(module, bcx, env, op, l, r, &Ty::Float);
        }
        return num_bin(module, bcx, env, op, l, r, lty);
    }
    if matches!(op, BinOp::Eq | BinOp::Ne)
        && (matches!(lty, Ty::String | Ty::Result(_, _))
            || matches!(lty, Ty::Named { path, .. } if path.last().map(String::as_str) == Some("Option")))
    {
        let eq = gen_eq(module, bcx, env, l, r, lty);
        if matches!(op, BinOp::Eq) {
            return eq;
        }
        let one = bcx.ins().iconst(types::I64, 1);
        return bcx.ins().bxor(eq, one);
    }
    if float {
        return match op {
            BinOp::Eq => cmp_f(bcx, FloatCC::Equal, l, r),
            BinOp::Ne => cmp_f(bcx, FloatCC::NotEqual, l, r),
            BinOp::Lt => cmp_f(bcx, FloatCC::LessThan, l, r),
            BinOp::Gt => cmp_f(bcx, FloatCC::GreaterThan, l, r),
            BinOp::Le => cmp_f(bcx, FloatCC::LessThanOrEqual, l, r),
            BinOp::Ge => cmp_f(bcx, FloatCC::GreaterThanOrEqual, l, r),
            _ => bcx.ins().iconst(types::I64, 0),
        };
    }
    let unsigned = matches!(lty, Ty::Byte | Ty::Uint | Ty::Ulong);
    let ins = bcx.ins();
    match op {
        BinOp::Eq => cmp_i(bcx, IntCC::Equal, l, r),
        BinOp::Ne => cmp_i(bcx, IntCC::NotEqual, l, r),
        BinOp::Lt => cmp_i(
            bcx,
            if unsigned {
                IntCC::UnsignedLessThan
            } else {
                IntCC::SignedLessThan
            },
            l,
            r,
        ),
        BinOp::Gt => cmp_i(
            bcx,
            if unsigned {
                IntCC::UnsignedGreaterThan
            } else {
                IntCC::SignedGreaterThan
            },
            l,
            r,
        ),
        BinOp::Le => cmp_i(
            bcx,
            if unsigned {
                IntCC::UnsignedLessThanOrEqual
            } else {
                IntCC::SignedLessThanOrEqual
            },
            l,
            r,
        ),
        BinOp::Ge => cmp_i(
            bcx,
            if unsigned {
                IntCC::UnsignedGreaterThanOrEqual
            } else {
                IntCC::SignedGreaterThanOrEqual
            },
            l,
            r,
        ),
        BinOp::And => ins.band(l, r),
        BinOp::Or => ins.bor(l, r),
        BinOp::Add
        | BinOp::Sub
        | BinOp::Mul
        | BinOp::Div
        | BinOp::Rem
        | BinOp::Shl
        | BinOp::Shr
        | BinOp::BitXor => ins.iconst(types::I64, 0),
    }
}

// Narrower integer types still live in 64-bit registers, so mask/sign-extend
// back to their declared bit-width after arithmetic.
fn fit_int(bcx: &mut FunctionBuilder, v: Value, ty: &Ty) -> Value {
    match ty {
        Ty::Byte => {
            let mask = bcx.ins().iconst(types::I64, 0xff);
            bcx.ins().band(v, mask)
        }
        Ty::Int => {
            let sh = bcx.ins().iconst(types::I64, 32);
            let wide = bcx.ins().ishl(v, sh);
            bcx.ins().sshr(wide, sh)
        }
        Ty::Uint => {
            let mask = bcx.ins().iconst(types::I64, 0xffff_ffff);
            bcx.ins().band(v, mask)
        }
        _ => v,
    }
}

fn num_bin(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    op: BinOp,
    l: Value,
    r: Value,
    ty: &Ty,
) -> Value {
    if matches!(ty, Ty::Float) {
        let ins = bcx.ins();
        return match op {
            BinOp::Add => ins.fadd(l, r),
            BinOp::Sub => ins.fsub(l, r),
            BinOp::Mul => ins.fmul(l, r),
            BinOp::Div => ins.fdiv(l, r),
            BinOp::Rem => call_import(module, bcx, env, "korr_frem", &[l, r]),
            _ => ins.f64const(0.0),
        };
    }
    let wide = match op {
        BinOp::Add => bcx.ins().iadd(l, r),
        BinOp::Sub => bcx.ins().isub(l, r),
        BinOp::Mul => bcx.ins().imul(l, r),
        BinOp::Div => idiv(module, bcx, env, l, r, (false, ty)),
        BinOp::Rem => idiv(module, bcx, env, l, r, (true, ty)),
        BinOp::Shl => {
            let sh = shift_mask(bcx, r, ty);
            bcx.ins().ishl(l, sh)
        }
        BinOp::Shr => {
            let sh = shift_mask(bcx, r, ty);
            if matches!(ty, Ty::Int | Ty::Long) {
                bcx.ins().sshr(l, sh)
            } else {
                bcx.ins().ushr(l, sh)
            }
        }
        BinOp::BitXor => bcx.ins().bxor(l, r),
        _ => bcx.ins().iconst(types::I64, 0),
    };
    fit_int(bcx, wide, ty)
}

fn shift_mask(bcx: &mut FunctionBuilder, r: Value, ty: &Ty) -> Value {
    let bits = match ty {
        Ty::Byte => 7,
        Ty::Int | Ty::Uint => 31,
        _ => 63,
    };
    let m = bcx.ins().iconst(types::I64, bits);
    bcx.ins().band(r, m)
}

// Guarded signed division/remainder:
//   - divisor == 0      -> call `korr_div_zero` (trips test assert) and yield 0
//   - i64::MIN / -1     -> hardware trap on x86_64! Wrap to i64::MIN (or 0 for `%`)
fn idiv(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    l: Value,
    r: Value,
    operation: (bool, &Ty),
) -> Value {
    let (rem, ty) = operation;
    let unsigned = matches!(ty, Ty::Byte | Ty::Uint | Ty::Ulong);
    let zero = bcx.ins().iconst(types::I64, 0);
    let neg1 = bcx.ins().iconst(types::I64, -1);
    let minv = bcx.ins().iconst(types::I64, i64::MIN);
    let is_zero = bcx.ins().icmp(IntCC::Equal, r, zero);
    let is_min = bcx.ins().icmp(IntCC::Equal, l, minv);
    let is_neg1 = bcx.ins().icmp(IntCC::Equal, r, neg1);
    let is_ovf = if unsigned {
        bcx.ins().iconst(types::I8, 0)
    } else {
        bcx.ins().band(is_min, is_neg1)
    };
    let zero_bb = bcx.create_block();
    let check_bb = bcx.create_block();
    let ovf_bb = bcx.create_block();
    let ok_bb = bcx.create_block();
    let join = bcx.create_block();
    let out = bcx.declare_var(types::I64);
    bcx.ins().brif(is_zero, zero_bb, &[], check_bb, &[]);
    bcx.switch_to_block(zero_bb);
    call_import(module, bcx, env, "korr_div_zero", &[]);
    let zero_b = bcx.ins().iconst(types::I64, 0);
    bcx.def_var(out, zero_b);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(check_bb);
    bcx.ins().brif(is_ovf, ovf_bb, &[], ok_bb, &[]);
    bcx.switch_to_block(ovf_bb);
    let wrapped = if rem { zero } else { minv };
    bcx.def_var(out, wrapped);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(ok_bb);
    let q = match (unsigned, rem) {
        (true, true) => bcx.ins().urem(l, r),
        (true, false) => bcx.ins().udiv(l, r),
        (false, true) => bcx.ins().srem(l, r),
        (false, false) => bcx.ins().sdiv(l, r),
    };
    bcx.def_var(out, q);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(join);
    bcx.use_var(out)
}

fn cmp_i(bcx: &mut FunctionBuilder, cc: IntCC, l: Value, r: Value) -> Value {
    let c = bcx.ins().icmp(cc, l, r);
    bcx.ins().uextend(types::I64, c)
}

fn cmp_f(bcx: &mut FunctionBuilder, cc: FloatCC, l: Value, r: Value) -> Value {
    let c = bcx.ins().fcmp(cc, l, r);
    bcx.ins().uextend(types::I64, c)
}

// Cranelift refuses to emit instructions after a block terminator (`jump`/`return`/`brif`),
// so callers check this before emitting fallthrough jumps.
fn terminated(bcx: &FunctionBuilder) -> bool {
    let Some(block) = bcx.current_block() else {
        return true;
    };
    match bcx.func.layout.last_inst(block) {
        Some(inst) => bcx.func.dfg.insts[inst].opcode().is_terminator(),
        None => false,
    }
}

fn truth(bcx: &mut FunctionBuilder, v: Value) -> Value {
    let ty = bcx.func.dfg.value_type(v);
    if ty == types::I64 {
        let z = bcx.ins().iconst(types::I64, 0);
        bcx.ins().icmp(IntCC::NotEqual, v, z)
    } else {
        v
    }
}

// ============================================================================
//  CALLS & BUILTIN METHODS — direct calls, FFI, Vec, HashMap, and String dispatch
// ============================================================================

fn gen_call(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    callee: &Expr,
    args: &[Expr],
    _call: &Expr,
) -> Value {
    if let ExprKind::Path(p) = &callee.kind {
        if p.segs.len() == 1 && p.segs[0].name == "assert" {
            let v = gen_expr(module, bcx, env, &args[0]);
            call_import(module, bcx, env, "korr_assert", &[v]);
            return bcx.ins().iconst(types::I64, 0);
        }
        if p.segs.len() == 1 && p.segs[0].name == "assert_eq" {
            let l = gen_expr(module, bcx, env, &args[0]);
            let r = gen_expr(module, bcx, env, &args[1]);
            let lty = expr_ty(env, &args[0]);
            let rty = expr_ty(env, &args[1]);
            let eq = gen_bin(module, bcx, env, BinOp::Eq, l, r, (&lty, &rty));
            call_import(module, bcx, env, "korr_assert", &[eq]);
            return bcx.ins().iconst(types::I64, 0);
        }
        if p.segs.len() == 1 && matches!(p.segs[0].name.as_str(), "print" | "println") {
            if let Some(arg) = args.first() {
                let v = gen_expr(module, bcx, env, arg);
                let ty = expr_ty(env, arg);
                match ty {
                    Ty::Int | Ty::Long => {
                        call_import(module, bcx, env, "korr_print_i64", &[v]);
                    }
                    Ty::Float => {
                        call_import(module, bcx, env, "korr_print_f64", &[v]);
                    }
                    _ => {
                        let text = to_str_val(module, bcx, env, v, &ty);
                        call_import(module, bcx, env, "korr_print_str", &[text]);
                    }
                }
            } else {
                let null = bcx.ins().iconst(types::I64, 0);
                call_import(module, bcx, env, "korr_print_str", &[null]);
            }
            return bcx.ins().iconst(types::I64, 0);
        }
        if p.segs.len() == 1 && (p.segs[0].name == "Ok" || p.segs[0].name == "Err") {
            return pack_tag(
                module,
                bcx,
                env,
                if p.segs[0].name == "Ok" { 0 } else { 1 },
                &args[0],
            );
        }
        if (p.segs.len() == 1 && p.segs[0].name == "Some")
            || (p.segs.len() == 2 && p.segs[0].name == "Option" && p.segs[1].name == "Some")
        {
            return pack_tag(module, bcx, env, 1, &args[0]);
        }
        if p.segs.first().map(|s| s.name.as_str()) == Some("Vec")
            && p.segs.last().map(|s| s.name.as_str()) == Some("new")
        {
            let eight = bcx.ins().iconst(types::I64, 8);
            return call_import(module, bcx, env, "korr_vec_new", &[eight]);
        }
        if p.segs.first().map(|s| s.name.as_str()) == Some("HashMap")
            && p.segs.last().map(|s| s.name.as_str()) == Some("new")
        {
            let str_key = map_key_is_str(&expr_ty(env, _call)) == Some(true);
            let kind = bcx.ins().iconst(types::I64, if str_key { 1 } else { 0 });
            return call_import(module, bcx, env, "korr_map_new", &[kind]);
        }
        if let Some(&id) = env.ck.resolved_funcs.get(&callee.id) {
            let func = &env.ck.index.funcs[id];
            if func.abi.as_deref() == Some("C") {
                let fname = func.path.last().unwrap().clone();
                let vals: Vec<Value> = args.iter().map(|a| gen_expr(module, bcx, env, a)).collect();
                return call_import(module, bcx, env, &fname, &vals);
            }
            if let Some((_, sub)) = call_target(env.ck, callee, args, env.subst) {
                let key = job_key(func, &sub);
                let vals: Vec<Value> = args.iter().map(|a| gen_expr(module, bcx, env, a)).collect();
                return call_id(module, bcx, env, &key, &vals, &apply(&func.ret, &sub));
            }
        }
        if args.len() == 1 {
            if let Some(vname) = p.segs.last().map(|s| s.name.as_str()) {
                let ret_ty = expr_ty(env, _call);
                if let Ty::Named { path, .. } = &ret_ty {
                    if let Some(en) = env.ck.index.enums.iter().find(|en| &en.path == path) {
                        if let Some((idx, _)) = en
                            .variants
                            .iter()
                            .enumerate()
                            .find(|(_, v)| v.0 == vname && v.1.len() == 1)
                        {
                            return pack_tag(module, bcx, env, idx as i64, &args[0]);
                        }
                    }
                }
            }
        }
    }
    if let ExprKind::Field { expr, name, .. } = &callee.kind {
        if let Some(value) = gen_method(module, bcx, env, expr, name, args) {
            return value;
        }
    }
    bcx.ins().iconst(types::I64, 0)
}

fn gen_method(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    expr: &Expr,
    name: &str,
    args: &[Expr],
) -> Option<Value> {
    let ty = expr_ty(env, expr);
    let recv = gen_expr(module, bcx, env, expr);
    match (name, &ty) {
        ("push", Ty::Vec(elem)) => {
            let raw = gen_expr(module, bcx, env, &args[0]);
            let raw = copy_value(module, bcx, env, raw, elem);
            let value = pack_vec_elem(bcx, raw, elem);
            Some(call_import(
                module,
                bcx,
                env,
                "korr_vec_push_i64",
                &[recv, value],
            ))
        }
        ("pop", Ty::Vec(_)) => Some(call_import(module, bcx, env, "korr_vec_pop_opt", &[recv])),
        ("get", Ty::Vec(_)) => {
            let index = gen_expr(module, bcx, env, &args[0]);
            Some(call_import(
                module,
                bcx,
                env,
                "korr_vec_get_opt",
                &[recv, index],
            ))
        }
        ("set", Ty::Vec(elem)) => {
            let index = gen_expr(module, bcx, env, &args[0]);
            let raw = gen_expr(module, bcx, env, &args[1]);
            let value = pack_vec_elem(bcx, raw, elem);
            Some(call_import(
                module,
                bcx,
                env,
                "korr_vec_set_i64",
                &[recv, index, value],
            ))
        }
        ("insert", Ty::Named { .. }) if supported_map(&ty) => {
            let key = gen_expr(module, bcx, env, &args[0]);
            let value = gen_expr(module, bcx, env, &args[1]);
            let symbol = if map_key_is_str(&ty) == Some(true) {
                "korr_map_insert_str"
            } else {
                "korr_map_insert_i64"
            };
            Some(call_import(module, bcx, env, symbol, &[recv, key, value]))
        }
        ("get", Ty::Named { .. }) if supported_map(&ty) => {
            let key = gen_expr(module, bcx, env, &args[0]);
            let symbol = if map_key_is_str(&ty) == Some(true) {
                "korr_map_get_str_opt"
            } else {
                "korr_map_get_i64_opt"
            };
            Some(call_import(module, bcx, env, symbol, &[recv, key]))
        }
        ("remove", Ty::Named { .. }) if supported_map(&ty) => {
            let key = gen_expr(module, bcx, env, &args[0]);
            let symbol = if map_key_is_str(&ty) == Some(true) {
                "korr_map_remove_str_opt"
            } else {
                "korr_map_remove_i64_opt"
            };
            Some(call_import(module, bcx, env, symbol, &[recv, key]))
        }
        ("contains_key", Ty::Named { .. }) if supported_map(&ty) => {
            let key = gen_expr(module, bcx, env, &args[0]);
            let symbol = if map_key_is_str(&ty) == Some(true) {
                "korr_map_has_str"
            } else {
                "korr_map_has_i64"
            };
            Some(call_import(module, bcx, env, symbol, &[recv, key]))
        }
        ("len", Ty::Named { .. }) if supported_map(&ty) => {
            Some(call_import(module, bcx, env, "korr_map_len", &[recv]))
        }
        ("is_some", Ty::Named { path, .. })
            if path.last().map(String::as_str) == Some("Option") =>
        {
            let tag = bcx.ins().load(types::I64, MemFlagsData::trusted(), recv, 0);
            let zero = bcx.ins().iconst(types::I64, 0);
            Some(cmp_i(bcx, IntCC::NotEqual, tag, zero))
        }
        ("is_none", Ty::Named { path, .. })
            if path.last().map(String::as_str) == Some("Option") =>
        {
            let tag = bcx.ins().load(types::I64, MemFlagsData::trusted(), recv, 0);
            Some(i64_is_zero(bcx, tag))
        }
        ("unwrap_or", Ty::Named { path, args: targs })
            if path.last().map(String::as_str) == Some("Option") =>
        {
            let payload_ty = targs.first().cloned().unwrap_or(Ty::Int);
            Some(gen_unwrap_or(
                module,
                bcx,
                env,
                recv,
                &payload_ty,
                1,
                &args[0],
            ))
        }
        ("is_ok", Ty::Result(_, _)) => {
            let tag = bcx.ins().load(types::I64, MemFlagsData::trusted(), recv, 0);
            Some(i64_is_zero(bcx, tag))
        }
        ("is_err", Ty::Result(_, _)) => {
            let tag = bcx.ins().load(types::I64, MemFlagsData::trusted(), recv, 0);
            let zero = bcx.ins().iconst(types::I64, 0);
            Some(cmp_i(bcx, IntCC::NotEqual, tag, zero))
        }
        ("unwrap_or", Ty::Result(ok, _)) => {
            Some(gen_unwrap_or(module, bcx, env, recv, ok, 0, &args[0]))
        }
        ("len", Ty::String) => Some(call_import(module, bcx, env, "korr_str_len", &[recv])),
        ("len", Ty::Array(_, n)) => Some(bcx.ins().iconst(types::I64, *n as i64)),
        ("len", _) => Some(call_import(module, bcx, env, "korr_vec_len", &[recv])),
        ("is_empty", Ty::String) => {
            let len = call_import(module, bcx, env, "korr_str_len", &[recv]);
            Some(i64_is_zero(bcx, len))
        }
        ("is_empty", Ty::Vec(_)) => {
            let len = call_import(module, bcx, env, "korr_vec_len", &[recv]);
            Some(i64_is_zero(bcx, len))
        }
        ("contains", Ty::String) => {
            Some(str_pred(module, bcx, env, "korr_str_contains", recv, args))
        }
        ("starts_with", Ty::String) => Some(str_pred(
            module,
            bcx,
            env,
            "korr_str_starts_with",
            recv,
            args,
        )),
        ("ends_with", Ty::String) => {
            Some(str_pred(module, bcx, env, "korr_str_ends_with", recv, args))
        }
        ("trim", Ty::String) => Some(call_import(module, bcx, env, "korr_str_trim", &[recv])),
        ("to_upper", Ty::String) => {
            Some(call_import(module, bcx, env, "korr_str_to_upper", &[recv]))
        }
        ("to_lower", Ty::String) => {
            Some(call_import(module, bcx, env, "korr_str_to_lower", &[recv]))
        }
        _ => None,
    }
}

fn gen_unwrap_or(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    recv: Value,
    payload_ty: &Ty,
    want_tag_eq: i64,
    default_expr: &Expr,
) -> Value {
    let cl_p = cl_ty(payload_ty);
    let out = bcx.declare_var(cl_p);
    let tag = bcx.ins().load(types::I64, MemFlagsData::trusted(), recv, 0);
    let want = bcx.ins().iconst(types::I64, want_tag_eq);
    let is_present = bcx.ins().icmp(IntCC::Equal, tag, want);
    let ok_bb = bcx.create_block();
    let def_bb = bcx.create_block();
    let join = bcx.create_block();
    bcx.ins().brif(is_present, ok_bb, &[], def_bb, &[]);
    bcx.switch_to_block(ok_bb);
    let payload = bcx.ins().load(cl_p, MemFlagsData::trusted(), recv, 8);
    bcx.def_var(out, payload);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(def_bb);
    let def_v = gen_expr(module, bcx, env, default_expr);
    bcx.def_var(out, def_v);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(join);
    bcx.use_var(out)
}

fn str_pred(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    symbol: &str,
    recv: Value,
    args: &[Expr],
) -> Value {
    let needle = gen_expr(module, bcx, env, &args[0]);
    call_import(module, bcx, env, symbol, &[recv, needle])
}

fn i64_is_zero(bcx: &mut FunctionBuilder, value: Value) -> Value {
    let zero = bcx.ins().iconst(types::I64, 0);
    cmp_i(bcx, IntCC::Equal, value, zero)
}

// ============================================================================
//  TAGGED ENUMS & PATTERN MATCHING — 16-byte [tag, payload] boxes and linear arm checks
// ============================================================================

// Allocate `[tag: i64, payload: i64]` on the runtime heap. Zero-sized/unit
// variants use the same 16-byte box with an uninitialized payload slot.
fn pack_tag(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    tag: i64,
    payload: &Expr,
) -> Value {
    let bytes = bcx.ins().iconst(types::I64, 16);
    let ptr = call_import(module, bcx, env, "korr_alloc", &[bytes]);
    let tag_v = bcx.ins().iconst(types::I64, tag);
    bcx.ins().store(MemFlagsData::trusted(), tag_v, ptr, 0);
    let val = gen_expr(module, bcx, env, payload);
    bcx.ins().store(MemFlagsData::trusted(), val, ptr, 8);
    ptr
}

fn zero_cl_val(bcx: &mut FunctionBuilder, ty: Type) -> Value {
    if ty == types::F64 {
        bcx.ins().f64const(0.0)
    } else {
        bcx.ins().iconst(types::I64, 0)
    }
}

fn gen_match(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    match_expr: &Expr,
    scrut: &Expr,
    arms: &[ast::Arm],
) -> Value {
    let value = gen_expr(module, bcx, env, scrut);
    let ty = expr_ty(env, scrut);
    let ret_ty = expr_ty(env, match_expr);
    let ret_cl = cl_ty(&ret_ty);
    let is_unit = matches!(ret_ty, Ty::Unit | Ty::Never);
    let join = bcx.create_block();
    let result = bcx.declare_var(ret_cl);
    for arm in arms {
        let body = bcx.create_block();
        let next = bcx.create_block();
        let ok = pattern_ok(module, bcx, env, &arm.pat, value, &ty);
        let flag = truth(bcx, ok);
        let saved_locals = env.locals.clone();
        if let Some(guard) = &arm.guard {
            let guard_bb = bcx.create_block();
            bcx.ins().brif(flag, guard_bb, &[], next, &[]);
            bcx.switch_to_block(guard_bb);
            bind_pat(bcx, env, &arm.pat, value, &ty);
            let g = gen_expr(module, bcx, env, guard);
            let gflag = truth(bcx, g);
            bcx.ins().brif(gflag, body, &[], next, &[]);
            bcx.switch_to_block(body);
        } else {
            bcx.ins().brif(flag, body, &[], next, &[]);
            bcx.switch_to_block(body);
            bind_pat(bcx, env, &arm.pat, value, &ty);
        }
        let val = if let Some(block) = &arm.block {
            gen_block(module, bcx, env, block, !is_unit)
        } else {
            let v = gen_expr(module, bcx, env, &arm.expr);
            if is_unit || matches!(expr_ty(env, &arm.expr), Ty::Unit | Ty::Never) {
                None
            } else {
                Some(v)
            }
        };
        env.locals = saved_locals;
        if !terminated(bcx) {
            let out_v = val.unwrap_or_else(|| zero_cl_val(bcx, ret_cl));
            bcx.def_var(result, out_v);
            bcx.ins().jump(join, &[]);
        }
        bcx.switch_to_block(next);
    }
    // Exhaustiveness fallback: if no arm matched at runtime, trip `korr_assert(0)`.
    let zero_i = bcx.ins().iconst(types::I64, 0);
    call_import(module, bcx, env, "korr_assert", &[zero_i]);
    let fallback = zero_cl_val(bcx, ret_cl);
    bcx.def_var(result, fallback);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(join);
    bcx.use_var(result)
}

fn lit_pat_eq(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    e: &Expr,
    value: Value,
) -> Value {
    match &e.kind {
        ExprKind::Int(n) => {
            let lit = bcx.ins().iconst(types::I64, *n);
            cmp_i(bcx, IntCC::Equal, value, lit)
        }
        ExprKind::Bool(b) => {
            let lit = bcx.ins().iconst(types::I64, i64::from(*b));
            cmp_i(bcx, IntCC::Equal, value, lit)
        }
        ExprKind::Float(f) => {
            let lit = bcx.ins().f64const(*f);
            cmp_f(bcx, FloatCC::Equal, value, lit)
        }
        ExprKind::Str(s) => {
            let lit = gen_str_lit(module, bcx, env, s);
            call_import(module, bcx, env, "korr_str_eq", &[value, lit])
        }
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => match &expr.kind {
            ExprKind::Int(n) => {
                let lit = bcx.ins().iconst(types::I64, n.wrapping_neg());
                cmp_i(bcx, IntCC::Equal, value, lit)
            }
            ExprKind::Float(f) => {
                let lit = bcx.ins().f64const(-*f);
                cmp_f(bcx, FloatCC::Equal, value, lit)
            }
            _ => bcx.ins().iconst(types::I64, 0),
        },
        _ => bcx.ins().iconst(types::I64, 0),
    }
}

fn pattern_ok(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    pat: &Pat,
    value: Value,
    ty: &Ty,
) -> Value {
    match pat {
        Pat::Wild | Pat::Bind(_, _) => bcx.ins().iconst(types::I64, 1),
        Pat::Lit(e) => lit_pat_eq(module, bcx, env, e, value),
        Pat::Variant { name, fields, .. } => {
            let tag = if is_aggregate(ty) {
                bcx.ins()
                    .load(types::I64, MemFlagsData::trusted(), value, 0)
            } else {
                value
            };
            let want = bcx.ins().iconst(types::I64, tag_of(env, ty, name));
            let tag_ok = cmp_i(bcx, IntCC::Equal, tag, want);
            if fields.is_empty()
                || fields
                    .iter()
                    .all(|f| matches!(f, Pat::Wild | Pat::Bind(_, _)))
            {
                return tag_ok;
            }
            // Nested sub-pattern (e.g. `Some(1)`, `Ok(Some(x))`): only read payload when tag matches.
            let sub = &fields[0];
            let payload_ty = variant_payload_ty(env, ty, name, 0).unwrap_or(Ty::Int);
            let out = bcx.declare_var(types::I64);
            let zero = bcx.ins().iconst(types::I64, 0);
            bcx.def_var(out, zero);
            let check_sub_bb = bcx.create_block();
            let done_bb = bcx.create_block();
            let tag_flag = truth(bcx, tag_ok);
            bcx.ins().brif(tag_flag, check_sub_bb, &[], done_bb, &[]);
            bcx.switch_to_block(check_sub_bb);
            let payload = bcx
                .ins()
                .load(cl_ty(&payload_ty), MemFlagsData::trusted(), value, 8);
            let sub_ok = pattern_ok(module, bcx, env, sub, payload, &payload_ty);
            bcx.def_var(out, sub_ok);
            bcx.ins().jump(done_bb, &[]);
            bcx.switch_to_block(done_bb);
            bcx.use_var(out)
        }
        Pat::Tuple(_, _) | Pat::Or(_) | Pat::Range { .. } | Pat::Struct { .. } => {
            bcx.ins().iconst(types::I64, 0)
        }
    }
}

fn variant_payload_ty(env: &Env, ty: &Ty, name: &str, idx: usize) -> Option<Ty> {
    match ty {
        Ty::Result(ok, err) if idx == 0 => Some(if name == "Ok" {
            (**ok).clone()
        } else {
            (**err).clone()
        }),
        Ty::Named { path, args } => {
            let en = env.ck.index.enums.iter().find(|e| &e.path == path)?;
            let var = en.variants.iter().find(|v| v.0 == name)?;
            let raw = var.1.get(idx)?;
            let mut map = HashMap::new();
            for (g, a) in en.generics.iter().zip(args.iter()) {
                map.insert(g.clone(), a.clone());
            }
            Some(apply(raw, &map))
        }
        _ => None,
    }
}

fn bind_pat(bcx: &mut FunctionBuilder, env: &mut Env, pat: &Pat, value: Value, ty: &Ty) {
    match pat {
        Pat::Variant { name, fields, .. } => {
            if let Some(sub) = fields.first() {
                if !matches!(sub, Pat::Wild) {
                    let payload_ty = variant_payload_ty(env, ty, name, 0).unwrap_or(Ty::Int);
                    let payload =
                        bcx.ins()
                            .load(cl_ty(&payload_ty), MemFlagsData::trusted(), value, 8);
                    bind_pat(bcx, env, sub, payload, &payload_ty);
                }
            }
        }
        Pat::Bind(n, _) => {
            let var = bcx.declare_var(cl_ty(ty));
            bcx.def_var(var, value);
            env.locals.insert(n.clone(), var);
        }
        _ => {}
    }
}

fn unit_tag(env: &Env, name: &str, ty: &Ty) -> Option<i64> {
    let Ty::Named { path, .. } = ty else {
        return None;
    };
    let en = env.ck.index.enums.iter().find(|e| &e.path == path)?;
    let (index, var) = en.variants.iter().enumerate().find(|(_, v)| v.0 == name)?;
    if var.1.is_empty() {
        Some(index as i64)
    } else {
        None
    }
}

fn tag_of(env: &Env, ty: &Ty, name: &str) -> i64 {
    match ty {
        Ty::Result(_, _) if name == "Ok" => 0,
        Ty::Result(_, _) => 1,
        Ty::Named { path, .. } => env
            .ck
            .index
            .enums
            .iter()
            .find(|e| &e.path == path)
            .and_then(|e| e.variants.iter().position(|v| v.0 == name))
            .unwrap_or(0) as i64,
        _ => 0,
    }
}

fn is_aggregate(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Named { .. } | Ty::Result(_, _) | Ty::Vec(_) | Ty::String
    )
}

fn field_offset(env: &Env, base: &Expr, name: &str) -> i32 {
    let ty = expr_ty(env, base);
    let Ty::Named { path, .. } = ty else {
        return 0;
    };
    let Some(s) = env.ck.index.structs.iter().find(|s| s.path == path) else {
        return 0;
    };
    let idx = s.fields.iter().position(|(n, _)| n == name).unwrap_or(0);
    (idx * 8) as i32
}

fn expr_ty(env: &Env, e: &Expr) -> Ty {
    env.ck
        .exprs
        .get(&e.id)
        .map(|t| apply(t, env.subst))
        .unwrap_or(Ty::Int)
}

// ============================================================================
//  RUNTIME IMPORTS & HOST SYMBOLS — declare korr_* FFI and wire up JITBuilder
// ============================================================================

fn call_id(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    key: &str,
    args: &[Value],
    ret: &Ty,
) -> Value {
    let id = env.ids[key];
    let fref = module.declare_func_in_func(id, bcx.func);
    let inst = bcx.ins().call(fref, args);
    if matches!(ret, Ty::Unit) {
        bcx.ins().iconst(types::I64, 0)
    } else {
        bcx.inst_results(inst)[0]
    }
}

fn call_import(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &Env,
    name: &str,
    args: &[Value],
) -> Value {
    let id = env.imports[name];
    let fref = module.declare_func_in_func(id, bcx.func);
    let inst = bcx.ins().call(fref, args);
    let results = bcx.inst_results(inst);
    if results.is_empty() {
        bcx.ins().iconst(types::I64, 0)
    } else {
        results[0]
    }
}

fn declare_imports(ck: &Checked, module: &mut JITModule, imports: &mut HashMap<String, FuncId>) {
    fn decl(
        module: &mut JITModule,
        imports: &mut HashMap<String, FuncId>,
        name: &str,
        params: usize,
        ret: bool,
    ) {
        let mut sig = module.make_signature();
        for _ in 0..params {
            sig.params.push(AbiParam::new(types::I64));
        }
        if ret {
            sig.returns.push(AbiParam::new(types::I64));
        }
        let id = module
            .declare_function(name, Linkage::Import, &sig)
            .expect("import");
        imports.insert(name.to_string(), id);
    }
    decl(module, imports, "korr_assert", 1, false);
    decl(module, imports, "korr_bounds_fail", 1, false);
    decl(module, imports, "korr_div_zero", 0, false);
    decl(module, imports, "korr_print_i64", 1, false);
    decl(module, imports, "korr_print_str", 1, false);
    decl(module, imports, "korr_str_new", 2, true);
    decl(module, imports, "korr_str_eq", 2, true);
    decl(module, imports, "korr_str_len", 1, true);
    decl(module, imports, "korr_str_contains", 2, true);
    decl(module, imports, "korr_str_starts_with", 2, true);
    decl(module, imports, "korr_str_ends_with", 2, true);
    decl(module, imports, "korr_str_trim", 1, true);
    decl(module, imports, "korr_str_to_upper", 1, true);
    decl(module, imports, "korr_str_to_lower", 1, true);
    decl(module, imports, "korr_str_concat", 2, true);
    decl(module, imports, "korr_i64_to_str", 1, true);
    decl(module, imports, "korr_u64_to_str", 1, true);
    decl(module, imports, "korr_bool_to_str", 1, true);
    decl(module, imports, "korr_alloc", 1, true);
    decl(module, imports, "korr_vec_new", 1, true);
    decl(module, imports, "korr_vec_push_i64", 2, false);
    decl(module, imports, "korr_vec_pop_opt", 1, true);
    decl(module, imports, "korr_vec_len", 1, true);
    decl(module, imports, "korr_vec_get_i64", 2, true);
    decl(module, imports, "korr_vec_get_opt", 2, true);
    decl(module, imports, "korr_vec_set_i64", 3, false);
    decl(module, imports, "korr_map_new", 1, true);
    decl(module, imports, "korr_map_insert_i64", 3, false);
    decl(module, imports, "korr_map_insert_str", 3, false);
    decl(module, imports, "korr_map_get_i64_opt", 2, true);
    decl(module, imports, "korr_map_get_str_opt", 2, true);
    decl(module, imports, "korr_map_has_i64", 2, true);
    decl(module, imports, "korr_map_has_str", 2, true);
    decl(module, imports, "korr_map_remove_i64_opt", 2, true);
    decl(module, imports, "korr_map_remove_str_opt", 2, true);
    decl(module, imports, "korr_map_len", 1, true);
    let mut f64_str = module.make_signature();
    f64_str.params.push(AbiParam::new(types::F64));
    f64_str.returns.push(AbiParam::new(types::I64));
    let f64_str_id = module
        .declare_function("korr_f64_to_str", Linkage::Import, &f64_str)
        .expect("import");
    imports.insert("korr_f64_to_str".to_string(), f64_str_id);
    let mut frem = module.make_signature();
    frem.params.push(AbiParam::new(types::F64));
    frem.params.push(AbiParam::new(types::F64));
    frem.returns.push(AbiParam::new(types::F64));
    let frem_id = module
        .declare_function("korr_frem", Linkage::Import, &frem)
        .expect("import");
    imports.insert("korr_frem".to_string(), frem_id);
    let mut pf = module.make_signature();
    pf.params.push(AbiParam::new(types::F64));
    let pf_id = module
        .declare_function("korr_print_f64", Linkage::Import, &pf)
        .expect("import");
    imports.insert("korr_print_f64".to_string(), pf_id);
    for f in &ck.index.funcs {
        if f.abi.as_deref() == Some("C") {
            let name = f.path.last().unwrap();
            let ret = !matches!(f.ret, Ty::Unit);
            decl(module, imports, name, f.params.len(), ret);
        }
    }
}

// C-ABI shims for things `korr-rt` doesn't export directly (or where Cranelift's
// libcall ABI differs, like `frem` and `i32` wrapping `abs`).
extern "C" fn host_abs(x: i64) -> i64 {
    i64::from((x as i32).wrapping_abs())
}

extern "C" fn host_frem(a: f64, b: f64) -> f64 {
    a % b
}

extern "C" fn host_print_f64(x: f64) {
    println!("{x}");
}

extern "C" fn host_div_zero() {
    eprintln!("division by zero");
    korr_rt::korr_assert(0);
}

extern "C" fn host_bounds_fail(condition: i64) {
    if condition == 0 {
        JIT_RUNTIME_TRAP.with(|trap| trap.set(true));
    }
    korr_rt::korr_assert(condition);
}

/// # Safety
/// `s` must be null or point to a live `KStr`.
unsafe fn kstr_as_bytes<'a>(s: *const korr_rt::KStr) -> &'a [u8] {
    if s.is_null() {
        return &[];
    }
    let k = unsafe { &*s };
    if k.ptr.is_null() || k.len == 0 || k.len > isize::MAX as usize {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(k.ptr, k.len) }
    }
}

fn alloc_kstr_from_bytes(bytes: &[u8]) -> *mut korr_rt::KStr {
    let Ok(len) = i64::try_from(bytes.len()) else {
        return std::ptr::null_mut();
    };
    unsafe { korr_rt::korr_str_new(bytes.as_ptr(), len) }
}

/// # Safety
/// `a` and `b` must each be null or point to a live `KStr`.
unsafe extern "C" fn host_str_concat(
    a: *const korr_rt::KStr,
    b: *const korr_rt::KStr,
) -> *mut korr_rt::KStr {
    let ab = unsafe { kstr_as_bytes(a) };
    let bb = unsafe { kstr_as_bytes(b) };
    let mut out = Vec::new();
    if out.try_reserve_exact(ab.len() + bb.len()).is_err() {
        return std::ptr::null_mut();
    }
    out.extend_from_slice(ab);
    out.extend_from_slice(bb);
    alloc_kstr_from_bytes(&out)
}

extern "C" fn host_i64_to_str(x: i64) -> *mut korr_rt::KStr {
    alloc_kstr_from_bytes(x.to_string().as_bytes())
}

extern "C" fn host_u64_to_str(x: u64) -> *mut korr_rt::KStr {
    alloc_kstr_from_bytes(x.to_string().as_bytes())
}

extern "C" fn host_bool_to_str(x: i64) -> *mut korr_rt::KStr {
    alloc_kstr_from_bytes(if x != 0 { b"true" } else { b"false" })
}

extern "C" fn host_f64_to_str(x: f64) -> *mut korr_rt::KStr {
    alloc_kstr_from_bytes(format!("{x}").as_bytes())
}

fn pack_opt_some(val: i64) -> *mut u8 {
    Box::into_raw(Box::new([1_i64, val])).cast()
}

fn pack_opt_none() -> *mut u8 {
    Box::into_raw(Box::new([0_i64, 0_i64])).cast()
}

/// # Safety
/// `v` must be null or point to a live `KVec`.
unsafe extern "C" fn host_vec_pop_opt(v: *mut korr_rt::KVec) -> *mut u8 {
    if unsafe { korr_rt::korr_vec_len(v) } > 0 {
        pack_opt_some(unsafe { korr_rt::korr_vec_pop_i64(v) })
    } else {
        pack_opt_none()
    }
}

/// # Safety
/// `v` must be null or point to a live `KVec`.
unsafe extern "C" fn host_vec_get_opt(v: *const korr_rt::KVec, i: i64) -> *mut u8 {
    let len = unsafe { korr_rt::korr_vec_len(v) };
    if i >= 0 && i < len {
        pack_opt_some(unsafe { korr_rt::korr_vec_get_i64(v, i) })
    } else {
        pack_opt_none()
    }
}

/// # Safety
/// `m` must be null or point to a live `KMap`.
unsafe extern "C" fn host_map_get_i64_opt(m: *const korr_rt::KMap, k: i64) -> *mut u8 {
    if unsafe { korr_rt::korr_map_has_i64(m, k) } != 0 {
        pack_opt_some(unsafe { korr_rt::korr_map_get_i64(m, k) })
    } else {
        pack_opt_none()
    }
}

/// # Safety
/// `m` must be null or point to a live `KMap`, and `k` null or live `KStr`.
unsafe extern "C" fn host_map_get_str_opt(
    m: *const korr_rt::KMap,
    k: *const korr_rt::KStr,
) -> *mut u8 {
    if unsafe { korr_rt::korr_map_has_str(m, k) } != 0 {
        pack_opt_some(unsafe { korr_rt::korr_map_get_str(m, k) })
    } else {
        pack_opt_none()
    }
}

/// # Safety
/// `m` must be null or point to a live `KMap`.
unsafe extern "C" fn host_map_remove_i64_opt(m: *mut korr_rt::KMap, k: i64) -> *mut u8 {
    if unsafe { korr_rt::korr_map_has_i64(m, k) } != 0 {
        pack_opt_some(unsafe { korr_rt::korr_map_remove_i64(m, k) })
    } else {
        pack_opt_none()
    }
}

/// # Safety
/// `m` must be null or point to a live `KMap`, and `k` null or live `KStr`.
unsafe extern "C" fn host_map_remove_str_opt(
    m: *mut korr_rt::KMap,
    k: *const korr_rt::KStr,
) -> *mut u8 {
    if unsafe { korr_rt::korr_map_has_str(m, k) } != 0 {
        pack_opt_some(unsafe { korr_rt::korr_map_remove_str(m, k) })
    } else {
        pack_opt_none()
    }
}

// Bind every `korr_*` runtime symbol and host shim into Cranelift's JIT symbol table.
// Miss one here and `finalize_definitions()` will complain loudly at link time.
fn register_hosts(builder: &mut JITBuilder) {
    builder.symbol("korr_assert", (korr_rt::korr_assert as *const ()).cast());
    builder.symbol("korr_bounds_fail", (host_bounds_fail as *const ()).cast());
    builder.symbol(
        "korr_print_i64",
        (korr_rt::korr_print_i64 as *const ()).cast(),
    );
    builder.symbol(
        "korr_print_str",
        (korr_rt::korr_print_str as *const ()).cast(),
    );
    builder.symbol("korr_str_new", (korr_rt::korr_str_new as *const ()).cast());
    builder.symbol("korr_str_eq", (korr_rt::korr_str_eq as *const ()).cast());
    builder.symbol("korr_str_len", (korr_rt::korr_str_len as *const ()).cast());
    builder.symbol(
        "korr_str_contains",
        (korr_rt::korr_str_contains as *const ()).cast(),
    );
    builder.symbol(
        "korr_str_starts_with",
        (korr_rt::korr_str_starts_with as *const ()).cast(),
    );
    builder.symbol(
        "korr_str_ends_with",
        (korr_rt::korr_str_ends_with as *const ()).cast(),
    );
    builder.symbol(
        "korr_str_trim",
        (korr_rt::korr_str_trim as *const ()).cast(),
    );
    builder.symbol(
        "korr_str_to_upper",
        (korr_rt::korr_str_to_upper as *const ()).cast(),
    );
    builder.symbol(
        "korr_str_to_lower",
        (korr_rt::korr_str_to_lower as *const ()).cast(),
    );
    builder.symbol("korr_str_concat", (host_str_concat as *const ()).cast());
    builder.symbol("korr_i64_to_str", (host_i64_to_str as *const ()).cast());
    builder.symbol("korr_u64_to_str", (host_u64_to_str as *const ()).cast());
    builder.symbol("korr_bool_to_str", (host_bool_to_str as *const ()).cast());
    builder.symbol("korr_f64_to_str", (host_f64_to_str as *const ()).cast());
    builder.symbol("korr_alloc", (korr_rt::korr_alloc as *const ()).cast());
    builder.symbol("korr_vec_new", (korr_rt::korr_vec_new as *const ()).cast());
    builder.symbol(
        "korr_vec_push_i64",
        (korr_rt::korr_vec_push_i64 as *const ()).cast(),
    );
    builder.symbol("korr_vec_pop_opt", (host_vec_pop_opt as *const ()).cast());
    builder.symbol("korr_vec_len", (korr_rt::korr_vec_len as *const ()).cast());
    builder.symbol(
        "korr_vec_get_i64",
        (korr_rt::korr_vec_get_i64 as *const ()).cast(),
    );
    builder.symbol("korr_vec_get_opt", (host_vec_get_opt as *const ()).cast());
    builder.symbol(
        "korr_vec_set_i64",
        (korr_rt::korr_vec_set_i64 as *const ()).cast(),
    );
    builder.symbol("korr_map_new", (korr_rt::korr_map_new as *const ()).cast());
    builder.symbol(
        "korr_map_insert_i64",
        (korr_rt::korr_map_insert_i64 as *const ()).cast(),
    );
    builder.symbol(
        "korr_map_insert_str",
        (korr_rt::korr_map_insert_str as *const ()).cast(),
    );
    builder.symbol(
        "korr_map_get_i64_opt",
        (host_map_get_i64_opt as *const ()).cast(),
    );
    builder.symbol(
        "korr_map_get_str_opt",
        (host_map_get_str_opt as *const ()).cast(),
    );
    builder.symbol(
        "korr_map_has_i64",
        (korr_rt::korr_map_has_i64 as *const ()).cast(),
    );
    builder.symbol(
        "korr_map_has_str",
        (korr_rt::korr_map_has_str as *const ()).cast(),
    );
    builder.symbol(
        "korr_map_remove_i64_opt",
        (host_map_remove_i64_opt as *const ()).cast(),
    );
    builder.symbol(
        "korr_map_remove_str_opt",
        (host_map_remove_str_opt as *const ()).cast(),
    );
    builder.symbol("korr_map_len", (korr_rt::korr_map_len as *const ()).cast());
    builder.symbol("abs", (host_abs as *const ()).cast());
    builder.symbol("korr_frem", (host_frem as *const ()).cast());
    builder.symbol("korr_print_f64", (host_print_f64 as *const ()).cast());
    builder.symbol("korr_div_zero", (host_div_zero as *const ()).cast());
}

// ============================================================================
//  TESTS — smoke-checking the host shims
// ============================================================================

#[cfg(test)]
mod tests {
    use super::host_abs;

    #[test]
    fn host_abs_i32_min_wraps() {
        assert_eq!(host_abs(-2147483648), -2147483648);
        assert_eq!(host_abs(-3), 3);
        assert_eq!(host_abs(3), 3);
    }
}
