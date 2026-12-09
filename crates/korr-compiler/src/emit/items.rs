//! Top-level items, anonymous union hoisting, types, functions, impls, and FFI.

use std::collections::BTreeMap;

use crate::ast::*;
use crate::check::{ty_of, union_rust_name, union_variant_name, Checked, Ty};

use super::expr::emit_expr;
use super::stmt::emit_block;
use super::{EmitScope, Out};

// ============================================================================
//  ANONYMOUS UNIONS — synthesize concrete Rust enums before items
// ============================================================================

// Korr's `(A | B)` union types have no direct Rust equivalent, so we hoist every
// concrete union into a top-level `pub enum KorrUnion_...` in deterministic order.
pub(super) fn emit_unions(out: &mut Out, ck: &Checked) {
    for (name, members) in collect_unions(ck) {
        out.line("#[allow(dead_code)]");
        out.line("#[derive(Clone, Debug, PartialEq)]");
        out.line(&format!("pub enum {name} {{"));
        out.level += 1;
        for m in &members {
            let vname = union_variant_name(m);
            out.line(&format!("{vname}({}),", m.rust()));
        }
        out.level -= 1;
        out.line("}");
    }
}

fn collect_unions(ck: &Checked) -> BTreeMap<String, Vec<Ty>> {
    let mut map = BTreeMap::new();
    for f in &ck.index.funcs {
        for p in &f.params {
            walk_union_tys(&p.ty, &mut map);
        }
        walk_union_tys(&f.ret, &mut map);
    }
    for s in &ck.index.structs {
        for (_, t) in &s.fields {
            walk_union_tys(t, &mut map);
        }
    }
    for e in &ck.index.enums {
        for (_, ts) in &e.variants {
            for t in ts {
                walk_union_tys(t, &mut map);
            }
        }
    }
    for t in ck.const_types.values() {
        walk_union_tys(t, &mut map);
    }
    for t in ck.exprs.values() {
        walk_union_tys(t, &mut map);
    }
    map
}

fn ty_concrete(ty: &Ty) -> bool {
    match ty {
        Ty::Param(_) | Ty::Infer => false,
        Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) => ty_concrete(t),
        Ty::Result(a, b) => ty_concrete(a) && ty_concrete(b),
        Ty::Union(ms) | Ty::Tuple(ms) => ms.iter().all(ty_concrete),
        Ty::Named { args, .. } => args.iter().all(ty_concrete),
        Ty::Fn { params, ret } => params.iter().all(ty_concrete) && ty_concrete(ret),
        Ty::Closure { params, ret } => {
            params.iter().all(ty_concrete) && ret.as_ref().is_none_or(|r| ty_concrete(r))
        }
        _ => true,
    }
}

fn walk_union_tys(ty: &Ty, map: &mut BTreeMap<String, Vec<Ty>>) {
    match ty {
        Ty::Union(ms) => {
            if ty_concrete(ty) {
                map.entry(union_rust_name(ms)).or_insert_with(|| ms.clone());
            }
            for m in ms {
                walk_union_tys(m, map);
            }
        }
        Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) => walk_union_tys(t, map),
        Ty::Result(a, b) => {
            walk_union_tys(a, map);
            walk_union_tys(b, map);
        }
        Ty::Tuple(xs) => {
            for x in xs {
                walk_union_tys(x, map);
            }
        }
        Ty::Named { args, .. } => {
            for a in args {
                walk_union_tys(a, map);
            }
        }
        Ty::Fn { params, ret } => {
            for p in params {
                walk_union_tys(p, map);
            }
            walk_union_tys(ret, map);
        }
        Ty::Closure { params, ret } => {
            for p in params {
                walk_union_tys(p, map);
            }
            if let Some(r) = ret {
                walk_union_tys(r, map);
            }
        }
        _ => {}
    }
}

// ============================================================================
//  TOP-LEVEL ITEMS & MODULES — structs, enums, traits, impls, and FFI
// ============================================================================

fn join_path(prefix: &[String], name: &str) -> Vec<String> {
    let mut p = prefix.to_vec();
    p.push(name.to_string());
    p
}

pub(super) fn emit_items(
    out: &mut Out,
    ck: &Checked,
    items: &[Item],
    prefix: &[String],
    split: bool,
    files: &mut Vec<(String, String)>,
    parent: &str,
) {
    for item in items {
        match item {
            Item::Struct(s) => emit_struct(out, ck, s, prefix),
            Item::Enum(e) => emit_enum(out, ck, e, prefix),
            Item::Trait(tr) => emit_trait(out, ck, tr, prefix),
            Item::Const(c) => emit_const_item(out, ck, c, prefix),
            Item::Static(s) => emit_static_item(out, ck, s, prefix),
            Item::Fn(f) => emit_fn(
                out,
                ck,
                f,
                prefix,
                f.is_pub || !prefix.is_empty(),
                None,
                true,
                prefix.is_empty() && !f.test,
            ),
            Item::Impl(im) => emit_impl(out, ck, im, prefix),
            Item::Extern(ex) => emit_extern(out, ck, ex, prefix),
            Item::Mod(m) => {
                let is_pub = m.is_pub || (!prefix.is_empty() && !ck.index.scope_has_pub(prefix));
                let pub_prefix = if is_pub { "pub " } else { "" };
                if split {
                    out.line(&format!("{pub_prefix}mod {};", m.name));
                    if let Some(items) = &m.items {
                        let child = child_rs(parent, &m.name);
                        let kr_file = if m.origin.is_empty() {
                            out.kr_file.clone()
                        } else {
                            format!("{}.kr", m.origin)
                        };
                        let mut nested = Out::new(out.spans, kr_file);
                        nested.line("#[allow(unused_imports)]");
                        nested.line("use crate::korr_prelude::*;");
                        let mut p = prefix.to_vec();
                        p.push(m.name.clone());
                        emit_items(&mut nested, ck, items, &p, true, files, &child);
                        files.push((child, nested.buf));
                    }
                } else {
                    out.line(&format!("{pub_prefix}mod {} {{", m.name));
                    out.level += 1;
                    if let Some(items) = &m.items {
                        let mut p = prefix.to_vec();
                        p.push(m.name.clone());
                        let prev_file = if m.origin.is_empty() {
                            None
                        } else {
                            Some(std::mem::replace(
                                &mut out.kr_file,
                                format!("{}.kr", m.origin),
                            ))
                        };
                        emit_items(out, ck, items, &p, false, files, parent);
                        if let Some(prev) = prev_file {
                            out.kr_file = prev;
                        }
                    }
                    out.level -= 1;
                    out.line("}");
                }
            }
            Item::Use(u) => {
                let segs: Vec<String> = u.path.segs.iter().map(|s| s.name.clone()).collect();
                let mut target = ck.index.import_path(prefix, &segs).unwrap_or(segs);
                let const_fn = ck
                    .index
                    .consts
                    .iter()
                    .any(|info| info.path == target && ck.const_is_fn.contains(&info.expr_id));
                if const_fn {
                    if let Some(last) = target.last_mut() {
                        *last = format!("__korr_const_{last}");
                    }
                }
                out.line(&format!("use crate::{};", target.join("::")));
            }
        }
    }
}

fn emit_const_item(out: &mut Out, ck: &Checked, c: &ConstItem, prefix: &[String]) {
    let vis = if c.is_pub || !prefix.is_empty() {
        "pub "
    } else {
        ""
    };
    let path = join_path(prefix, &c.name);
    let ty = ck
        .const_types
        .get(&path)
        .cloned()
        .or_else(|| c.ty.as_ref().map(|t| ty_of(t, &[])))
        .or_else(|| ck.exprs.get(&c.expr.id).cloned())
        .unwrap_or(Ty::Unit);
    let empty_views = EmitScope::default();
    let val = emit_expr(ck, &c.expr, prefix, &empty_views);
    // Function-valued or non-const-evaluable Korr `const`s lower to a zero-arg
    // Rust fn (`__korr_const_NAME`) so `String::from(...)` etc. still compile.
    if ck.const_is_fn.contains(&c.expr.id) {
        out.line(&format!(
            "#[allow(dead_code, non_snake_case)] {vis}fn __korr_const_{}() -> {} {{ {val} }}",
            c.name,
            ty.rust_in(prefix)
        ));
    } else {
        out.line(&format!(
            "{vis}const {}: {} = {val};",
            c.name,
            ty.rust_in(prefix)
        ));
    }
}

fn emit_static_item(out: &mut Out, ck: &Checked, s: &StaticItem, prefix: &[String]) {
    let vis = if s.is_pub || !prefix.is_empty() {
        "pub "
    } else {
        ""
    };
    let path = join_path(prefix, &s.name);
    let ty = ck
        .const_types
        .get(&path)
        .cloned()
        .or_else(|| s.ty.as_ref().map(|t| ty_of(t, &[])))
        .or_else(|| ck.exprs.get(&s.expr.id).cloned())
        .unwrap_or(Ty::Unit);
    let empty_views = EmitScope::default();
    let val = emit_expr(ck, &s.expr, prefix, &empty_views);
    out.line(&format!(
        "{vis}static {}: {} = {val};",
        s.name,
        ty.rust_in(prefix)
    ));
}

fn child_rs(parent: &str, name: &str) -> String {
    if parent == "main.rs" {
        format!("{name}.rs")
    } else {
        format!("{}/{name}.rs", parent.trim_end_matches(".rs"))
    }
}

fn emit_implicit_display(out: &mut Out, name: &str, generics: &[String]) {
    let impl_gens = if generics.is_empty() {
        String::new()
    } else {
        let bounds: Vec<(String, Vec<String>)> = generics
            .iter()
            .map(|g| (g.clone(), vec!["std::fmt::Debug".into()]))
            .collect();
        gen_list_bounded(generics, &bounds)
    };
    let ty_gens = gen_list(generics);
    out.line(&format!(
        "impl{impl_gens} std::fmt::Display for {name}{ty_gens} {{"
    ));
    out.level += 1;
    out.line("fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {");
    out.level += 1;
    out.line("write!(f, \"{self:?}\")");
    out.level -= 1;
    out.line("}");
    out.level -= 1;
    out.line("}");
}

fn emit_struct(out: &mut Out, ck: &Checked, s: &StructItem, prefix: &[String]) {
    let ty = Ty::Named {
        path: join_path(prefix, &s.name),
        args: s.generics.iter().map(|g| Ty::Param(g.clone())).collect(),
    };
    let canon = join_path(prefix, &s.name);
    let has_drop = ck.index.has_drop(&canon);
    let is_copy = !has_drop
        && (ck.index.is_copy(&ty)
            || s.fields.iter().all(|f| {
                ck.index
                    .is_copy(&ck.index.scoped_ty(&f.ty, &s.generics, prefix))
            }));
    if s.repr_c {
        out.line("#[repr(C)]");
    }
    let need_debug = ck.debug_types.contains(&canon);
    let need_union = ck.union_types.contains(&canon);
    let need_clone = !has_drop && ck.clone_types.contains(&canon);
    match (is_copy, need_debug, need_union, need_clone) {
        (true, _, true, _) => out.line("#[derive(Clone, Copy, Debug, PartialEq)]"),
        (false, _, true, _) => out.line("#[derive(Clone, Debug, PartialEq)]"),
        (true, true, false, _) => out.line("#[derive(Clone, Copy, Debug)]"),
        (true, false, false, _) => out.line("#[derive(Clone, Copy)]"),
        (false, true, false, true) => out.line("#[derive(Clone, Debug)]"),
        (false, true, false, false) => out.line("#[derive(Debug)]"),
        (false, false, false, true) => out.line("#[derive(Clone)]"),
        (false, false, false, false) => {}
    }
    let gens = gen_list(&s.generics);
    out.line(&format!("pub struct {}{gens} {{", s.name));
    out.level += 1;
    for f in &s.fields {
        out.line(&format!(
            "pub {}: {},",
            f.name,
            ck.index
                .scoped_ty(&f.ty, &s.generics, prefix)
                .rust_in(prefix)
        ));
    }
    out.level -= 1;
    out.line("}");
    if ck.display_types.contains(&canon) && !ck.index.has_display(&canon) {
        emit_implicit_display(out, &s.name, &s.generics);
    }
}

pub(super) fn ty_mentions(ty: &Ty, name: &str) -> bool {
    matches!(ty, Ty::Named { path, .. } if path.last().map(String::as_str) == Some(name))
}

fn emit_enum(out: &mut Out, ck: &Checked, e: &EnumItem, prefix: &[String]) {
    let has_drop = ck.index.has_drop(&join_path(prefix, &e.name));
    let all_copy = !has_drop
        && e.variants.iter().all(|v| {
            v.fields.iter().all(|t| {
                let fty = ck.index.scoped_ty(t, &e.generics, prefix);
                !ty_mentions(&fty, &e.name)
                    && (matches!(fty, Ty::Param(_)) || ck.index.is_copy(&fty))
            })
        });
    let need_debug = ck.debug_types.contains(&join_path(prefix, &e.name));
    let need_union = ck.union_types.contains(&join_path(prefix, &e.name));
    match (all_copy, need_debug, need_union) {
        (true, _, true) => out.line("#[derive(Clone, Copy, Debug, PartialEq)]"),
        (false, _, true) => out.line("#[derive(Clone, Debug, PartialEq)]"),
        (true, true, false) => out.line("#[derive(Clone, Copy, Debug)]"),
        (true, false, false) => out.line("#[derive(Clone, Copy)]"),
        (false, true, false) => out.line("#[derive(Clone, Debug)]"),
        (false, false, false) => out.line("#[derive(Clone)]"),
    }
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
                .map(|t| {
                    let fty = ck.index.scoped_ty(t, &e.generics, prefix);
                    // Self-referential enum fields get boxed automatically so Rust doesn't
                    // complain about infinite size (`E0072`).
                    if ty_mentions(&fty, &e.name) {
                        format!("Box<{}>", fty.rust_in(prefix))
                    } else {
                        fty.rust_in(prefix)
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            out.line(&format!("{}({fs}),", v.name));
        }
    }
    out.level -= 1;
    out.line("}");
    let canon = join_path(prefix, &e.name);
    if ck.display_types.contains(&canon) && !ck.index.has_display(&canon) {
        emit_implicit_display(out, &e.name, &e.generics);
    }
}

fn gen_list(g: &[String]) -> String {
    if g.is_empty() {
        String::new()
    } else {
        format!("<{}>", g.join(", "))
    }
}

fn gen_list_bounded(g: &[String], bounds: &[(String, Vec<String>)]) -> String {
    if g.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = g
        .iter()
        .map(|name| {
            if let Some((_, bs)) = bounds.iter().find(|(n, _)| n == name) {
                if !bs.is_empty() {
                    return format!("{name}: {}", bs.join(" + "));
                }
            }
            name.clone()
        })
        .collect();
    format!("<{}>", parts.join(", "))
}

fn emit_trait(out: &mut Out, ck: &Checked, tr: &TraitItem, prefix: &[String]) {
    let vis = if tr.is_pub || !prefix.is_empty() {
        "pub "
    } else {
        ""
    };
    out.line(&format!("{vis}trait {} {{", tr.name));
    out.level += 1;
    for f in &tr.fns {
        emit_fn(out, ck, f, prefix, false, None, false, false);
    }
    out.level -= 1;
    out.line("}");
}

#[allow(clippy::too_many_arguments)]
fn emit_fn(
    out: &mut Out,
    ck: &Checked,
    f: &FnItem,
    prefix: &[String],
    public: bool,
    abi_wrap: Option<&str>,
    lower_views: bool,
    install_hook: bool,
) {
    // `fn main() i32!E` gets wrapped in a Rust `fn main()` that prints any `Err`
    // and exits with the returned code, because Rust's `Termination` isn't our vibe.
    let is_main = install_hook && f.name == "main" && f.body.is_some();
    let entry = f.name == "main"
        && f.ret
            .as_ref()
            .is_some_and(|t| matches!(ty_of(t, &f.generics), Ty::Result(ok, _) if *ok == Ty::Int));
    if entry {
        out.line("fn main() {");
        if is_main {
            out.level += 1;
            out.emit_panic_hook_placeholder();
            out.level -= 1;
        }
        out.line("    let code = match korr_entry() {");
        out.line("        Ok(code) => code,");
        out.line("        Err(err) => {");
        out.line("            eprintln!(\"{err}\");");
        out.line("            1");
        out.line("        }");
        out.line("    };");
        out.line("    std::process::exit(code);");
        out.line("}");
    }
    if f.test {
        out.line("#[test]");
    }
    let mut sig = String::new();
    if public {
        sig.push_str("pub ");
    }
    sig.push_str("fn ");
    sig.push_str(if entry { "korr_entry" } else { f.name.as_str() });
    sig.push_str(&gen_list_bounded(&f.generics, &f.generic_bounds));
    sig.push('(');
    let mut scope = EmitScope {
        generics: f.generics.clone(),
        ..EmitScope::default()
    };
    for (i, p) in f.params.iter().enumerate() {
        if i > 0 {
            sig.push_str(", ");
        }
        sig.push_str(&emit_param(ck, p, &f.generics, lower_views, prefix));
        if lower_views && !p.is_self && p.mode == Mode::R {
            if let Some(t) = &p.ty {
                let ty = ty_of(t, &f.generics);
                if matches!(ty, Ty::String | Ty::Vec(_)) {
                    scope.views.insert(p.name.clone(), ty);
                }
            }
        }
    }
    sig.push(')');
    if let Some(ret) = &f.ret {
        sig.push_str(" -> ");
        sig.push_str(&ck.index.scoped_ty(ret, &f.generics, prefix).rust_in(prefix));
    }
    if f.body.is_none() {
        sig.push(';');
        out.line(&sig);
        return;
    }
    sig.push_str(" {");
    out.line(&sig);
    out.level += 1;
    if is_main && !entry {
        out.emit_panic_hook_placeholder();
    }
    if let Some(body) = &f.body {
        let value = f.ret.is_some();
        if let Some(abi) = abi_wrap {
            if body.stmts.len() == 1 {
                if let StmtKind::Expr(e) = &body.stmts[0].kind {
                    let call = emit_expr(ck, e, prefix, &scope);
                    out.line(&format!("unsafe {{ {abi}::{call} }}"));
                }
            }
        } else {
            emit_block(out, ck, body, prefix, value, &scope);
        }
    }
    out.level -= 1;
    out.line("}");
}

fn emit_param(
    ck: &Checked,
    p: &Param,
    generics: &[String],
    lower_views: bool,
    prefix: &[String],
) -> String {
    if p.is_self {
        return match p.mode {
            Mode::W => "&mut self".into(),
            Mode::Own => "self".into(),
            Mode::R => "&self".into(),
        };
    }
    let ty =
        p.ty.as_ref()
            .map(|t| ck.index.scoped_ty(t, generics, prefix))
            .unwrap_or(Ty::Unit);
    // Read-only String/Vec params in normal functions lower to `&str` / `&[T]`
    // so callers can pass literals or slices without allocating.
    if lower_views && p.mode == Mode::R {
        match &ty {
            Ty::String => return format!("{}: &str", p.name),
            Ty::Vec(inner) => return format!("{}: &[{}]", p.name, inner.rust_in(prefix)),
            _ => {}
        }
    }
    let rust = ty.rust_in(prefix);
    let copied = ck.index.is_copy(&ty);
    match p.mode {
        Mode::W => format!("{}: &mut {rust}", p.name),
        Mode::R if !copied => format!("{}: &{rust}", p.name),
        _ => format!("{}: {rust}", p.name),
    }
}

fn emit_impl(out: &mut Out, ck: &Checked, im: &ImplItem, prefix: &[String]) {
    let ty = ck.index.scoped_ty(&im.ty, &[], prefix).rust_in(prefix);
    if im.trait_name.as_deref() == Some("Display")
        && !ck
            .index
            .traits
            .iter()
            .any(|t| t.path.last().map(String::as_str) == Some("Display"))
    {
        out.line(&format!("impl std::fmt::Display for {ty} {{"));
        out.level += 1;
        out.line("fn fmt(&self, __korr_f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {");
        out.level += 1;
        if let Some(f) = im.fns.iter().find(|f| f.name == "fmt") {
            if let Some(body) = &f.body {
                out.line("let __korr_s: String = (|| -> String {");
                out.level += 1;
                let empty_views = EmitScope::default();
                emit_block(out, ck, body, prefix, true, &empty_views);
                out.level -= 1;
                out.line("})();");
                out.line("write!(__korr_f, \"{__korr_s}\")");
            }
        }
        out.level -= 1;
        out.line("}");
        out.level -= 1;
        out.line("}");
        return;
    }
    if let Some(trait_name) = &im.trait_name {
        out.line(&format!("impl {trait_name} for {ty} {{"));
    } else {
        out.line(&format!("impl {ty} {{"));
    }
    out.level += 1;
    for f in &im.fns {
        let public = if im.trait_name.is_some() {
            false
        } else {
            f.is_pub || !prefix.is_empty()
        };
        emit_fn(
            out,
            ck,
            f,
            prefix,
            public,
            None,
            im.trait_name.is_none(),
            false,
        );
    }
    out.level -= 1;
    out.line("}");
}

fn emit_extern(out: &mut Out, ck: &Checked, ex: &ExternItem, prefix: &[String]) {
    if let Some(crate_prefix) = rust_crate_prefix(&ex.abi) {
        let public = !prefix.is_empty();
        for f in &ex.fns {
            emit_rust_extern(out, ck, f, crate_prefix, public);
        }
        return;
    }
    if ex.abi == "C" {
        out.line("extern \"C\" {");
        out.level += 1;
        for f in &ex.fns {
            emit_fn(out, ck, f, prefix, false, None, false, false);
        }
        out.level -= 1;
        out.line("}");
        return;
    }
    for f in &ex.fns {
        emit_fn(out, ck, f, prefix, false, Some(&ex.abi), false, false);
    }
}

fn rust_crate_prefix(abi: &str) -> Option<&str> {
    // `Rust\n{prefix}` stashes the crate prefix; bare `Rust` has none.
    if abi == "Rust" {
        Some("")
    } else {
        abi.strip_prefix("Rust\n")
    }
}

fn emit_rust_extern(out: &mut Out, ck: &Checked, f: &FnItem, crate_prefix: &str, public: bool) {
    let korr_name = last_path_seg(&f.name);
    let mut sig = String::new();
    if public {
        sig.push_str("pub ");
    }
    sig.push_str("fn ");
    sig.push_str(korr_name);
    sig.push_str(&gen_list(&f.generics));
    sig.push('(');
    for (i, p) in f.params.iter().enumerate() {
        if i > 0 {
            sig.push_str(", ");
        }
        sig.push_str(&emit_param(ck, p, &f.generics, false, &[]));
    }
    sig.push(')');
    let ret = f.ret.as_ref().map(|t| ty_of(t, &f.generics));
    if let Some(ret) = &ret {
        sig.push_str(" -> ");
        sig.push_str(&ret.rust());
    }
    sig.push_str(" {");
    out.line(&sig);
    out.level += 1;
    let target = if crate_prefix.is_empty() {
        f.name.clone()
    } else {
        format!("{crate_prefix}::{}", f.name)
    };
    let args = f
        .params
        .iter()
        .map(|p| p.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let call = format!("{target}({args})");
    // Korr `T!String` is Result<T, String>; foreign Results need an error adapter.
    let body = if ret.as_ref().is_some_and(result_string_err) {
        format!("{call}.map_err(|e| e.to_string())")
    } else {
        call
    };
    out.line(&body);
    out.level -= 1;
    out.line("}");
}

fn result_string_err(ty: &Ty) -> bool {
    matches!(ty, Ty::Result(_, err) if err.as_ref() == &Ty::String)
}

fn last_path_seg(name: &str) -> &str {
    name.rsplit_once("::").map_or(name, |(_, last)| last)
}
