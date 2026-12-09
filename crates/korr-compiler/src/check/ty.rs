//! Internal type representation, union lifting, recursion checks, and unification.

use std::collections::HashMap;

use crate::ast::*;

use super::index::{Index, StructInfo};
use super::{Ck, Need};

// ============================================================================
//  TYPE REPRESENTATION — Korr's internal type universe & Rust lowering
// ============================================================================

/// Internal type representation used throughout typechecking and codegen.
/// `korr()` formats for humans and diagnostics; `rust()` emits valid Rust syntax.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ty {
    Unit,
    Never,
    Bool,
    Byte,
    Int,
    Long,
    Uint,
    Ulong,
    Float,
    String,
    Json,
    Vec(Box<Ty>),
    Array(Box<Ty>, usize),
    Named {
        path: Vec<String>,
        args: Vec<Ty>,
    },
    Result(Box<Ty>, Box<Ty>),
    Union(Vec<Ty>),
    Param(String),
    Tuple(Vec<Ty>),
    Iter(Box<Ty>),
    Closure {
        params: Vec<Ty>,
        ret: Option<Box<Ty>>,
    },
    Fn {
        params: Vec<Ty>,
        ret: Box<Ty>,
    },
    Dyn(String),
    Ptr {
        mutable: bool,
        inner: Box<Ty>,
    },
    Infer,
}

impl Ty {
    /// Formats a `Ty` the way Korr source spells it (diagnostics, hover text).
    pub fn korr(&self) -> String {
        match self {
            Ty::Unit => "unit".into(),
            Ty::Never => "never".into(),
            Ty::Bool => "bool".into(),
            Ty::Byte => "byte".into(),
            Ty::Int => "int".into(),
            Ty::Long => "long".into(),
            Ty::Uint => "uint".into(),
            Ty::Ulong => "ulong".into(),
            Ty::Float => "float".into(),
            Ty::String => "String".into(),
            Ty::Json => "Json".into(),
            Ty::Vec(t) => format!("Vec<{}>", t.korr()),
            Ty::Array(t, n) => format!("[{}; {n}]", t.korr()),
            Ty::Named { path, args } => {
                let n = path.last().cloned().unwrap_or_default();
                if args.is_empty() {
                    n
                } else {
                    let a = args.iter().map(Ty::korr).collect::<Vec<_>>().join(", ");
                    format!("{n}<{a}>")
                }
            }
            Ty::Result(o, e) => format!("Result<{}, {}>", o.korr(), e.korr()),
            Ty::Union(ms) => ms.iter().map(Ty::korr).collect::<Vec<_>>().join(" | "),
            Ty::Param(n) => n.clone(),
            Ty::Tuple(xs) => {
                let inner = xs.iter().map(Ty::korr).collect::<Vec<_>>().join(", ");
                format!("({inner})")
            }
            Ty::Iter(t) => format!("Iter<{}>", t.korr()),
            Ty::Closure { .. } => "closure".into(),
            Ty::Fn { params, ret } => {
                let ps = params.iter().map(Ty::korr).collect::<Vec<_>>().join(", ");
                format!("fn({ps}) {}", ret.korr())
            }
            Ty::Dyn(tr) => format!("dyn {tr}"),
            Ty::Ptr { mutable, inner } => {
                if *mutable {
                    format!("*mut {}", inner.korr())
                } else {
                    format!("*const {}", inner.korr())
                }
            }
            Ty::Infer => "_".into(),
        }
    }

    /// Lowers a `Ty` to its Rust backend representation.
    /// Stdlib types map directly to `std::` or Korr runtime shims (`KorrJson`, `KorrTcp*`).
    pub fn rust(&self) -> String {
        match self {
            Ty::Unit => "()".into(),
            Ty::Never => "()".into(),
            Ty::Bool => "bool".into(),
            Ty::Byte => "u8".into(),
            Ty::Int => "i32".into(),
            Ty::Long => "i64".into(),
            Ty::Uint => "u32".into(),
            Ty::Ulong => "u64".into(),
            Ty::Float => "f64".into(),
            Ty::String => "String".into(),
            Ty::Json => "KorrJson".into(),
            Ty::Vec(t) => format!("Vec<{}>", t.rust()),
            Ty::Array(t, n) => format!("[{}; {n}]", t.rust()),
            Ty::Named { path, args } => {
                let args_s = args.iter().map(Ty::rust).collect::<Vec<_>>().join(", ");
                if path.len() == 1 && path.last().map(String::as_str) == Some("HashMap") {
                    format!("std::collections::HashMap<{args_s}>")
                } else if path.len() == 1 && path.last().map(String::as_str) == Some("HashSet") {
                    format!("std::collections::HashSet<{args_s}>")
                } else if path.len() == 1 && path.last().map(String::as_str) == Some("Option") {
                    format!("Option<{args_s}>")
                } else if path.len() == 1 && path.last().map(String::as_str) == Some("Handle") {
                    format!("std::thread::JoinHandle<{args_s}>")
                } else if path.len() == 1 && path.last().map(String::as_str) == Some("Sender") {
                    format!("std::sync::mpsc::Sender<{args_s}>")
                } else if path.len() == 1 && path.last().map(String::as_str) == Some("Receiver") {
                    format!("std::sync::mpsc::Receiver<{args_s}>")
                } else if path.len() == 1
                    && path.last().map(String::as_str) == Some("TcpListener")
                    && args.is_empty()
                {
                    "KorrTcpListener".into()
                } else if path.len() == 1
                    && path.last().map(String::as_str) == Some("TcpStream")
                    && args.is_empty()
                {
                    "KorrTcpStream".into()
                } else if path.len() == 1
                    && path.last().map(String::as_str) == Some("UdpSocket")
                    && args.is_empty()
                {
                    "KorrUdpSocket".into()
                } else if path.len() == 1
                    && path.last().map(String::as_str) == Some("HttpResponse")
                    && args.is_empty()
                {
                    "KorrHttpResponse".into()
                } else if path.len() == 1
                    && path.last().map(String::as_str) == Some("HttpRequest")
                    && args.is_empty()
                {
                    "KorrHttpRequest".into()
                } else if path.len() == 1
                    && path.last().map(String::as_str) == Some("Child")
                    && args.is_empty()
                {
                    "KorrChild".into()
                } else if path.len() == 1 && path.last().map(String::as_str) == Some("Mutex") {
                    format!("KorrMutex<{args_s}>")
                } else if path.len() == 1
                    && path.last().map(String::as_str) == Some("AtomicInt")
                    && args.is_empty()
                {
                    "KorrAtomicInt".into()
                } else if args.is_empty() {
                    path.join("::")
                } else {
                    format!("{}<{args_s}>", path.join("::"))
                }
            }
            Ty::Result(o, e) => format!("Result<{}, {}>", o.rust(), e.rust()),
            Ty::Union(ms) => union_rust_name(ms),
            Ty::Param(n) => n.clone(),
            Ty::Tuple(xs) => {
                let inner = xs.iter().map(Ty::rust).collect::<Vec<_>>().join(", ");
                format!("({inner})")
            }
            Ty::Iter(_) => "/*iter*/ ()".into(),
            Ty::Closure { .. } => "/*closure*/ ()".into(),
            Ty::Fn { params, ret } => {
                let ps = params.iter().map(Ty::rust).collect::<Vec<_>>().join(", ");
                format!("impl Fn({ps}) -> {}", ret.rust())
            }
            Ty::Dyn(tr) => format!("Box<dyn {tr}>"),
            Ty::Ptr { mutable, inner } => {
                if *mutable {
                    format!("*mut {}", inner.rust())
                } else {
                    format!("*const {}", inner.rust())
                }
            }
            Ty::Infer => "_".into(),
        }
    }

    /// Render canonical user type paths relative to their Rust module. Builtin
    /// types stay in the prelude; enclosing and sibling types use crate paths.
    pub(crate) fn rust_in(&self, scope: &[String]) -> String {
        fix_ty(self.clone(), &|path| {
            let builtin = path.len() == 1
                && matches!(
                    path[0].as_str(),
                    "Option"
                        | "HashMap"
                        | "HashSet"
                        | "Handle"
                        | "Sender"
                        | "Receiver"
                        | "TcpListener"
                        | "TcpStream"
                        | "UdpSocket"
                        | "HttpRequest"
                        | "HttpResponse"
                        | "Child"
                        | "Mutex"
                        | "AtomicInt"
                );
            if builtin || scope.is_empty() {
                path
            } else if path.starts_with(scope) && path.len() > scope.len() {
                path[scope.len()..].to_vec()
            } else {
                std::iter::once("crate".to_string()).chain(path).collect()
            }
        })
        .rust()
    }

    pub(crate) fn numeric(&self) -> bool {
        matches!(
            self,
            Ty::Byte | Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong | Ty::Float
        )
    }

    pub(crate) fn integer(&self) -> bool {
        matches!(self, Ty::Byte | Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong)
    }
}

// ============================================================================
//  UNION TYPES — flattening, sorting, and lifting into KorrUnion_* enums
// ============================================================================

// Each distinct union type lowers to a generated Rust enum `KorrUnion_<M1>_<M2>...`.
// Canonicalization ensures `int | String` and `String | int` (or nested unions) are the same type.
pub(crate) fn union_variant_name(ty: &Ty) -> String {
    match ty {
        Ty::Named { path, args } if args.is_empty() => {
            path.last().cloned().unwrap_or_else(|| "Unknown".into())
        }
        Ty::String => "String".into(),
        Ty::Int => "Int".into(),
        Ty::Long => "Long".into(),
        Ty::Uint => "Uint".into(),
        Ty::Ulong => "Ulong".into(),
        Ty::Float => "Float".into(),
        Ty::Bool => "Bool".into(),
        Ty::Byte => "Byte".into(),
        _ => ty
            .korr()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>()
            .trim_matches('_')
            .to_string(),
    }
}

pub(crate) fn union_rust_name(members: &[Ty]) -> String {
    let parts: Vec<String> = members.iter().map(union_variant_name).collect();
    format!("KorrUnion_{}", parts.join("_"))
}

/// Flattens nested unions, sorts members deterministically, and unwraps 1-element unions.
pub(crate) fn canonical_union(members: Vec<Ty>) -> Ty {
    let mut flat = Vec::new();
    for m in members {
        match m {
            Ty::Union(inner) => flat.extend(inner),
            other => flat.push(other),
        }
    }
    flat.sort_by_key(|t| t.korr());
    let mut dedup: Vec<Ty> = Vec::new();
    for m in flat {
        if !dedup.contains(&m) {
            dedup.push(m);
        }
    }
    if dedup.len() == 1 {
        dedup.pop().unwrap()
    } else {
        Ty::Union(dedup)
    }
}

/// Describes how a narrower type or sub-union widens into a target union enum.
#[derive(Clone, Debug)]
pub(crate) enum UnionLift {
    Member {
        enum_name: String,
        variant: String,
    },
    SubUnion {
        from_enum: String,
        to_enum: String,
        variants: Vec<String>,
    },
}

pub(super) fn union_lift(from: &Ty, members: &[Ty]) -> Option<UnionLift> {
    let to_enum = union_rust_name(members);
    if let Ty::Union(sub) = from {
        if sub.iter().all(|m| members.contains(m)) {
            return Some(UnionLift::SubUnion {
                from_enum: union_rust_name(sub),
                to_enum,
                variants: sub.iter().map(union_variant_name).collect(),
            });
        }
        return None;
    }
    if members.contains(from) {
        return Some(UnionLift::Member {
            enum_name: to_enum,
            variant: union_variant_name(from),
        });
    }
    None
}

pub(crate) fn ty_of(ty: &Type, generics: &[String]) -> Ty {
    match &ty.kind {
        TypeKind::Tuple(xs) => Ty::Tuple(xs.iter().map(|t| ty_of(t, generics)).collect()),
        TypeKind::Array(t, n) => Ty::Array(Box::new(ty_of(t, generics)), *n),
        TypeKind::Bang(ok, err) => Ty::Result(
            Box::new(ty_of(ok, generics)),
            Box::new(ty_of(err, generics)),
        ),
        TypeKind::Union(xs) => canonical_union(xs.iter().map(|t| ty_of(t, generics)).collect()),
        TypeKind::Fn { params, ret } => Ty::Fn {
            params: params.iter().map(|t| ty_of(t, generics)).collect(),
            ret: Box::new(ty_of(ret, generics)),
        },
        TypeKind::Dyn(tr) => Ty::Dyn(tr.clone()),
        TypeKind::Ptr { mutable, inner } => Ty::Ptr {
            mutable: *mutable,
            inner: Box::new(ty_of(inner, generics)),
        },
        TypeKind::Path(path, args) => {
            let name = path.segs.last().map(|s| s.name.as_str()).unwrap_or("");
            let args: Vec<Ty> = args.iter().map(|t| ty_of(t, generics)).collect();
            if path.segs.len() == 1 && args.is_empty() && generics.iter().any(|g| g == name) {
                return Ty::Param(name.to_string());
            }
            // Preserve invalid arity and qualified names for validation rather
            // than silently discarding their path or extra type arguments.
            let builtin_arity = match name {
                "bool" | "byte" | "int" | "long" | "uint" | "ulong" | "float" | "String"
                | "Error" | "Json" => Some(0),
                "Vec" => Some(1),
                _ => None,
            };
            if path.segs.len() != 1 || builtin_arity.is_some_and(|arity| args.len() != arity) {
                return Ty::Named {
                    path: path
                        .segs
                        .iter()
                        .map(|segment| segment.name.clone())
                        .collect(),
                    args,
                };
            }
            match name {
                "bool" => Ty::Bool,
                "byte" => Ty::Byte,
                "int" => Ty::Int,
                "long" => Ty::Long,
                "uint" => Ty::Uint,
                "ulong" => Ty::Ulong,
                "float" => Ty::Float,
                "String" | "Error" => Ty::String,
                "Json" => Ty::Json,
                "Vec" => Ty::Vec(Box::new(args.first().cloned().unwrap_or(Ty::Int))),
                "Option" => Ty::Named {
                    path: vec!["Option".into()],
                    args,
                },
                "HashMap" => Ty::Named {
                    path: vec!["HashMap".into()],
                    args,
                },
                "HashSet" => Ty::Named {
                    path: vec!["HashSet".into()],
                    args,
                },
                "Result" if args.len() == 2 => {
                    let mut args = args;
                    let err = args.pop().unwrap();
                    let ok = args.pop().unwrap();
                    Ty::Result(Box::new(ok), Box::new(err))
                }
                _ => {
                    let mut p: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
                    if p.is_empty() {
                        p.push(name.to_string());
                    }
                    Ty::Named { path: p, args }
                }
            }
        }
    }
}

// Sanity cap so a mutually recursive type blows the depth check instead of the Rust stack.
const MAX_TYPE_DEPTH: u32 = 256;

/// Rejects infinite-size value structs (direct or mutual recursion without indirection).
pub(super) fn struct_is_recursive(index: &Index, info: &StructInfo) -> bool {
    let ty = Ty::Named {
        path: info.path.clone(),
        args: info.generics.iter().map(|g| Ty::Param(g.clone())).collect(),
    };
    ty_inline_recursive(index, &ty, &mut Vec::new(), &mut Vec::new(), 0)
}

fn ty_inline_recursive(
    index: &Index,
    ty: &Ty,
    structs: &mut Vec<Vec<String>>,
    tys: &mut Vec<Ty>,
    depth: u32,
) -> bool {
    match ty {
        Ty::Result(a, b) => {
            if depth >= MAX_TYPE_DEPTH {
                return true;
            }
            ty_inline_recursive(index, a, structs, tys, depth + 1)
                || ty_inline_recursive(index, b, structs, tys, depth + 1)
        }
        Ty::Union(ms) => {
            if depth >= MAX_TYPE_DEPTH {
                return true;
            }
            ms.iter()
                .any(|t| ty_inline_recursive(index, t, structs, tys, depth + 1))
        }
        Ty::Tuple(xs) => {
            if depth >= MAX_TYPE_DEPTH {
                return true;
            }
            xs.iter()
                .any(|t| ty_inline_recursive(index, t, structs, tys, depth + 1))
        }
        Ty::Array(t, _) => {
            if depth >= MAX_TYPE_DEPTH {
                return true;
            }
            ty_inline_recursive(index, t, structs, tys, depth + 1)
        }
        Ty::Named { path, args } => {
            if matches!(path.last().map(String::as_str), Some("HashMap" | "HashSet")) {
                return false;
            }
            if tys.iter().any(|prev| prev == ty) {
                return true;
            }
            if let Some(info) = index.structs.iter().find(|s| &s.path == path) {
                if structs.iter().any(|p| p == &info.path) {
                    return true;
                }
                if depth >= MAX_TYPE_DEPTH {
                    return true;
                }
                structs.push(info.path.clone());
                tys.push(ty.clone());
                let map = subst_map(&info.generics, args);
                let hit = info.fields.iter().any(|(_, field)| {
                    ty_inline_recursive(index, &apply(field, &map), structs, tys, depth + 1)
                });
                tys.pop();
                structs.pop();
                hit
            } else if let Some(info) = index.enums.iter().find(|e| &e.path == path) {
                if depth >= MAX_TYPE_DEPTH {
                    return true;
                }
                tys.push(ty.clone());
                let map = subst_map(&info.generics, args);
                let name = info.path.last().map(String::as_str);
                let hit = info.variants.iter().any(|(_, fields)| {
                    fields.iter().any(|field| {
                        let field = apply(field, &map);
                        if enum_field_boxed(name, &field) {
                            false
                        } else {
                            ty_inline_recursive(index, &field, structs, tys, depth + 1)
                        }
                    })
                });
                tys.pop();
                hit
            } else {
                false
            }
        }
        _ => false,
    }
}

// Self-referential enum payloads get boxed in codegen, so direct enum recursion is fine.
fn enum_field_boxed(enum_name: Option<&str>, ty: &Ty) -> bool {
    let Some(name) = enum_name else {
        return false;
    };
    matches!(ty, Ty::Named { path, .. } if path.last().map(String::as_str) == Some(name))
}

pub(super) fn fix_ty(ty: Ty, canon: &dyn Fn(Vec<String>) -> Vec<String>) -> Ty {
    match ty {
        Ty::Vec(t) => Ty::Vec(Box::new(fix_ty(*t, canon))),
        Ty::Array(t, n) => Ty::Array(Box::new(fix_ty(*t, canon)), n),
        Ty::Tuple(xs) => Ty::Tuple(xs.into_iter().map(|t| fix_ty(t, canon)).collect()),
        Ty::Iter(t) => Ty::Iter(Box::new(fix_ty(*t, canon))),
        Ty::Closure { params, ret } => Ty::Closure {
            params: params.into_iter().map(|t| fix_ty(t, canon)).collect(),
            ret: ret.map(|t| Box::new(fix_ty(*t, canon))),
        },
        Ty::Fn { params, ret } => Ty::Fn {
            params: params.into_iter().map(|t| fix_ty(t, canon)).collect(),
            ret: Box::new(fix_ty(*ret, canon)),
        },
        Ty::Result(a, b) => Ty::Result(Box::new(fix_ty(*a, canon)), Box::new(fix_ty(*b, canon))),
        Ty::Union(ms) => canonical_union(ms.into_iter().map(|t| fix_ty(t, canon)).collect()),
        Ty::Named { path, args } => Ty::Named {
            path: canon(path),
            args: args.into_iter().map(|t| fix_ty(t, canon)).collect(),
        },
        Ty::Ptr { mutable, inner } => Ty::Ptr {
            mutable,
            inner: Box::new(fix_ty(*inner, canon)),
        },
        other => other,
    }
}

pub(super) fn subst_map(params: &[String], args: &[Ty]) -> HashMap<String, Ty> {
    params.iter().cloned().zip(args.iter().cloned()).collect()
}

pub(crate) fn apply(ty: &Ty, map: &HashMap<String, Ty>) -> Ty {
    match ty {
        Ty::Param(n) => map.get(n).cloned().unwrap_or_else(|| ty.clone()),
        Ty::Vec(t) => Ty::Vec(Box::new(apply(t, map))),
        Ty::Array(t, n) => Ty::Array(Box::new(apply(t, map)), *n),
        Ty::Tuple(xs) => Ty::Tuple(xs.iter().map(|t| apply(t, map)).collect()),
        Ty::Iter(t) => Ty::Iter(Box::new(apply(t, map))),
        Ty::Closure { params, ret } => Ty::Closure {
            params: params.iter().map(|t| apply(t, map)).collect(),
            ret: ret.as_ref().map(|t| Box::new(apply(t, map))),
        },
        Ty::Fn { params, ret } => Ty::Fn {
            params: params.iter().map(|t| apply(t, map)).collect(),
            ret: Box::new(apply(ret, map)),
        },
        Ty::Result(a, b) => Ty::Result(Box::new(apply(a, map)), Box::new(apply(b, map))),
        Ty::Union(ms) => canonical_union(ms.iter().map(|t| apply(t, map)).collect()),
        Ty::Named { path, args } => Ty::Named {
            path: path.clone(),
            args: args.iter().map(|t| apply(t, map)).collect(),
        },
        Ty::Ptr { mutable, inner } => Ty::Ptr {
            mutable: *mutable,
            inner: Box::new(apply(inner, map)),
        },
        _ => ty.clone(),
    }
}

pub(crate) fn is_const_primitive(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Bool | Ty::Byte | Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong | Ty::Float
    )
}

pub(super) fn mark_ty_set(
    index: &Index,
    ty: &Ty,
    set: &mut std::collections::HashSet<Vec<String>>,
) {
    match ty {
        Ty::Named { path, args } => {
            let canon_path = index
                .structs
                .iter()
                .map(|s| &s.path)
                .chain(index.enums.iter().map(|e| &e.path))
                .find(|p| *p == path)
                .cloned()
                .unwrap_or_else(|| path.clone());
            if set.insert(canon_path.clone()) {
                if let Some(st) = index.structs.iter().find(|s| s.path == canon_path) {
                    for (_, ft) in &st.fields {
                        mark_ty_set(index, ft, set);
                    }
                } else if let Some(en) = index.enums.iter().find(|e| e.path == canon_path) {
                    for (_, ts) in &en.variants {
                        for vt in ts {
                            mark_ty_set(index, vt, set);
                        }
                    }
                }
            }
            for a in args {
                mark_ty_set(index, a, set);
            }
        }
        Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) | Ty::Ptr { inner: t, .. } => {
            mark_ty_set(index, t, set)
        }
        Ty::Result(a, b) => {
            mark_ty_set(index, a, set);
            mark_ty_set(index, b, set);
        }
        Ty::Union(ms) | Ty::Tuple(ms) => {
            for m in ms {
                mark_ty_set(index, m, set);
            }
        }
        _ => {}
    }
}

// ============================================================================
//  TYPE & SUBSTITUTION HELPERS — small utilities and literal coercion
// ============================================================================

pub(super) fn bare_none(e: &Expr) -> bool {
    let ExprKind::Path(p) = &e.kind else {
        return false;
    };
    p.segs.last().is_some_and(|s| s.name == "None") && p.segs.iter().all(|s| s.tys.is_empty())
}

pub(super) fn named1(name: &str, arg: Ty) -> Ty {
    Ty::Named {
        path: vec![name.to_string()],
        args: vec![arg],
    }
}

pub(super) fn channel_ty(inner: Ty) -> Ty {
    Ty::Tuple(vec![
        named1("Sender", inner.clone()),
        named1("Receiver", inner),
    ])
}

pub(super) fn named_arg(ty: &Ty, name: &str) -> Option<Ty> {
    let Ty::Named { path, args } = ty else {
        return None;
    };
    if path.last().map(String::as_str) != Some(name) || args.len() != 1 {
        return None;
    }
    args.first().cloned()
}

pub(crate) fn bind_subst(param: &Ty, got: &Ty, subst: &mut HashMap<String, Ty>) {
    match param {
        Ty::Param(n) => {
            subst.entry(n.clone()).or_insert_with(|| got.clone());
        }
        Ty::Vec(p) => {
            if let Ty::Vec(g) = got {
                bind_subst(p, g, subst);
            }
        }
        Ty::Array(p, np) => {
            if let Ty::Array(g, ng) = got {
                if np == ng {
                    bind_subst(p, g, subst);
                }
            }
        }
        Ty::Tuple(params) => {
            if let Ty::Tuple(args) = got {
                if params.len() == args.len() {
                    for (param, arg) in params.iter().zip(args) {
                        bind_subst(param, arg, subst);
                    }
                }
            }
        }
        Ty::Result(a, b) => {
            if let Ty::Result(c, d) = got {
                bind_subst(a, c, subst);
                bind_subst(b, d, subst);
            }
        }
        Ty::Union(ms) => {
            if let Ty::Union(gs) = got {
                for (p, g) in ms.iter().zip(gs.iter()) {
                    bind_subst(p, g, subst);
                }
            }
        }
        Ty::Named { args, .. } => {
            if let Ty::Named { args: gargs, .. } = got {
                for (p, g) in args.iter().zip(gargs.iter()) {
                    bind_subst(p, g, subst);
                }
            }
        }
        Ty::Fn { params, ret } => {
            if let Ty::Fn {
                params: gparams,
                ret: gret,
            } = got
            {
                for (p, g) in params.iter().zip(gparams.iter()) {
                    bind_subst(p, g, subst);
                }
                bind_subst(ret, gret, subst);
            }
        }
        Ty::Ptr {
            mutable: mp,
            inner: ip,
        } => {
            if let Ty::Ptr {
                mutable: mg,
                inner: ig,
            } = got
            {
                if mp == mg {
                    bind_subst(ip, ig, subst);
                }
            }
        }
        _ => {}
    }
}

pub(super) fn lit_fits(n: i64, ty: &Ty) -> bool {
    match ty {
        Ty::Byte => (0..=255).contains(&n),
        Ty::Int => (i32::MIN as i64) <= n && n <= (i32::MAX as i64),
        Ty::Uint => n >= 0 && n <= (u32::MAX as i64),
        Ty::Ulong => n >= 0,
        Ty::Long | Ty::Float => true,
        _ => (i32::MIN as i64) <= n && n <= (i32::MAX as i64),
    }
}

pub(super) fn coerce_lit(expected: Option<&Ty>) -> Ty {
    match expected {
        Some(Ty::Byte) => Ty::Byte,
        Some(Ty::Long) => Ty::Long,
        Some(Ty::Uint) => Ty::Uint,
        Some(Ty::Ulong) => Ty::Ulong,
        Some(Ty::Float) => Ty::Float,
        Some(Ty::Int) => Ty::Int,
        _ => Ty::Int,
    }
}

impl Ck<'_> {
    // ============================================================================
    //  UNIFICATION, SCOPES & DIAGNOSTICS — type matching, LSP facts, error helpers
    // ============================================================================

    pub(super) fn has_infer(ty: &Ty) -> bool {
        match ty {
            Ty::Infer => true,
            Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) | Ty::Ptr { inner: t, .. } => {
                Self::has_infer(t)
            }
            Ty::Result(a, b) => Self::has_infer(a) || Self::has_infer(b),
            Ty::Union(ms) => ms.iter().any(Self::has_infer),
            Ty::Tuple(xs) => xs.iter().any(Self::has_infer),
            Ty::Named { args, .. } => args.iter().any(Self::has_infer),
            Ty::Fn { params, ret } => params.iter().any(Self::has_infer) || Self::has_infer(ret),
            Ty::Closure { params, ret } => {
                params.iter().any(Self::has_infer)
                    || ret.as_ref().is_some_and(|t| Self::has_infer(t))
            }
            _ => false,
        }
    }

    /// Structural compatibility. Generic parameters in definitions are rigid;
    /// call inference substitutes them before checking compatibility.
    pub(super) fn ty_matches(want: &Ty, got: &Ty) -> bool {
        if *got == Ty::Never || *want == Ty::Never || want == got {
            return true;
        }
        if matches!(want, Ty::Infer) || matches!(got, Ty::Infer) {
            return true;
        }
        match (want, got) {
            (Ty::Vec(a), Ty::Vec(b)) | (Ty::Iter(a), Ty::Iter(b)) => Self::ty_matches(a, b),
            (Ty::Array(a, na), Ty::Array(b, nb)) => na == nb && Self::ty_matches(a, b),
            (Ty::Result(ao, ae), Ty::Result(bo, be)) => {
                Self::ty_matches(ao, bo) && Self::ty_matches(ae, be)
            }
            (Ty::Union(a), Ty::Union(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Self::ty_matches(x, y))
            }
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| Self::ty_matches(x, y))
            }
            (Ty::Named { path: p1, args: a1 }, Ty::Named { path: p2, args: a2 }) => {
                p1 == p2
                    && a1.len() == a2.len()
                    && a1.iter().zip(a2).all(|(x, y)| Self::ty_matches(x, y))
            }
            (Ty::Fn { params: a, ret: ar }, Ty::Fn { params: b, ret: br }) => {
                Self::fn_matches(a, ar, b, br)
            }
            (
                Ty::Fn { params: a, ret: ar },
                Ty::Closure {
                    params: b,
                    ret: Some(br),
                },
            )
            | (
                Ty::Closure {
                    params: a,
                    ret: Some(ar),
                },
                Ty::Fn { params: b, ret: br },
            ) => Self::fn_matches(a, ar, b, br),
            (
                Ty::Ptr {
                    mutable: ma,
                    inner: ia,
                },
                Ty::Ptr {
                    mutable: mb,
                    inner: ib,
                },
            ) => ma == mb && Self::ty_matches(ia, ib),
            _ => false,
        }
    }

    pub(super) fn validate_ty(&mut self, ty: &Ty, span: Span) {
        match ty {
            Ty::Dyn(tr) => {
                if !self
                    .index
                    .traits
                    .iter()
                    .any(|t| t.path.last().map(String::as_str) == Some(tr.as_str()))
                {
                    self.err(span, "E_UNDEF", format!("undefined trait {tr}"));
                }
            }
            Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) | Ty::Ptr { inner: t, .. } => {
                self.validate_ty(t, span);
            }
            Ty::Result(a, b) => {
                self.validate_ty(a, span);
                self.validate_ty(b, span);
            }
            Ty::Union(xs) | Ty::Tuple(xs) => {
                for x in xs {
                    self.validate_ty(x, span);
                }
            }
            Ty::Named { path, args } => {
                let builtin_arity = if path.len() == 1 {
                    match path[0].as_str() {
                        "bool" | "byte" | "int" | "long" | "uint" | "ulong" | "float"
                        | "String" | "Error" | "Json" => Some(0),
                        "Vec" => Some(1),
                        "HashMap" | "Result" => Some(2),
                        "HashSet" | "Option" | "Mutex" | "Handle" | "Sender" | "Receiver" => {
                            Some(1)
                        }
                        "TcpListener" | "TcpStream" | "UdpSocket" | "HttpRequest"
                        | "HttpResponse" | "Child" | "AtomicInt" => Some(0),
                        _ => None,
                    }
                } else {
                    None
                };
                let arity = builtin_arity.or_else(|| {
                    self.index
                        .structs
                        .iter()
                        .find(|item| item.path == *path)
                        .map(|item| item.generics.len())
                        .or_else(|| {
                            self.index
                                .enums
                                .iter()
                                .find(|item| item.path == *path)
                                .map(|item| item.generics.len())
                        })
                        .or_else(|| {
                            match super::resolve::lookup_any(
                                self.index,
                                &self.index.root,
                                &self.mod_path,
                                path,
                            ) {
                                Some(super::resolve::Found::Struct(id)) => {
                                    Some(self.index.structs[id].generics.len())
                                }
                                Some(super::resolve::Found::Enum(id)) => {
                                    Some(self.index.enums[id].generics.len())
                                }
                                _ => None,
                            }
                        })
                });
                match arity {
                    None => self.err(
                        span,
                        "E_UNDEF",
                        format!("undefined type {}", path.join("::")),
                    ),
                    Some(want) if args.len() != want => self.err(
                        span,
                        "E_TYPE",
                        format!(
                            "{} expects {want} type arguments, found {}",
                            path.join("::"),
                            args.len()
                        ),
                    ),
                    _ => {}
                }
                for a in args {
                    self.validate_ty(a, span);
                }
            }
            Ty::Fn { params, ret } => {
                for p in params {
                    self.validate_ty(p, span);
                }
                self.validate_ty(ret, span);
            }
            _ => {}
        }
    }

    pub(super) fn coerce_dyn(&mut self, expr: &Expr, got: &Ty, tr: &str, span: Span, need: Need) {
        if *got == Ty::Never || *got == Ty::Infer || matches!(got, Ty::Dyn(g) if g == tr) {
            return;
        }
        if matches!(need, Need::W) {
            self.err(
                span,
                "E_TYPE",
                format!("expected dyn {tr}, found {}", got.korr()),
            );
            return;
        }
        if self.type_implements_trait(got, tr) {
            self.dyn_box.insert(expr.id);
            self.dyn_box_traits.insert(expr.id, tr.to_string());
        } else {
            self.err(
                span,
                "E_TYPE",
                format!("{} does not implement {tr}", got.korr()),
            );
        }
    }

    pub(super) fn unify(&mut self, want: &Ty, got: &Ty, span: Span, _what: &str) {
        if Self::ty_matches(want, got) {
            return;
        }
        self.err(
            span,
            "E_TYPE",
            format!("expected {}, found {}", want.korr(), got.korr()),
        );
    }

    pub(super) fn mark_debug_ty(&mut self, ty: &Ty) {
        mark_ty_set(self.index, ty, &mut self.debug_types);
    }

    pub(super) fn mark_clone_ty(&mut self, ty: &Ty) {
        mark_ty_set(self.index, ty, &mut self.clone_types);
    }

    pub(super) fn mark_display_ty(&mut self, ty: &Ty) {
        if let Ty::Named { path, .. } = ty {
            if let Some(canon_path) = self.user_struct_or_enum_path(path) {
                self.display_types.insert(canon_path.clone());
                if !self.index.has_display(&canon_path) {
                    mark_ty_set(self.index, ty, &mut self.debug_types);
                }
            }
        }
    }

    pub(super) fn collect_union_member_types(&mut self) {
        let mut tys: Vec<Ty> = Vec::new();
        for f in &self.index.funcs {
            for p in &f.params {
                tys.push(p.ty.clone());
            }
            tys.push(f.ret.clone());
        }
        for s in &self.index.structs {
            for (_, t) in &s.fields {
                tys.push(t.clone());
            }
        }
        for e in &self.index.enums {
            for (_, fs) in &e.variants {
                tys.extend(fs.iter().cloned());
            }
        }
        for t in self.const_types.values() {
            tys.push(t.clone());
        }
        for t in self.exprs.values() {
            tys.push(t.clone());
        }
        for ty in &tys {
            self.scan_for_unions(ty);
        }
    }

    pub(super) fn scan_for_unions(&mut self, ty: &Ty) {
        match ty {
            Ty::Union(ms) => {
                for m in ms {
                    mark_ty_set(self.index, m, &mut self.union_types);
                }
            }
            Ty::Vec(t) | Ty::Iter(t) | Ty::Array(t, _) | Ty::Ptr { inner: t, .. } => {
                self.scan_for_unions(t)
            }
            Ty::Result(a, b) => {
                self.scan_for_unions(a);
                self.scan_for_unions(b);
            }
            Ty::Tuple(xs) => {
                for x in xs {
                    self.scan_for_unions(x);
                }
            }
            Ty::Named { args, .. } => {
                for a in args {
                    self.scan_for_unions(a);
                }
            }
            Ty::Fn { params, ret } => {
                for p in params {
                    self.scan_for_unions(p);
                }
                self.scan_for_unions(ret);
            }
            Ty::Closure { params, ret } => {
                for p in params {
                    self.scan_for_unions(p);
                }
                if let Some(r) = ret {
                    self.scan_for_unions(r);
                }
            }
            _ => {}
        }
    }

    pub(super) fn fn_matches(a: &[Ty], ar: &Ty, b: &[Ty], br: &Ty) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| Self::ty_matches(x, y))
            && Self::ty_matches(ar, br)
    }
}
