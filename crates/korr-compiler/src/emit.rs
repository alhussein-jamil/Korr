//! Lower checked Korr to Rust source.

use crate::ast::*;
use crate::check::{ty_of, Checked, FuncInfo, Ty};
use crate::diag::to_json;

struct Out {
    buf: String,
    level: usize,
}

impl Out {
    fn line(&mut self, text: &str) {
        for _ in 0..self.level {
            self.buf.push_str("    ");
        }
        self.buf.push_str(text);
        self.buf.push('\n');
    }
}

pub fn emit_checked(checked: &Checked) -> Result<String, String> {
    if !checked.errors.is_empty() {
        return Err(to_json(&checked.errors));
    }
    let mut out = Out {
        buf: String::new(),
        level: 0,
    };
    emit_items(&mut out, checked, &checked.program.items, &[]);
    Ok(out.buf)
}

fn emit_items(out: &mut Out, ck: &Checked, items: &[Item], prefix: &[String]) {
    for item in items {
        match item {
            Item::Struct(s) => emit_struct(out, ck, s),
            Item::Enum(e) => emit_enum(out, ck, e),
            Item::Fn(f) => emit_fn(out, ck, f, prefix, !prefix.is_empty(), None),
            Item::Impl(im) => emit_impl(out, ck, im, prefix),
            Item::Extern(ex) => emit_extern(out, ck, ex, prefix),
            Item::Mod(m) => {
                out.line(&format!("mod {} {{", m.name));
                out.level += 1;
                if let Some(items) = &m.items {
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    emit_items(out, ck, items, &p);
                }
                out.level -= 1;
                out.line("}");
            }
            Item::Use(u) => {
                let path = u
                    .path
                    .segs
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join("::");
                out.line(&format!("use {path};"));
            }
        }
    }
}

fn emit_struct(out: &mut Out, ck: &Checked, s: &StructItem) {
    let ty = Ty::Named {
        path: vec![s.name.clone()],
        args: s.generics.iter().map(|g| Ty::Param(g.clone())).collect(),
    };
    if ck.index.is_copy(&ty) || s.fields.iter().all(|f| ck.index.is_copy(&ty_of(&f.ty, &s.generics))) {
        out.line("#[derive(Clone, Copy)]");
    }
    let gens = gen_list(&s.generics);
    out.line(&format!("pub struct {}{gens} {{", s.name));
    out.level += 1;
    for f in &s.fields {
        out.line(&format!("pub {}: {},", f.name, ty_of(&f.ty, &s.generics).rust()));
    }
    out.level -= 1;
    out.line("}");
}

fn emit_enum(out: &mut Out, _ck: &Checked, e: &EnumItem) {
    out.line("#[derive(Clone, Copy)]");
    let gens = gen_list(&e.generics);
    out.line(&format!("pub enum {}{gens} {{", e.name));
    out.level += 1;
    for v in &e.variants {
        if v.fields.is_empty() {
            out.line(&format!("{},", v.name));
        } else {
            let fs = v
                .fields
                .iter()
                .map(|t| ty_of(t, &e.generics).rust())
                .collect::<Vec<_>>()
                .join(", ");
            out.line(&format!("{}({fs}),", v.name));
        }
    }
    out.level -= 1;
    out.line("}");
}

fn gen_list(g: &[String]) -> String {
    if g.is_empty() {
        String::new()
    } else {
        format!("<{}>", g.join(", "))
    }
}

fn emit_fn(out: &mut Out, ck: &Checked, f: &FnItem, prefix: &[String], public: bool, abi_wrap: Option<&str>) {
    if f.test {
        out.line("#[test]");
    }
    let mut sig = String::new();
    if public {
        sig.push_str("pub ");
    }
    sig.push_str("fn ");
    sig.push_str(&f.name);
    sig.push_str(&gen_list(&f.generics));
    sig.push('(');
    for (i, p) in f.params.iter().enumerate() {
        if i > 0 {
            sig.push_str(", ");
        }
        sig.push_str(&emit_param(ck, p, &f.generics));
    }
    sig.push(')');
    if let Some(ret) = &f.ret {
        sig.push_str(" -> ");
        sig.push_str(&ty_of(ret, &f.generics).rust());
    }
    if f.body.is_none() {
        sig.push(';');
        out.line(&sig);
        return;
    }
    sig.push_str(" {");
    out.line(&sig);
    out.level += 1;
    if let Some(body) = &f.body {
        let value = f.ret.is_some();
        if let Some(abi) = abi_wrap {
            if body.stmts.len() == 1 {
                if let StmtKind::Expr(e) = &body.stmts[0].kind {
                    let call = emit_expr(ck, e, prefix);
                    out.line(&format!("unsafe {{ {abi}::{call} }}"));
                }
            }
        } else {
            emit_block(out, ck, body, prefix, value);
        }
    }
    out.level -= 1;
    out.line("}");
}

fn emit_param(ck: &Checked, p: &Param, generics: &[String]) -> String {
    if p.is_self {
        return match p.mode {
            Mode::W => "&mut self".into(),
            Mode::Own => "self".into(),
            Mode::R => "&self".into(),
        };
    }
    let ty = p.ty.as_ref().map(|t| ty_of(t, generics)).unwrap_or(Ty::Unit);
    let rust = ty.rust();
    let copied = ck.index.is_copy(&ty);
    match p.mode {
        Mode::W => format!("{}: &mut {rust}", p.name),
        Mode::R if !copied => format!("{}: &{rust}", p.name),
        _ => format!("{}: {rust}", p.name),
    }
}

fn emit_impl(out: &mut Out, ck: &Checked, im: &ImplItem, prefix: &[String]) {
    let ty = ty_of(&im.ty, &[]).rust();
    out.line(&format!("impl {ty} {{"));
    out.level += 1;
    for f in &im.fns {
        emit_fn(out, ck, f, prefix, false, None);
    }
    out.level -= 1;
    out.line("}");
}

fn emit_extern(out: &mut Out, ck: &Checked, ex: &ExternItem, prefix: &[String]) {
    if ex.abi == "C" {
        out.line("extern \"C\" {");
        out.level += 1;
        for f in &ex.fns {
            emit_fn(out, ck, f, prefix, false, None);
        }
        out.level -= 1;
        out.line("}");
        return;
    }
    for f in &ex.fns {
        emit_fn(out, ck, f, prefix, false, Some(&ex.abi));
    }
}

fn emit_block(out: &mut Out, ck: &Checked, b: &Block, prefix: &[String], value: bool) {
    let last = b.stmts.len().saturating_sub(1);
    for (i, stmt) in b.stmts.iter().enumerate() {
        let tail = value && i == last;
        emit_stmt(out, ck, stmt, prefix, tail);
    }
}

fn emit_stmt(out: &mut Out, ck: &Checked, s: &Stmt, prefix: &[String], tail: bool) {
    match &s.kind {
        StmtKind::Let { mutable, name, init, .. } => {
            let m = if *mutable { "mut " } else { "" };
            let init = emit_expr(ck, init, prefix);
            out.line(&format!("let {m}{name} = {init};"));
        }
        StmtKind::Return(e) => {
            let e = emit_expr(ck, e, prefix);
            out.line(&format!("return {e};"));
        }
        StmtKind::For { name, start, end, body } => {
            let a = emit_expr(ck, start, prefix);
            let b = emit_expr(ck, end, prefix);
            out.line(&format!("for {name} in {a}..{b} {{"));
            out.level += 1;
            emit_block(out, ck, body, prefix, false);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::Break => out.line("break;"),
        StmtKind::Continue => out.line("continue;"),
        StmtKind::While { cond, body } => {
            let c = emit_expr(ck, cond, prefix);
            out.line(&format!("while {c} {{"));
            out.level += 1;
            emit_block(out, ck, body, prefix, false);
            out.level -= 1;
            out.line("}");
        }
        StmtKind::If { cond, then, els } => emit_if(out, ck, cond, then, els, prefix, tail),
        StmtKind::Assign { place, expr } => {
            let p = emit_expr(ck, place, prefix);
            let e = emit_expr(ck, expr, prefix);
            out.line(&format!("{p} = {e};"));
        }
        StmtKind::Expr(e) => {
            let text = emit_expr(ck, e, prefix);
            if tail {
                out.line(&text);
            } else {
                out.line(&format!("{text};"));
            }
        }
    }
}

fn emit_if(
    out: &mut Out,
    ck: &Checked,
    cond: &Expr,
    then: &Block,
    els: &Option<Else>,
    prefix: &[String],
    tail: bool,
) {
    let c = emit_expr(ck, cond, prefix);
    out.line(&format!("if {c} {{"));
    out.level += 1;
    emit_block(out, ck, then, prefix, tail);
    out.level -= 1;
    match els {
        None => out.line("}"),
        Some(Else::Block(b)) => {
            out.line("} else {");
            out.level += 1;
            emit_block(out, ck, b, prefix, tail);
            out.level -= 1;
            out.line("}");
        }
        Some(Else::If(inner)) => {
            if let StmtKind::If { cond, then, els } = &inner.kind {
                let rest = emit_if_inline(ck, cond, then, els, prefix, tail);
                out.line(&format!("}} else {rest}"));
            }
        }
    }
}

fn emit_if_inline(
    ck: &Checked,
    cond: &Expr,
    then: &Block,
    els: &Option<Else>,
    prefix: &[String],
    tail: bool,
) -> String {
    let mut nested = Out {
        buf: String::new(),
        level: 0,
    };
    emit_if(&mut nested, ck, cond, then, els, prefix, tail);
    nested.buf.trim_end().to_string()
}

fn emit_expr(ck: &Checked, e: &Expr, prefix: &[String]) -> String {
    match &e.kind {
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Float(n) => format!("{n}"),
        ExprKind::Str(s) => format!("String::from(\"{}\")", escape(s)),
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Path(p) => {
            if p.segs.len() == 1 {
                if let Some(q) = qualify_variant(ck, e, &p.segs[0].name) {
                    return q;
                }
            }
            emit_path(p)
        }
        ExprKind::Unary { op, expr } => {
            let x = emit_expr(ck, expr, prefix);
            match op {
                UnOp::Neg => format!("-{x}"),
                UnOp::Not => format!("!{x}"),
            }
        }
        ExprKind::Binary { op, left, right } => {
            let l = emit_expr(ck, left, prefix);
            let r = emit_expr(ck, right, prefix);
            format!("{l} {} {r}", bin(*op))
        }
        ExprKind::Call { callee, args } => emit_call(ck, callee, args, e, prefix),
        ExprKind::Field { expr, name } => format!("{}.{}", emit_expr(ck, expr, prefix), name),
        ExprKind::Index { expr, index } => {
            format!("{}[{}]", emit_expr(ck, expr, prefix), emit_expr(ck, index, prefix))
        }
        ExprKind::Cast { expr, ty } => {
            format!("{} as {}", emit_expr(ck, expr, prefix), ty_of(ty, &[]).rust())
        }
        ExprKind::Try(inner) => format!("{}?", emit_expr(ck, inner, prefix)),
        ExprKind::Struct { path, fields } => {
            let name = emit_path(path);
            let fs = fields
                .iter()
                .map(|(n, v)| format!("{n}: {}", emit_expr(ck, v, prefix)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{name} {{ {fs} }}")
        }
        ExprKind::Match { expr, arms } => {
            let scrut_ty = ck.exprs.get(&expr.id);
            let mut s = format!("match {} {{\n", emit_expr(ck, expr, prefix));
            for arm in arms {
                s.push_str("        ");
                s.push_str(&emit_pat(&arm.pat, scrut_ty));
                s.push_str(" => ");
                s.push_str(&emit_expr(ck, &arm.expr, prefix));
                s.push_str(",\n");
            }
            s.push_str("    }");
            s
        }
    }
}

fn qualify_variant(ck: &Checked, e: &Expr, name: &str) -> Option<String> {
    let ty = ck.exprs.get(&e.id)?;
    let Ty::Named { path, .. } = ty else {
        return None;
    };
    let en = ck
        .index
        .enums
        .iter()
        .find(|en| &en.path == path || en.path.last() == path.last())?;
    let var = en.variants.iter().find(|v| v.0 == name)?;
    if !var.1.is_empty() {
        return None;
    }
    Some(format!("{}::{name}", en.path.last()?))
}

fn emit_call(ck: &Checked, callee: &Expr, args: &[Expr], call: &Expr, prefix: &[String]) -> String {
    if let ExprKind::Path(p) = &callee.kind {
        if p.segs.len() == 1 && p.segs[0].name == "assert" {
            let a = args.first().map(|a| emit_expr(ck, a, prefix)).unwrap_or_default();
            return format!("assert!({a})");
        }
        if p.segs.len() == 1 && p.segs[0].name == "print" {
            let a = args.first().map(|a| emit_expr(ck, a, prefix)).unwrap_or_default();
            return format!("println!(\"{{}}\", {a})");
        }
    }
    let args_s = args
        .iter()
        .enumerate()
        .map(|(i, a)| emit_arg(ck, callee, i, a, prefix))
        .collect::<Vec<_>>()
        .join(", ");
    let mut callee_s = emit_expr(ck, callee, prefix);
    if let Some(ty) = ck.exprs.get(&call.id) {
        if callee_s.ends_with(".len") {
            callee_s = match ty {
                Ty::Long => format!("{callee_s}() as i64"),
                Ty::Uint => format!("{callee_s}() as u32"),
                Ty::Ulong => format!("{callee_s}() as u64"),
                _ => format!("{callee_s}() as i32"),
            };
            return callee_s;
        }
    }
    if is_extern_c(ck, callee, prefix) {
        return format!("unsafe {{ {callee_s}({args_s}) }}");
    }
    format!("{callee_s}({args_s})")
}

fn emit_arg(ck: &Checked, callee: &Expr, index: usize, arg: &Expr, prefix: &[String]) -> String {
    let text = emit_expr(ck, arg, prefix);
    let mode = arg_mode(ck, callee, index, prefix);
    match mode {
        Some(Mode::W) => format!("&mut {text}"),
        Some(Mode::R) => {
            let ty = ck.exprs.get(&arg.id);
            if ty.is_some_and(|t| !ck.index.is_copy(t)) {
                format!("&{text}")
            } else {
                text
            }
        }
        _ => text,
    }
}

fn arg_mode(ck: &Checked, callee: &Expr, index: usize, _prefix: &[String]) -> Option<Mode> {
    let ExprKind::Path(p) = &callee.kind else {
        return None;
    };
    let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
    let func = ck.funcs_named(&names)?;
    func.params.get(index).map(|p| p.mode)
}

fn is_extern_c(ck: &Checked, callee: &Expr, _prefix: &[String]) -> bool {
    let ExprKind::Path(p) = &callee.kind else {
        return false;
    };
    let names: Vec<String> = p.segs.iter().map(|s| s.name.clone()).collect();
    ck.funcs_named(&names).and_then(|f| f.abi.as_deref()) == Some("C")
}

fn emit_path(p: &Path) -> String {
    p.segs
        .iter()
        .map(|s| {
            if s.tys.is_empty() {
                s.name.clone()
            } else {
                let args = s
                    .tys
                    .iter()
                    .map(|t| ty_of(t, &[]).rust())
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{}::<{args}>", s.name)
            }
        })
        .collect::<Vec<_>>()
        .join("::")
}

fn emit_pat(pat: &Pat, scrut: Option<&Ty>) -> String {
    match pat {
        Pat::Wild(_) => "_".into(),
        Pat::Bind(n, _) => n.clone(),
        Pat::Lit(e) => match &e.kind {
            ExprKind::Int(n) => n.to_string(),
            ExprKind::Bool(b) => b.to_string(),
            ExprKind::Str(s) => format!("String::from(\"{}\")", escape(s)),
            _ => "_".into(),
        },
        Pat::Variant { name, fields, .. } => {
            let prefix = match scrut {
                Some(Ty::Named { path, .. }) => format!("{}::", path.last().cloned().unwrap_or_default()),
                _ => String::new(),
            };
            if fields.is_empty() {
                format!("{prefix}{name}")
            } else {
                let fs = fields.iter().map(|p| emit_pat(p, None)).collect::<Vec<_>>().join(", ");
                format!("{prefix}{name}({fs})")
            }
        }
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
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

trait FnLookup {
    fn funcs_named(&self, names: &[String]) -> Option<&FuncInfo>;
}

impl FnLookup for Checked {
    fn funcs_named(&self, names: &[String]) -> Option<&FuncInfo> {
        self.index.funcs.iter().find(|f| {
            if f.path == names {
                return true;
            }
            if names.len() != 1 || f.path.last() != names.last() {
                return false;
            }
            let method = f.path.len() >= 2
                && (self.index.structs.iter().any(|s| s.path.last() == f.path.get(f.path.len() - 2))
                    || self.index.enums.iter().any(|e| e.path.last() == f.path.get(f.path.len() - 2)));
            !method
        })
    }
}
