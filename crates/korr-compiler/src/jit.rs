//! Cranelift JIT for `@test` functions.
//!
//! Values are `i64` (pointers for strings, vectors, structs, enums, and results)
//! or `f64`. Host helpers are the `korr_*` symbols in `korr-rt`.

use std::collections::HashMap;
use std::mem::transmute;

use cranelift::codegen::ir::MemFlagsData;
use cranelift::prelude::*;
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{FuncId, Linkage, Module, default_libcall_names};

use crate::ast::{self, BinOp, Else, Expr, ExprKind, Pat, Stmt, StmtKind, UnOp};
use crate::check::{apply, Checked, FuncInfo, Ty};
use crate::diag::to_json;

pub fn run_tests(ck: &Checked) -> Result<(), String> {
    if !ck.errors.is_empty() {
        return Err(to_json(&ck.errors));
    }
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
    for func in ck.index.funcs.iter().filter(|f| f.test) {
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
        define_job(&mut module, &mut ctx, &mut func_ctx, ck, job, &ids, &imports)?;
    }
    module.finalize_definitions().map_err(|e| e.to_string())?;

    for func in ck.index.funcs.iter().filter(|f| f.test) {
        let key = job_key(func, &HashMap::new());
        let id = ids[&key];
        let ptr = module.get_finalized_function(id);
        korr_rt::reset_assert();
        let code: extern "C" fn() = unsafe { transmute(ptr) };
        code();
        if korr_rt::assert_failed() {
            return Err(format!("assert failed in {}", func.path.last().unwrap()));
        }
    }
    Ok(())
}

struct Job {
    key: String,
    func: usize,
    subst: HashMap<String, Ty>,
}

fn is_method(ck: &Checked, func: &FuncInfo) -> bool {
    let Some(parent) = func.path.get(func.path.len().wrapping_sub(2)) else {
        return false;
    };
    ck.index.structs.iter().any(|s| s.path.last() == Some(parent))
        || ck.index.enums.iter().any(|e| e.path.last() == Some(parent))
}

fn job_key(func: &FuncInfo, subst: &HashMap<String, Ty>) -> String {
    let mut parts: Vec<_> = subst.iter().map(|(k, v)| format!("{k}={}", v.korr())).collect();
    parts.sort();
    format!("{}[{}]", func.path.join("::"), parts.join(","))
}

fn discover(ck: &Checked, func: &FuncInfo, subst: &HashMap<String, Ty>, jobs: &mut Vec<Job>) {
    let key = job_key(func, subst);
    if jobs.iter().any(|j| j.key == key) {
        return;
    }
    let idx = ck.index.funcs.iter().position(|f| f.path == func.path).unwrap();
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

fn walk_block(ck: &Checked, b: &ast::Block, subst: &HashMap<String, Ty>, out: &mut Vec<(usize, HashMap<String, Ty>)>) {
    for s in &b.stmts {
        walk_stmt(ck, s, subst, out);
    }
}

fn walk_stmt(ck: &Checked, s: &Stmt, subst: &HashMap<String, Ty>, out: &mut Vec<(usize, HashMap<String, Ty>)>) {
    match &s.kind {
        StmtKind::Let { init, .. } => walk_expr(ck, init, subst, out),
        StmtKind::Return(e) | StmtKind::Expr(e) => walk_expr(ck, e, subst, out),
        StmtKind::While { cond, body } => {
            walk_expr(ck, cond, subst, out);
            walk_block(ck, body, subst, out);
        }
        StmtKind::For { start, end, body, .. } => {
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
        StmtKind::Assign { place, expr } => {
            walk_expr(ck, place, subst, out);
            walk_expr(ck, expr, subst, out);
        }
    }
}

fn walk_expr(ck: &Checked, e: &Expr, subst: &HashMap<String, Ty>, out: &mut Vec<(usize, HashMap<String, Ty>)>) {
    match &e.kind {
        ExprKind::Call { callee, args } => {
            if let Some((id, sub)) = call_target(ck, callee, args, subst) {
                out.push((id, sub));
            }
            walk_expr(ck, callee, subst, out);
            for a in args {
                walk_expr(ck, a, subst, out);
            }
        }
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) | ExprKind::Field { expr, .. } | ExprKind::Cast { expr, .. } => {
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
        ExprKind::Struct { fields, .. } => {
            for (_, v) in fields {
                walk_expr(ck, v, subst, out);
            }
        }
        ExprKind::Match { expr, arms } => {
            walk_expr(ck, expr, subst, out);
            for arm in arms {
                walk_expr(ck, &arm.expr, subst, out);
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
    let ExprKind::Path(path) = &callee.kind else {
        return None;
    };
    if path.segs.len() != 1 {
        return None;
    }
    let name = &path.segs[0].name;
    if matches!(name.as_str(), "assert" | "print" | "Ok" | "Err" | "Some" | "None") {
        return None;
    }
    let func = ck.index.funcs.iter().find(|f| {
        f.abi.is_none()
            && !is_method(ck, f)
            && f.path.last().map(String::as_str) == Some(name.as_str())
    })?;
    let mut sub = HashMap::new();
    for (p, a) in func.params.iter().zip(args.iter()) {
        if let (Ty::Param(n), Some(got)) = (&p.ty, ck.exprs.get(&a.id)) {
            sub.insert(n.clone(), apply(got, subst));
        }
    }
    let id = ck.index.funcs.iter().position(|f| f.path == func.path)?;
    Some((id, sub))
}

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
        let mut locals = HashMap::new();
        for (p, val) in func.params.iter().zip(params) {
            let ty = apply(&p.ty, &job.subst);
            let var = bcx.declare_var(cl_ty(&ty));
            bcx.def_var(var, val);
            locals.insert(p.name.clone(), var);
        }
        let mut env = Env {
            ck,
            subst: &job.subst,
            ids,
            imports,
            locals,
            loops: Vec::new(),
        };
        let tail = gen_block(module, &mut bcx, &mut env, func.body.as_ref().unwrap(), !matches!(func.ret, Ty::Unit));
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
    module.define_function(id, ctx).map_err(|e| e.to_string())?;
    module.clear_context(ctx);
    Ok(())
}

struct Env<'a> {
    ck: &'a Checked,
    subst: &'a HashMap<String, Ty>,
    ids: &'a HashMap<String, FuncId>,
    imports: &'a HashMap<String, FuncId>,
    locals: HashMap<String, Variable>,
    loops: Vec<(Block, Block)>,
}

fn gen_block(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    block: &ast::Block,
    value: bool,
) -> Option<Value> {
    let last = block.stmts.len().saturating_sub(1);
    let mut tail = None;
    for (i, stmt) in block.stmts.iter().enumerate() {
        if terminated(&bcx) {
            break;
        }
        tail = gen_stmt(module, bcx, env, stmt, value && i == last);
    }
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
        StmtKind::Let { name, init, .. } => {
            let ty = expr_ty(env, init);
            let var = bcx.declare_var(cl_ty(&ty));
            let v = gen_expr(module, bcx, env, init);
            bcx.def_var(var, v);
            env.locals.insert(name.clone(), var);
            None
        }
        StmtKind::Return(e) => {
            let v = gen_expr(module, bcx, env, e);
            if matches!(expr_ty(env, e), Ty::Unit) {
                bcx.ins().return_(&[]);
            } else {
                bcx.ins().return_(&[v]);
            }
            None
        }
        StmtKind::Assign { place, expr } => {
            let v = gen_expr(module, bcx, env, expr);
            gen_store(module, bcx, env, place, v);
            None
        }
        StmtKind::Break => {
            if let Some((_, exit_bb)) = env.loops.last().copied() {
                bcx.ins().jump(exit_bb, &[]);
            }
            None
        }
        StmtKind::Continue => {
            if let Some((step, _)) = env.loops.last().copied() {
                bcx.ins().jump(step, &[]);
            }
            None
        }
        StmtKind::For { name, start, end, body } => {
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
            let flag = cmp_i(bcx, IntCC::SignedLessThan, iv, end_v);
            let cond = truth(bcx, flag);
            bcx.ins().brif(cond, body_bb, &[], exit_bb, &[]);
            bcx.switch_to_block(body_bb);
            env.loops.push((step, exit_bb));
            let _ = gen_block(module, bcx, env, body, false);
            env.loops.pop();
            if !terminated(&bcx) {
                bcx.ins().jump(step, &[]);
            }
            bcx.switch_to_block(step);
            let cur = bcx.use_var(var);
            let one = bcx.ins().iconst(types::I64, 1);
            let next = bcx.ins().iadd(cur, one);
            bcx.def_var(var, next);
            bcx.ins().jump(header, &[]);
            bcx.switch_to_block(exit_bb);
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
            env.loops.push((header, exit_bb));
            let _ = gen_block(module, bcx, env, body, false);
            env.loops.pop();
            if !terminated(&bcx) {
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
            bcx.switch_to_block(then_bb);
            let tval = gen_block(module, bcx, env, then, tail);
            if !terminated(&bcx) {
                bcx.ins().jump(join, &[]);
            }
            bcx.switch_to_block(else_bb);
            let eval = match els {
                Some(Else::Block(b)) => gen_block(module, bcx, env, b, tail),
                Some(Else::If(s)) => gen_stmt(module, bcx, env, s, tail),
                None => None,
            };
            if !terminated(&bcx) {
                bcx.ins().jump(join, &[]);
            }
            bcx.switch_to_block(join);
            if tail {
                tval.or(eval)
            } else {
                None
            }
        }
        StmtKind::Expr(e) => {
            let v = gen_expr(module, bcx, env, e);
            if tail && !matches!(expr_ty(env, e), Ty::Unit) {
                Some(v)
            } else {
                None
            }
        }
    }
}

fn gen_store(module: &mut JITModule, bcx: &mut FunctionBuilder, env: &mut Env, place: &Expr, val: Value) {
    match &place.kind {
        ExprKind::Path(p) if p.segs.len() == 1 => {
            let var = env.locals[&p.segs[0].name];
            bcx.def_var(var, val);
        }
        ExprKind::Field { expr, name } => {
            let base = gen_expr(module, bcx, env, expr);
            let offset = field_offset(env, expr, name);
            bcx.ins().store(MemFlagsData::trusted(), val, base, offset);
        }
        ExprKind::Index { expr, index } => {
            let base = gen_expr(module, bcx, env, expr);
            let i = gen_expr(module, bcx, env, index);
            call_import(module, bcx, env, "korr_vec_set_i64", &[base, i, val]);
        }
        _ => {}
    }
}

fn gen_expr(module: &mut JITModule, bcx: &mut FunctionBuilder, env: &mut Env, e: &Expr) -> Value {
    match &e.kind {
        ExprKind::Int(n) => bcx.ins().iconst(types::I64, *n),
        ExprKind::Float(n) => bcx.ins().f64const(*n),
        ExprKind::Bool(b) => bcx.ins().iconst(types::I64, i64::from(*b)),
        ExprKind::Str(s) => {
            let leaked: &'static [u8] = Box::leak(s.clone().into_bytes().into_boxed_slice());
            let ptr = bcx.ins().iconst(types::I64, leaked.as_ptr() as i64);
            let len = bcx.ins().iconst(types::I64, leaked.len() as i64);
            call_import(module, bcx, env, "korr_str_new", &[ptr, len])
        }
        ExprKind::Path(p) if p.segs.len() == 1 => {
            if let Some(var) = env.locals.get(&p.segs[0].name) {
                return bcx.use_var(*var);
            }
            let ty = expr_ty(env, e);
            if let Some(tag) = unit_tag(env, &p.segs[0].name, &ty) {
                let bytes = bcx.ins().iconst(types::I64, 16);
                let ptr = call_import(module, bcx, env, "korr_alloc", &[bytes]);
                let tag_v = bcx.ins().iconst(types::I64, tag);
                bcx.ins().store(MemFlagsData::trusted(), tag_v, ptr, 0);
                return ptr;
            }
            bcx.ins().iconst(types::I64, 0)
        }
        ExprKind::Unary { op, expr } => {
            let v = gen_expr(module, bcx, env, expr);
            match op {
                UnOp::Neg => {
                    let z = bcx.ins().iconst(types::I64, 0);
                    bcx.ins().isub(z, v)
                }
                UnOp::Not => {
                    let one = bcx.ins().iconst(types::I64, 1);
                    bcx.ins().bxor(v, one)
                }
            }
        }
        ExprKind::Binary { op, left, right } => {
            let l = gen_expr(module, bcx, env, left);
            let r = gen_expr(module, bcx, env, right);
            gen_bin(bcx, *op, l, r)
        }
        ExprKind::Call { callee, args } => gen_call(module, bcx, env, callee, args, e),
        ExprKind::Index { expr, index } => {
            let base = gen_expr(module, bcx, env, expr);
            let i = gen_expr(module, bcx, env, index);
            call_import(module, bcx, env, "korr_vec_get_i64", &[base, i])
        }
        ExprKind::Field { expr, name } => {
            let base = gen_expr(module, bcx, env, expr);
            let offset = field_offset(env, expr, name);
            bcx.ins().load(types::I64, MemFlagsData::trusted(), base, offset)
        }
        ExprKind::Cast { expr, .. } => gen_expr(module, bcx, env, expr),
        ExprKind::Try(inner) => {
            let ptr = gen_expr(module, bcx, env, inner);
            let tag = bcx.ins().load(types::I64, MemFlagsData::trusted(), ptr, 0);
            let err_bb = bcx.create_block();
            let ok_bb = bcx.create_block();
            let nz = truth(bcx, tag);
            bcx.ins().brif(nz, err_bb, &[], ok_bb, &[]);
            bcx.switch_to_block(err_bb);
            bcx.ins().return_(&[ptr]);
            bcx.switch_to_block(ok_bb);
            bcx.ins().load(types::I64, MemFlagsData::trusted(), ptr, 8)
        }
        ExprKind::Struct { fields, .. } => {
            let size = (fields.len().max(1) * 8) as i64;
            let size_v = bcx.ins().iconst(types::I64, size);
            let ptr = call_import(module, bcx, env, "korr_alloc", &[size_v]);
            for (i, (_, v)) in fields.iter().enumerate() {
                let val = gen_expr(module, bcx, env, v);
                bcx.ins().store(MemFlagsData::trusted(), val, ptr, (i * 8) as i32);
            }
            ptr
        }
        ExprKind::Match { expr, arms } => gen_match(module, bcx, env, expr, arms),
        ExprKind::Path(_) => bcx.ins().iconst(types::I64, 0),
    }
}

fn gen_bin(bcx: &mut FunctionBuilder, op: BinOp, l: Value, r: Value) -> Value {
    let ins = bcx.ins();
    match op {
        BinOp::Add => ins.iadd(l, r),
        BinOp::Sub => ins.isub(l, r),
        BinOp::Mul => ins.imul(l, r),
        BinOp::Div => ins.sdiv(l, r),
        BinOp::Rem => ins.srem(l, r),
        BinOp::Eq => cmp_i(bcx, IntCC::Equal, l, r),
        BinOp::Ne => cmp_i(bcx, IntCC::NotEqual, l, r),
        BinOp::Lt => cmp_i(bcx, IntCC::SignedLessThan, l, r),
        BinOp::Gt => cmp_i(bcx, IntCC::SignedGreaterThan, l, r),
        BinOp::Le => cmp_i(bcx, IntCC::SignedLessThanOrEqual, l, r),
        BinOp::Ge => cmp_i(bcx, IntCC::SignedGreaterThanOrEqual, l, r),
        BinOp::And => ins.band(l, r),
        BinOp::Or => ins.bor(l, r),
    }
}

fn cmp_i(bcx: &mut FunctionBuilder, cc: IntCC, l: Value, r: Value) -> Value {
    let c = bcx.ins().icmp(cc, l, r);
    bcx.ins().uextend(types::I64, c)
}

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
        if p.segs.len() == 1 && p.segs[0].name == "print" {
            let v = gen_expr(module, bcx, env, &args[0]);
            let ty = expr_ty(env, &args[0]);
            if matches!(ty, Ty::String) {
                call_import(module, bcx, env, "korr_print_str", &[v]);
            } else {
                call_import(module, bcx, env, "korr_print_i64", &[v]);
            }
            return bcx.ins().iconst(types::I64, 0);
        }
        if p.segs.len() == 1 && (p.segs[0].name == "Ok" || p.segs[0].name == "Err") {
            return pack_tag(module, bcx, env, if p.segs[0].name == "Ok" { 0 } else { 1 }, &args[0]);
        }
        if p.segs.len() == 1 && p.segs[0].name == "Some" {
            return pack_tag(module, bcx, env, variant_tag(env, "Some"), &args[0]);
        }
        if p.segs.first().map(|s| s.name.as_str()) == Some("Vec") && p.segs.last().map(|s| s.name.as_str()) == Some("new") {
            let eight = bcx.ins().iconst(types::I64, 8);
            return call_import(module, bcx, env, "korr_vec_new", &[eight]);
        }
        let name = &p.segs[0].name;
        if let Some(func) = env.ck.index.funcs.iter().find(|f| {
            f.abi.as_deref() == Some("C") && f.path.last().map(String::as_str) == Some(name.as_str())
        }) {
            let fname = func.path.last().unwrap().clone();
            let vals: Vec<Value> = args.iter().map(|a| gen_expr(module, bcx, env, a)).collect();
            return call_import(module, bcx, env, &fname, &vals);
        }
        if let Some(func) = env.ck.index.funcs.iter().find(|f| {
            f.abi.is_none()
                && !is_method(env.ck, f)
                && f.path.last().map(String::as_str) == Some(name.as_str())
        }) {
            let mut sub = HashMap::new();
            for (param, arg) in func.params.iter().zip(args.iter()) {
                if let Ty::Param(n) = &param.ty {
                    sub.insert(n.clone(), expr_ty(env, arg));
                }
            }
            let key = job_key(func, &sub);
            let vals: Vec<Value> = args.iter().map(|a| gen_expr(module, bcx, env, a)).collect();
            return call_id(module, bcx, env, &key, &vals, &apply(&func.ret, &sub));
        }
    }
    if let ExprKind::Field { expr, name } = &callee.kind {
        let recv = gen_expr(module, bcx, env, expr);
        if name == "push" {
            let v = gen_expr(module, bcx, env, &args[0]);
            call_import(module, bcx, env, "korr_vec_push_i64", &[recv, v]);
            return bcx.ins().iconst(types::I64, 0);
        }
        if name == "len" {
            return call_import(module, bcx, env, "korr_vec_len", &[recv]);
        }
    }
    bcx.ins().iconst(types::I64, 0)
}

fn pack_tag(module: &mut JITModule, bcx: &mut FunctionBuilder, env: &mut Env, tag: i64, payload: &Expr) -> Value {
    let bytes = bcx.ins().iconst(types::I64, 16);
    let ptr = call_import(module, bcx, env, "korr_alloc", &[bytes]);
    let tag_v = bcx.ins().iconst(types::I64, tag);
    bcx.ins().store(MemFlagsData::trusted(), tag_v, ptr, 0);
    let val = gen_expr(module, bcx, env, payload);
    bcx.ins().store(MemFlagsData::trusted(), val, ptr, 8);
    ptr
}

fn gen_match(
    module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    scrut: &Expr,
    arms: &[ast::Arm],
) -> Value {
    let value = gen_expr(module, bcx, env, scrut);
    let ty = expr_ty(env, scrut);
    let join = bcx.create_block();
    let result = bcx.declare_var(types::I64);
    for arm in arms {
        let body = bcx.create_block();
        let next = bcx.create_block();
        let ok = pattern_ok(bcx, env, &arm.pat, value, &ty);
        let flag = truth(bcx, ok);
        bcx.ins().brif(flag, body, &[], next, &[]);
        bcx.switch_to_block(body);
        bind_pat(module, bcx, env, &arm.pat, value, &ty);
        let v = gen_expr(module, bcx, env, &arm.expr);
        if !matches!(expr_ty(env, &arm.expr), Ty::Unit) {
            bcx.def_var(result, v);
        } else {
            let z = bcx.ins().iconst(types::I64, 0);
            bcx.def_var(result, z);
        }
        if !terminated(&bcx) {
            bcx.ins().jump(join, &[]);
        }
        bcx.switch_to_block(next);
    }
    let zero = bcx.ins().iconst(types::I64, 0);
    call_import(module, bcx, env, "korr_assert", &[zero]);
    bcx.def_var(result, zero);
    bcx.ins().jump(join, &[]);
    bcx.switch_to_block(join);
    bcx.use_var(result)
}

fn pattern_ok(bcx: &mut FunctionBuilder, env: &Env, pat: &Pat, value: Value, ty: &Ty) -> Value {
    match pat {
        Pat::Wild(_) | Pat::Bind(_, _) => bcx.ins().iconst(types::I64, 1),
        Pat::Lit(e) => {
            let lit = match &e.kind {
                ExprKind::Int(n) => bcx.ins().iconst(types::I64, *n),
                ExprKind::Bool(b) => bcx.ins().iconst(types::I64, i64::from(*b)),
                _ => bcx.ins().iconst(types::I64, 0),
            };
            cmp_i(bcx, IntCC::Equal, value, lit)
        }
        Pat::Variant { name, .. } => {
            let tag = if is_aggregate(ty) {
                bcx.ins().load(types::I64, MemFlagsData::trusted(), value, 0)
            } else {
                value
            };
            let want = bcx.ins().iconst(types::I64, tag_of(env, ty, name));
            cmp_i(bcx, IntCC::Equal, tag, want)
        }
    }
}

fn bind_pat(
    _module: &mut JITModule,
    bcx: &mut FunctionBuilder,
    env: &mut Env,
    pat: &Pat,
    value: Value,
    ty: &Ty,
) {
    match pat {
        Pat::Variant { fields, .. } => {
            if let Some(Pat::Bind(n, _)) = fields.first() {
                let payload = bcx.ins().load(types::I64, MemFlagsData::trusted(), value, 8);
                let var = bcx.declare_var(types::I64);
                bcx.def_var(var, payload);
                env.locals.insert(n.clone(), var);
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
    let en = env.ck.index.enums.iter().find(|e| &e.path == path || e.path.last() == path.last())?;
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
            .find(|e| &e.path == path || e.path.last() == path.last())
            .and_then(|e| e.variants.iter().position(|v| v.0 == name))
            .unwrap_or(0) as i64,
        _ => 0,
    }
}

fn variant_tag(env: &Env, name: &str) -> i64 {
    env.ck
        .index
        .enums
        .iter()
        .find_map(|e| e.variants.iter().position(|v| v.0 == name))
        .unwrap_or(1) as i64
}

fn is_aggregate(ty: &Ty) -> bool {
    matches!(ty, Ty::Named { .. } | Ty::Result(_, _) | Ty::Vec(_) | Ty::String)
}

fn field_offset(env: &Env, base: &Expr, name: &str) -> i32 {
    let ty = expr_ty(env, base);
    let Ty::Named { path, .. } = ty else {
        return 0;
    };
    let Some(s) = env.ck.index.structs.iter().find(|s| &s.path == &path || s.path.last() == path.last()) else {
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

fn call_import(module: &mut JITModule, bcx: &mut FunctionBuilder, env: &Env, name: &str, args: &[Value]) -> Value {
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
    fn decl(module: &mut JITModule, imports: &mut HashMap<String, FuncId>, name: &str, params: usize, ret: bool) {
        let mut sig = module.make_signature();
        for _ in 0..params {
            sig.params.push(AbiParam::new(types::I64));
        }
        if ret {
            sig.returns.push(AbiParam::new(types::I64));
        }
        let id = module.declare_function(name, Linkage::Import, &sig).expect("import");
        imports.insert(name.to_string(), id);
    }
    decl(module, imports, "korr_assert", 1, false);
    decl(module, imports, "korr_print_i64", 1, false);
    decl(module, imports, "korr_print_str", 1, false);
    decl(module, imports, "korr_str_new", 2, true);
    decl(module, imports, "korr_alloc", 1, true);
    decl(module, imports, "korr_vec_new", 1, true);
    decl(module, imports, "korr_vec_push_i64", 2, false);
    decl(module, imports, "korr_vec_len", 1, true);
    decl(module, imports, "korr_vec_get_i64", 2, true);
    decl(module, imports, "korr_vec_set_i64", 3, false);
    for f in &ck.index.funcs {
        if f.abi.as_deref() == Some("C") {
            let name = f.path.last().unwrap();
            let ret = !matches!(f.ret, Ty::Unit);
            decl(module, imports, name, f.params.len(), ret);
        }
    }
}

fn register_hosts(builder: &mut JITBuilder) {
    unsafe extern "C" {
        fn abs(x: i32) -> i32;
    }
    unsafe extern "C" fn host_abs(x: i64) -> i64 {
        abs(x as i32) as i64
    }
    builder.symbol("korr_assert", (korr_rt::korr_assert as *const ()).cast());
    builder.symbol("korr_print_i64", (korr_rt::korr_print_i64 as *const ()).cast());
    builder.symbol("korr_print_str", (korr_rt::korr_print_str as *const ()).cast());
    builder.symbol("korr_str_new", (korr_rt::korr_str_new as *const ()).cast());
    builder.symbol("korr_alloc", (korr_rt::korr_alloc as *const ()).cast());
    builder.symbol("korr_vec_new", (korr_rt::korr_vec_new as *const ()).cast());
    builder.symbol("korr_vec_push_i64", (korr_rt::korr_vec_push_i64 as *const ()).cast());
    builder.symbol("korr_vec_len", (korr_rt::korr_vec_len as *const ()).cast());
    builder.symbol("korr_vec_get_i64", (korr_rt::korr_vec_get_i64 as *const ()).cast());
    builder.symbol("korr_vec_set_i64", (korr_rt::korr_vec_set_i64 as *const ()).cast());
    builder.symbol("abs", (host_abs as *const ()).cast());
}
