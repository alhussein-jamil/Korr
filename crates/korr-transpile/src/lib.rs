//! Rust subset to Korr. Unsupported syntax returns a reason string and is dropped.

use syn::punctuated::Punctuated;
use syn::token::Comma;
use syn::{
    BinOp, Expr, Fields, FnArg, GenericParam, Item, Lit, Pat, ReturnType, Stmt, Type, UnOp,
};

pub fn rust_to_korr(src: &str) -> Result<String, String> {
    lower_file(src).map_err(|e| e.to_string())
}

fn lower_file(src: &str) -> Result<String, &'static str> {
    let file = syn::parse_file(src).map_err(|_| "parse")?;
    if file.items.is_empty() {
        return Err("empty");
    }
    let mut out = String::new();
    for item in &file.items {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&lower_item(item)?);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    Ok(out)
}

fn lower_item(item: &Item) -> Result<String, &'static str> {
    match item {
        Item::Fn(f) => lower_fn(f),
        Item::Struct(s) => lower_struct(s),
        Item::Enum(e) => lower_enum(e),
        Item::Use(_) | Item::Const(_) | Item::Static(_) | Item::Mod(_) | Item::Impl(_) => Err("item"),
        _ => Err("item"),
    }
}

fn lower_fn(f: &syn::ItemFn) -> Result<String, &'static str> {
    if f.sig.asyncness.is_some() || f.sig.unsafety.is_some() || f.sig.constness.is_some() {
        return Err("fn-qual");
    }
    if f.sig.variadic.is_some() || f.sig.generics.where_clause.is_some() {
        return Err("fn-generic");
    }
    let mut gens = Vec::new();
    for p in &f.sig.generics.params {
        match p {
            GenericParam::Type(t) if t.bounds.is_empty() && t.default.is_none() => {
                gens.push(t.ident.to_string());
            }
            _ => return Err("fn-generic"),
        }
    }
    let test = f.attrs.iter().any(|a| a.path().is_ident("test"));
    let mut header = String::new();
    if test {
        header.push_str("@test\n");
    }
    header.push_str("fn ");
    header.push_str(&f.sig.ident.to_string());
    if !gens.is_empty() {
        header.push('<');
        header.push_str(&gens.join(", "));
        header.push('>');
    }
    header.push('(');
    for (i, arg) in f.sig.inputs.iter().enumerate() {
        if i > 0 {
            header.push_str(", ");
        }
        header.push_str(&lower_arg(arg)?);
    }
    header.push(')');
    if let ReturnType::Type(_, ty) = &f.sig.output {
        let t = lower_ty(ty)?;
        if t.mode != Mode::Own {
            return Err("ret-ref");
        }
        header.push(' ');
        header.push_str(&t.ty);
    }
    header.push('\n');
    let mut w = W { out: header, indent: 1 };
    write_block(&mut w, &f.block)?;
    Ok(w.out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    R,
    W,
    Own,
}

struct TyOut {
    mode: Mode,
    ty: String,
}

fn lower_arg(arg: &FnArg) -> Result<String, &'static str> {
    match arg {
        FnArg::Receiver(r) => {
            if r.colon_token.is_some() {
                return Err("receiver");
            }
            let mode = if r.reference.is_none() {
                "own"
            } else if r.mutability.is_some() {
                "w"
            } else {
                "r"
            };
            Ok(format!("self {mode}"))
        }
        FnArg::Typed(t) => {
            let name = pat_ident(&t.pat)?;
            let ty = lower_ty(&t.ty)?;
            let mode = match ty.mode {
                Mode::R => "r",
                Mode::W => "w",
                Mode::Own => "own",
            };
            Ok(format!("{name} {mode} {}", ty.ty))
        }
    }
}

fn pat_ident(pat: &Pat) -> Result<String, &'static str> {
    match pat {
        Pat::Ident(p) if p.by_ref.is_none() && p.subpat.is_none() => Ok(p.ident.to_string()),
        _ => Err("pat"),
    }
}

fn lower_ty(ty: &Type) -> Result<TyOut, &'static str> {
    match ty {
        Type::Reference(r) => {
            let inner = lower_ty(&r.elem)?;
            if inner.mode != Mode::Own {
                return Err("nested-ref");
            }
            Ok(TyOut {
                mode: if r.mutability.is_some() { Mode::W } else { Mode::R },
                ty: inner.ty,
            })
        }
        Type::Paren(p) => lower_ty(&p.elem),
        Type::Path(p) => {
            if p.qself.is_some() {
                return Err("qself");
            }
            let seg = p.path.segments.last().ok_or("path")?;
            let name = map_ty(&seg.ident.to_string());
            let args = match &seg.arguments {
                syn::PathArguments::None => Vec::new(),
                syn::PathArguments::AngleBracketed(a) => angle_types(&a.args)?,
                syn::PathArguments::Parenthesized(_) => return Err("fn-type"),
            };
            let ty = if name == "Result" && args.len() == 2 {
                format!("{}!{}", args[0], args[1])
            } else if name == "Vec" && args.len() == 1 {
                format!("Vec<{}>", args[0])
            } else if args.is_empty() {
                name
            } else {
                format!("{name}<{}>", args.join(", "))
            };
            Ok(TyOut { mode: Mode::Own, ty })
        }
        _ => Err("type"),
    }
}

fn angle_types(args: &Punctuated<syn::GenericArgument, Comma>) -> Result<Vec<String>, &'static str> {
    let mut out = Vec::new();
    for a in args {
        match a {
            syn::GenericArgument::Type(t) => {
                let t = lower_ty(t)?;
                if t.mode != Mode::Own {
                    return Err("arg-ref");
                }
                out.push(t.ty);
            }
            syn::GenericArgument::Lifetime(_) => {}
            _ => return Err("generic-arg"),
        }
    }
    Ok(out)
}

fn map_ty(name: &str) -> String {
    match name {
        "i32" => "int".into(),
        "i64" => "long".into(),
        "u32" => "uint".into(),
        "u64" => "ulong".into(),
        "f64" => "float".into(),
        other => other.to_string(),
    }
}

fn lower_struct(s: &syn::ItemStruct) -> Result<String, &'static str> {
    if !s.generics.params.is_empty() {
        return Err("struct-generic");
    }
    let Fields::Named(named) = &s.fields else {
        return Err("tuple-struct");
    };
    let mut out = format!("struct {}\n", s.ident);
    for f in &named.named {
        let name = f.ident.as_ref().ok_or("field")?.to_string();
        let ty = lower_ty(&f.ty)?;
        if ty.mode != Mode::Own {
            return Err("field-ref");
        }
        out.push_str(&format!("  {name} {}\n", ty.ty));
    }
    Ok(out)
}

fn lower_enum(e: &syn::ItemEnum) -> Result<String, &'static str> {
    let mut gens = Vec::new();
    for p in &e.generics.params {
        match p {
            GenericParam::Type(t) if t.bounds.is_empty() => gens.push(t.ident.to_string()),
            _ => return Err("enum-generic"),
        }
    }
    let mut out = format!("enum {}", e.ident);
    if !gens.is_empty() {
        out.push('<');
        out.push_str(&gens.join(", "));
        out.push('>');
    }
    out.push('\n');
    for v in &e.variants {
        match &v.fields {
            Fields::Unit => out.push_str(&format!("  {}\n", v.ident)),
            Fields::Unnamed(u) => {
                let mut tys = Vec::new();
                for f in &u.unnamed {
                    let t = lower_ty(&f.ty)?;
                    if t.mode != Mode::Own {
                        return Err("variant-ref");
                    }
                    tys.push(t.ty);
                }
                out.push_str(&format!("  {}({})\n", v.ident, tys.join(", ")));
            }
            Fields::Named(_) => return Err("named-variant"),
        }
    }
    Ok(out)
}

struct W {
    out: String,
    indent: usize,
}

impl W {
    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }
}

fn write_block(w: &mut W, block: &syn::Block) -> Result<(), &'static str> {
    for stmt in &block.stmts {
        write_stmt(w, stmt)?;
    }
    Ok(())
}

fn write_stmt(w: &mut W, stmt: &Stmt) -> Result<(), &'static str> {
    match stmt {
        Stmt::Local(local) => {
            if local.init.as_ref().is_some_and(|i| i.diverge.is_some()) {
                return Err("let-else");
            }
            let name = pat_ident(&local.pat)?;
            let init = local.init.as_ref().ok_or("let-no-init")?;
            let mutbl = match &local.pat {
                Pat::Ident(p) if p.mutability.is_some() => "mut ",
                _ => "",
            };
            let expr = lower_expr(&init.expr)?;
            w.line(&format!("let {mutbl}{name} = {expr}"));
            Ok(())
        }
        Stmt::Expr(expr, _) => write_expr_stmt(w, expr),
        Stmt::Macro(_) | Stmt::Item(_) => Err("stmt"),
    }
}

fn write_expr_stmt(w: &mut W, expr: &Expr) -> Result<(), &'static str> {
    match expr {
        Expr::If(i) => {
            let cond = lower_expr(&i.cond)?;
            w.line(&format!("if {cond}"));
            w.indent += 1;
            write_block(w, &i.then_branch)?;
            w.indent -= 1;
            if let Some((_, else_e)) = &i.else_branch {
                w.line("else");
                w.indent += 1;
                match else_e.as_ref() {
                    Expr::Block(b) => write_block(w, &b.block)?,
                    Expr::If(_) => write_expr_stmt(w, else_e)?,
                    _ => return Err("else"),
                }
                w.indent -= 1;
            }
            Ok(())
        }
        Expr::While(wl) => {
            if wl.label.is_some() {
                return Err("label");
            }
            let cond = lower_expr(&wl.cond)?;
            w.line(&format!("while {cond}"));
            w.indent += 1;
            write_block(w, &wl.body)?;
            w.indent -= 1;
            Ok(())
        }
        Expr::Return(r) => {
            let e = r.expr.as_ref().ok_or("return")?;
            w.line(&format!("return {}", lower_expr(e)?));
            Ok(())
        }
        Expr::Assign(a) => {
            w.line(&format!("{} = {}", lower_expr(&a.left)?, lower_expr(&a.right)?));
            Ok(())
        }
        other => {
            w.line(&lower_expr(other)?);
            Ok(())
        }
    }
}

fn lower_expr(expr: &Expr) -> Result<String, &'static str> {
    match expr {
        Expr::Binary(b) => Ok(format!(
            "{} {} {}",
            lower_expr(&b.left)?,
            bin(b.op)?,
            lower_expr(&b.right)?
        )),
        Expr::Unary(u) => match u.op {
            UnOp::Neg(_) => Ok(format!("-{}", lower_expr(&u.expr)?)),
            UnOp::Not(_) => Ok(format!("!{}", lower_expr(&u.expr)?)),
            UnOp::Deref(_) => lower_expr(&u.expr),
            _ => Err("unary"),
        },
        Expr::Lit(l) => lower_lit(&l.lit),
        Expr::Path(p) => {
            if p.qself.is_some() {
                return Err("qself");
            }
            Ok(p.path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect::<Vec<_>>()
                .join("::"))
        }
        Expr::Paren(p) => lower_expr(&p.expr),
        Expr::Field(f) => {
            let name = match &f.member {
                syn::Member::Named(n) => n.to_string(),
                syn::Member::Unnamed(_) => return Err("tuple-field"),
            };
            Ok(format!("{}.{}", lower_expr(&f.base)?, name))
        }
        Expr::Call(c) => {
            let args = c
                .args
                .iter()
                .map(lower_expr)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            Ok(format!("{}({})", lower_expr(&c.func)?, args))
        }
        Expr::MethodCall(m) => {
            if m.turbofish.is_some() {
                return Err("turbofish");
            }
            let args = m
                .args
                .iter()
                .map(lower_expr)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            Ok(format!("{}.{}({})", lower_expr(&m.receiver)?, m.method, args))
        }
        Expr::Reference(r) => lower_expr(&r.expr),
        Expr::Block(_) => Err("block-expr"),
        _ => Err("expr"),
    }
}

fn bin(op: BinOp) -> Result<&'static str, &'static str> {
    Ok(match op {
        BinOp::Add(_) => "+",
        BinOp::Sub(_) => "-",
        BinOp::Mul(_) => "*",
        BinOp::Div(_) => "/",
        BinOp::Rem(_) => "%",
        BinOp::Eq(_) => "==",
        BinOp::Ne(_) => "!=",
        BinOp::Lt(_) => "<",
        BinOp::Gt(_) => ">",
        BinOp::Le(_) => "<=",
        BinOp::Ge(_) => ">=",
        BinOp::And(_) => "&&",
        BinOp::Or(_) => "||",
        _ => return Err("binop"),
    })
}

fn lower_lit(lit: &Lit) -> Result<String, &'static str> {
    match lit {
        Lit::Int(n) => Ok(n.base10_digits().to_string()),
        Lit::Float(n) => Ok(n.base10_digits().to_string()),
        Lit::Bool(b) => Ok(b.value().to_string()),
        Lit::Str(s) => Ok(format!("\"{}\"", s.value().replace('\\', "\\\\").replace('"', "\\\""))),
        _ => Err("lit"),
    }
}

pub fn seeds() -> Vec<(String, String)> {
    (0..100).map(seed_one).collect()
}

fn seed_one(i: u32) -> (String, String) {
    let name = format!("f{i:03}");
    let rust = match i % 7 {
        0 => format!("fn {name}(a: i32, b: i32) -> i32 {{ a + b + {i} }}"),
        1 => format!("fn {name}(n: i32) -> i32 {{ if n < 0 {{ return 0; }} n + {i} }}"),
        2 => format!(
            "fn {name}(n: i32) -> i32 {{\n    let mut t = 0;\n    let mut i = 1;\n    while i <= n {{\n        t = t + i;\n        i = i + 1;\n    }}\n    t + {i}\n}}"
        ),
        3 => format!("fn {name}<T>(x: T) -> T {{ x }}"),
        4 => format!("fn {name}(p: &i32) -> i32 {{ *p + {i} }}"),
        5 => format!("struct S{i} {{ v: i32 }}\nfn {name}(s: &S{i}) -> i32 {{ s.v + {i} }}"),
        _ => format!("fn {name}(a: i64, b: i64) -> i64 {{ a - b }}"),
    };
    (name, rust)
}

pub fn build_dataset(dir: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut train = String::new();
    let mut held = String::new();
    for (name, rust) in seeds() {
        let korr = rust_to_korr(&rust)?;
        let json = korr_compiler::diagnostics_json(&korr);
        if json != r#"{"errors":[]}"# {
            return Err(format!("{name} failed tier 1: {json}\n{korr}"));
        }
        if korr_compiler::jit_tests(&korr).is_err() {
            return Err(format!("{name} jit failed"));
        }
        let prompt = format!("Write a Korr function named {name}.");
        let row_p = line(&[("kind", "prompt"), ("prompt", &prompt), ("korr", &korr)]);
        let row_r = line(&[("kind", "rust"), ("rust", &rust), ("korr", &korr)]);
        let bucket = if fnv(&name) % 5 == 0 { &mut held } else { &mut train };
        bucket.push_str(&row_p);
        bucket.push('\n');
        bucket.push_str(&row_r);
        bucket.push('\n');
        let broken = korr.replacen(" own int", " own bool", 1);
        if broken != korr {
            let err = korr_compiler::diagnostics_json(&broken);
            if err != r#"{"errors":[]}"# {
                let row_f = line(&[
                    ("kind", "fix"),
                    ("broken", &broken),
                    ("error", &err),
                    ("korr", &korr),
                ]);
                bucket.push_str(&row_f);
                bucket.push('\n');
            }
        }
    }
    std::fs::write(dir.join("train.jsonl"), train).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("heldout.jsonl"), held).map_err(|e| e.to_string())?;
    Ok(())
}

fn fnv(s: &str) -> u32 {
    let mut h = 2166136261u32;
    for b in s.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16777619);
    }
    h
}

fn line(pairs: &[(&str, &str)]) -> String {
    let mut s = String::from("{");
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push('"');
        s.push_str(k);
        s.push_str("\":\"");
        for c in v.chars() {
            match c {
                '\\' => s.push_str("\\\\"),
                '"' => s.push_str("\\\""),
                '\n' => s.push_str("\\n"),
                _ => s.push(c),
            }
        }
        s.push('"');
    }
    s.push('}');
    s
}

pub fn smoke_registry(limit: usize) -> Result<(usize, usize), String> {
    let root = std::path::PathBuf::from(std::env::var("CARGO_HOME").unwrap_or_else(|_| {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
        format!("{home}/.cargo")
    }))
    .join("registry/src");
    let mut files = Vec::new();
    walk_rs(&root, &mut files);
    files.sort();
    let mut processed = 0usize;
    let mut kept = 0usize;
    for path in files {
        if processed == limit {
            break;
        }
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.len() > 200_000 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        processed += 1;
        if rust_to_korr(&text).is_ok() {
            kept += 1;
        }
    }
    if processed < limit {
        return Err(format!("only found {processed} rust files, need {limit}"));
    }
    println!("processed {processed} kept {kept}");
    Ok((processed, kept))
}

fn walk_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for ent in rd.flatten() {
        let path = ent.path();
        if path.is_dir() {
            walk_rs(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}
