//! Types, name resolution, and mode checking.

use std::collections::HashMap;

use crate::ast::*;
use crate::diag::Diag;
use crate::parse::parse;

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
                if path.last().map(String::as_str) == Some("HashMap") {
                    format!("std::collections::HashMap<{args_s}>")
                } else if path.last().map(String::as_str) == Some("HashSet") {
                    format!("std::collections::HashSet<{args_s}>")
                } else if path.last().map(String::as_str) == Some("Option") {
                    format!("Option<{args_s}>")
                } else if path.last().map(String::as_str) == Some("Handle") {
                    format!("std::thread::JoinHandle<{args_s}>")
                } else if path.last().map(String::as_str) == Some("Sender") {
                    format!("std::sync::mpsc::Sender<{args_s}>")
                } else if path.last().map(String::as_str) == Some("Receiver") {
                    format!("std::sync::mpsc::Receiver<{args_s}>")
                } else if path.last().map(String::as_str) == Some("TcpListener") && args.is_empty()
                {
                    "KorrTcpListener".into()
                } else if path.last().map(String::as_str) == Some("TcpStream") && args.is_empty() {
                    "KorrTcpStream".into()
                } else if path.last().map(String::as_str) == Some("UdpSocket") && args.is_empty() {
                    "KorrUdpSocket".into()
                } else if path.last().map(String::as_str) == Some("HttpResponse") && args.is_empty()
                {
                    "KorrHttpResponse".into()
                } else if path.last().map(String::as_str) == Some("HttpRequest") && args.is_empty()
                {
                    "KorrHttpRequest".into()
                } else if path.last().map(String::as_str) == Some("Child") && args.is_empty() {
                    "KorrChild".into()
                } else if path.last().map(String::as_str) == Some("Mutex") {
                    format!("KorrMutex<{args_s}>")
                } else if path.last().map(String::as_str) == Some("AtomicInt") && args.is_empty() {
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

fn union_lift(from: &Ty, members: &[Ty]) -> Option<UnionLift> {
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

// ============================================================================
//  SYMBOL INDEX & LSP FACTS — metadata tables built before typechecking
// ============================================================================

#[derive(Clone, Debug)]
pub(crate) struct ParamInfo {
    pub name: String,
    pub mode: Mode,
    pub ty: Ty,
    pub default: Option<Expr>,
    pub span: Span,
    pub fact: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct FuncInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub generic_bounds: Vec<(String, Vec<String>)>,
    pub params: Vec<ParamInfo>,
    pub ret: Ty,
    pub abi: Option<String>,
    pub extern_paths: Vec<Vec<String>>,
    pub is_trait: bool,
    pub test: bool,
    pub is_pub: bool,
    pub body: Option<Block>,
    pub fact: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct TraitInfo {
    pub path: Vec<String>,
    pub fns: Vec<FuncInfo>,
}

#[derive(Clone, Debug)]
pub(crate) struct ImplTraitInfo {
    pub trait_name: String,
    pub target_ty: Ty,
    pub fns: Vec<FuncInfo>,
}

#[derive(Clone, Debug)]
pub(crate) struct StructInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub fields: Vec<(String, Ty)>,
    pub is_pub: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct EnumInfo {
    pub path: Vec<String>,
    pub generics: Vec<String>,
    pub variants: Vec<(String, Vec<Ty>)>,
    pub is_pub: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ConstInfo {
    pub path: Vec<String>,
    pub ty: Ty,
    pub expr_id: u32,
    pub is_pub: bool,
    pub fact: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct ConstRef {
    pub is_fn: bool,
    pub local_id: Option<u32>,
}

/// Per-module symbol table and visibility tree.
#[derive(Clone, Debug)]
struct ModScope {
    funcs: Vec<usize>,
    structs: Vec<usize>,
    enums: Vec<usize>,
    consts: Vec<usize>,
    children: HashMap<String, ModScope>,
    imports: Vec<(String, Vec<String>, Span)>,
    is_pub: bool,
    has_pub: bool,
}

impl ModScope {
    fn new() -> Self {
        Self {
            funcs: vec![],
            structs: vec![],
            enums: vec![],
            consts: vec![],
            children: HashMap::new(),
            imports: vec![],
            is_pub: false,
            has_pub: false,
        }
    }
}

/// Global symbol index populated during Pass 1 before any function bodies are checked.
#[derive(Clone, Debug)]
pub(crate) struct Index {
    pub funcs: Vec<FuncInfo>,
    pub structs: Vec<StructInfo>,
    pub enums: Vec<EnumInfo>,
    pub consts: Vec<ConstInfo>,
    pub traits: Vec<TraitInfo>,
    pub impl_traits: Vec<ImplTraitInfo>,
    root: ModScope,
}

// Fact kind tags consumed by the LSP / hover / go-to-definition layer.
pub(crate) const F_FUNC: u8 = 1;
pub(crate) const F_PARAM: u8 = 2;
pub(crate) const F_LOCAL: u8 = 3;
pub(crate) const F_STRUCT: u8 = 4;
pub(crate) const F_FIELD: u8 = 5;
pub(crate) const F_ENUM: u8 = 6;
pub(crate) const F_VARIANT: u8 = 7;
pub(crate) const F_MODULE: u8 = 8;
pub(crate) const F_BUILTIN: u8 = 9;
pub(crate) const F_CONST: u8 = 10;
pub(crate) const F_TRAIT: u8 = 11;

#[derive(Clone, Debug)]
pub(crate) struct Fact {
    pub name: String,
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub end_col: u32,
    pub ty_text: String,
    pub mode: Option<Mode>,
    pub kind: u8,
    pub hover: String,
    pub def: u32,
    pub is_def: bool,
    pub scope_end_line: u32,
    pub scope_end_col: u32,
    pub owner: String,
    pub test: bool,
}

/// Everything codegen and the LSP need to know after typechecking finishes.
pub(crate) struct Checked {
    pub program: Program,
    pub errors: Vec<Diag>,
    pub exprs: HashMap<u32, Ty>,
    pub place_mode: HashMap<u32, Mode>,
    pub dropped: std::collections::HashSet<u32>,
    pub resolved_consts: HashMap<u32, ConstRef>,
    pub const_types: HashMap<Vec<String>, Ty>,
    pub const_is_fn: std::collections::HashSet<u32>,
    pub import_const_fns: std::collections::HashSet<Vec<String>>,
    pub resolved_calls: HashMap<u32, Vec<Expr>>,
    pub trait_calls: HashMap<u32, FuncInfo>,
    pub dyn_box: std::collections::HashSet<u32>,
    pub dyn_box_traits: HashMap<u32, String>,
    pub try_coerce: std::collections::HashSet<u32>,
    pub try_union_lift: HashMap<u32, UnionLift>,
    pub err_union_wrap: HashMap<u32, UnionLift>,
    pub debug_types: std::collections::HashSet<Vec<String>>,
    pub display_types: std::collections::HashSet<Vec<String>>,
    pub clone_types: std::collections::HashSet<Vec<String>>,
    pub union_types: std::collections::HashSet<Vec<String>>,
    pub index: Index,
    pub facts: Vec<Fact>,
}

// ============================================================================
//  CHECK ENTRYPOINT & MODULE LOADING — parse, load submodules, index, check
// ============================================================================

/// Front-to-back typechecking pipeline for a Korr source file.
/// Parses the root, lazily loads `mod foo;` files, builds the symbol index,
/// stamps LSP facts, and runs const/default/body checking.
pub(crate) fn check_source(src: &str, load: &dyn Fn(&str) -> Option<String>) -> Checked {
    let parsed = parse(src);
    if !parsed.errors.is_empty() {
        return Checked {
            program: parsed.program,
            errors: parsed.errors,
            exprs: HashMap::new(),
            place_mode: HashMap::new(),
            dropped: std::collections::HashSet::new(),
            resolved_consts: HashMap::new(),
            const_types: HashMap::new(),
            const_is_fn: std::collections::HashSet::new(),
            import_const_fns: std::collections::HashSet::new(),
            resolved_calls: HashMap::new(),
            trait_calls: HashMap::new(),
            dyn_box: std::collections::HashSet::new(),
            dyn_box_traits: HashMap::new(),
            try_coerce: std::collections::HashSet::new(),
            try_union_lift: HashMap::new(),
            err_union_wrap: HashMap::new(),
            debug_types: std::collections::HashSet::new(),
            display_types: std::collections::HashSet::new(),
            clone_types: std::collections::HashSet::new(),
            union_types: std::collections::HashSet::new(),
            index: Index {
                funcs: vec![],
                structs: vec![],
                enums: vec![],
                consts: vec![],
                traits: vec![],
                impl_traits: vec![],
                root: ModScope::new(),
            },
            facts: Vec::new(),
        };
    }
    let mut program = parsed.program;
    let mut errors = Vec::new();
    fill_mods(&mut program.items, load, &mut errors, "", &[]);
    crate::parse::renumber_items(&mut program.items);
    if !errors.is_empty() {
        return Checked {
            program,
            errors,
            exprs: HashMap::new(),
            place_mode: HashMap::new(),
            dropped: std::collections::HashSet::new(),
            resolved_consts: HashMap::new(),
            const_types: HashMap::new(),
            const_is_fn: std::collections::HashSet::new(),
            import_const_fns: std::collections::HashSet::new(),
            resolved_calls: HashMap::new(),
            trait_calls: HashMap::new(),
            dyn_box: std::collections::HashSet::new(),
            dyn_box_traits: HashMap::new(),
            try_coerce: std::collections::HashSet::new(),
            try_union_lift: HashMap::new(),
            err_union_wrap: HashMap::new(),
            debug_types: std::collections::HashSet::new(),
            display_types: std::collections::HashSet::new(),
            clone_types: std::collections::HashSet::new(),
            union_types: std::collections::HashSet::new(),
            index: Index {
                funcs: vec![],
                structs: vec![],
                enums: vec![],
                consts: vec![],
                traits: vec![],
                impl_traits: vec![],
                root: ModScope::new(),
            },
            facts: Vec::new(),
        };
    }
    let mut index = Index {
        funcs: vec![],
        structs: vec![],
        enums: vec![],
        consts: vec![],
        traits: vec![],
        impl_traits: vec![],
        root: ModScope::new(),
    };
    index_items(&program.items, &[], None, &mut index);
    // Built-in Option<T> lives in the prelude, so inject it into the index before canonicalizing.
    index.enums.push(EnumInfo {
        path: vec!["Option".into()],
        generics: vec!["T".into()],
        variants: vec![
            ("None".into(), vec![]),
            ("Some".into(), vec![Ty::Param("T".into())]),
        ],
        is_pub: true,
    });
    index.canonicalize();
    resolve_imports(&index.root, &[], &index, &mut errors);
    let mut facts = Vec::new();
    stamp_items(&program.items, "", &[], &mut index, &mut facts);
    let mut ck = Ck {
        index: &index,
        root_items: &program.items,
        errors,
        exprs: HashMap::new(),
        place_mode: HashMap::new(),
        dropped: std::collections::HashSet::new(),
        resolved_consts: HashMap::new(),
        const_types: HashMap::new(),
        const_is_fn: std::collections::HashSet::new(),
        import_const_fns: std::collections::HashSet::new(),
        checking_consts: std::collections::HashSet::new(),
        resolved_calls: HashMap::new(),
        trait_calls: HashMap::new(),
        dyn_box: std::collections::HashSet::new(),
        dyn_box_traits: HashMap::new(),
        try_coerce: std::collections::HashSet::new(),
        try_union_lift: HashMap::new(),
        err_union_wrap: HashMap::new(),
        debug_types: std::collections::HashSet::new(),
        display_types: std::collections::HashSet::new(),
        clone_types: std::collections::HashSet::new(),
        union_types: std::collections::HashSet::new(),
        scopes: vec![HashMap::new()],
        loans_r: vec![],
        loans_w: vec![],
        ret: Ty::Unit,
        generics: vec![],
        generic_bounds: vec![],
        mod_path: vec![],
        loop_depth: 0,
        unsafe_depth: 0,
        capture: None,
        file: String::new(),
        facts,
        scope_facts: vec![Vec::new()],
        last_line: 1,
        last_col: 1,
        builtins: HashMap::new(),
    };
    ck.check_consts(&program.items, &[]);
    ck.check_defaults(&program.items, &[]);
    ck.record_import_const_fns(&program.items);
    ck.check_items(&program.items, &[]);
    ck.collect_union_member_types();
    let Ck {
        errors,
        exprs,
        place_mode,
        dropped,
        resolved_consts,
        const_types,
        const_is_fn,
        import_const_fns,
        resolved_calls,
        trait_calls,
        dyn_box,
        dyn_box_traits,
        try_coerce,
        try_union_lift,
        err_union_wrap,
        debug_types,
        display_types,
        clone_types,
        union_types,
        facts,
        ..
    } = ck;
    Checked {
        program,
        errors,
        exprs,
        place_mode,
        dropped,
        resolved_consts,
        const_types,
        const_is_fn,
        import_const_fns,
        resolved_calls,
        trait_calls,
        dyn_box,
        dyn_box_traits,
        try_coerce,
        try_union_lift,
        err_union_wrap,
        debug_types,
        display_types,
        clone_types,
        union_types,
        index,
        facts,
    }
}

/// Recursively loads external `mod foo;` declarations via `load` and tags any parse errors with their file.
fn fill_mods(
    items: &mut [Item],
    load: &dyn Fn(&str) -> Option<String>,
    errors: &mut Vec<Diag>,
    file: &str,
    mod_prefix: &[String],
) {
    for item in items {
        if let Item::Mod(m) = item {
            let mut next_prefix = mod_prefix.to_vec();
            next_prefix.push(m.name.clone());
            if m.items.is_none() {
                let loaded = if !mod_prefix.is_empty() {
                    let qualified = next_prefix.join("/");
                    load(&qualified)
                        .map(|src| (qualified, src))
                        .or_else(|| load(&m.name).map(|src| (m.name.clone(), src)))
                } else {
                    load(&m.name).map(|src| (m.name.clone(), src))
                };
                match loaded {
                    Some((origin_key, src)) => {
                        let parsed = parse(&src);
                        let start = errors.len();
                        if !parsed.errors.is_empty() {
                            errors.extend(parsed.errors);
                        }
                        for err in &mut errors[start..] {
                            if err.file.is_empty() {
                                err.file = origin_key.clone();
                            }
                        }
                        let mut nested = parsed.program.items;
                        fill_mods(&mut nested, load, errors, &origin_key, &next_prefix);
                        m.origin = origin_key;
                        m.items = Some(nested);
                    }
                    None => errors.push(Diag {
                        code: "E_UNDEF",
                        line: m.span.line,
                        col: m.span.col,
                        message: format!("missing module {}", m.name),
                        fix: None,
                        file: file.to_string(),
                    }),
                }
            } else if let Some(nested) = m.items.as_mut() {
                let next = if m.origin.is_empty() {
                    file.to_string()
                } else {
                    m.origin.clone()
                };
                fill_mods(nested, load, errors, &next, &next_prefix);
            }
        }
    }
}

// ============================================================================
//  PASS 1: ITEM INDEXING — walk AST and populate the symbol index
// ============================================================================

/// Collects top-level signatures, structs, enums, consts, traits, impls, and imports.
/// No bodies are checked yet; we just want every name on the board first.
fn index_items(items: &[Item], prefix: &[String], abi: Option<&str>, index: &mut Index) {
    for item in items {
        match item {
            Item::Fn(f) => index_fn(f, prefix, abi.map(str::to_string), index),
            Item::Struct(s) => {
                let path = join(prefix, &s.name);
                let fields = s
                    .fields
                    .iter()
                    .map(|f| (f.name.clone(), ty_of(&f.ty, &s.generics)))
                    .collect();
                let id = index.structs.len();
                index.structs.push(StructInfo {
                    path: path.clone(),
                    generics: s.generics.clone(),
                    fields,
                    is_pub: s.is_pub,
                });
                let sc = scope_mut(&mut index.root, prefix);
                sc.structs.push(id);
                if s.is_pub {
                    sc.has_pub = true;
                }
            }
            Item::Enum(e) => {
                let path = join(prefix, &e.name);
                let variants = e
                    .variants
                    .iter()
                    .map(|v| {
                        (
                            v.name.clone(),
                            v.fields.iter().map(|t| ty_of(t, &e.generics)).collect(),
                        )
                    })
                    .collect();
                let id = index.enums.len();
                // Built-in Option<T> lives in the prelude, so inject it into the index before canonicalizing.
                index.enums.push(EnumInfo {
                    path: path.clone(),
                    generics: e.generics.clone(),
                    variants,
                    is_pub: e.is_pub,
                });
                let sc = scope_mut(&mut index.root, prefix);
                sc.enums.push(id);
                if e.is_pub {
                    sc.has_pub = true;
                }
            }
            Item::Const(c) => {
                let path = join(prefix, &c.name);
                let ty = c.ty.as_ref().map(|t| ty_of(t, &[])).unwrap_or(Ty::Infer);
                let id = index.consts.len();
                index.consts.push(ConstInfo {
                    path,
                    ty,
                    expr_id: c.expr.id,
                    is_pub: c.is_pub,
                    fact: u32::MAX,
                });
                let sc = scope_mut(&mut index.root, prefix);
                sc.consts.push(id);
                if c.is_pub {
                    sc.has_pub = true;
                }
            }
            Item::Static(s) => {
                let path = join(prefix, &s.name);
                let ty = s.ty.as_ref().map(|t| ty_of(t, &[])).unwrap_or(Ty::Infer);
                let id = index.consts.len();
                index.consts.push(ConstInfo {
                    path,
                    ty,
                    expr_id: s.expr.id,
                    is_pub: s.is_pub,
                    fact: u32::MAX,
                });
                let sc = scope_mut(&mut index.root, prefix);
                sc.consts.push(id);
                if s.is_pub {
                    sc.has_pub = true;
                }
            }
            Item::Trait(tr) => {
                let path = join(prefix, &tr.name);
                let fns = tr
                    .fns
                    .iter()
                    .map(|f| {
                        let mut info =
                            build_func_info(f, &path, None, Some(&Ty::Param("Self".into())));
                        info.is_trait = true;
                        info
                    })
                    .collect();
                index.traits.push(TraitInfo { path, fns });
            }
            Item::Impl(im) => {
                let ty = ty_of(&im.ty, &[]);
                let tname = ty_impl_key(&ty);
                let mut p = prefix.to_vec();
                p.push(tname);
                if let Some(trait_name) = &im.trait_name {
                    let fns = im
                        .fns
                        .iter()
                        .map(|f| {
                            let mut info = build_func_info(f, &p, None, Some(&ty));
                            info.is_trait = true;
                            info
                        })
                        .collect();
                    index.impl_traits.push(ImplTraitInfo {
                        trait_name: trait_name.clone(),
                        target_ty: ty.clone(),
                        fns,
                    });
                }
                for f in &im.fns {
                    index_fn_with_trait(f, &p, None, im.trait_name.is_some(), index);
                }
            }
            Item::Extern(ex) => {
                for f in &ex.fns {
                    index_fn(f, prefix, Some(ex.abi.clone()), index);
                }
            }
            Item::Mod(m) => {
                let mut p = prefix.to_vec();
                p.push(m.name.clone());
                {
                    let sc = scope_mut(&mut index.root, prefix);
                    if m.is_pub {
                        sc.has_pub = true;
                    }
                    let child = sc
                        .children
                        .entry(m.name.clone())
                        .or_insert_with(ModScope::new);
                    if m.is_pub {
                        child.is_pub = true;
                    }
                }
                if let Some(items) = &m.items {
                    index_items(items, &p, None, index);
                }
            }
            Item::Use(u) => {
                let path: Vec<String> = u.path.segs.iter().map(|s| s.name.clone()).collect();
                if let Some(last) = path.last() {
                    scope_mut(&mut index.root, prefix).imports.push((
                        last.clone(),
                        path,
                        u.path.span,
                    ));
                }
            }
        }
    }
}

fn build_func_info(
    f: &FnItem,
    prefix: &[String],
    abi: Option<String>,
    self_override: Option<&Ty>,
) -> FuncInfo {
    let extern_paths = extern_rust_paths(&f.name, abi.as_deref());
    let abi = abi.map(indexed_abi);
    let visible = if abi.as_deref() == Some("Rust") {
        last_path_seg(&f.name)
    } else {
        f.name.as_str()
    };
    let path = join(prefix, visible);
    let params = f
        .params
        .iter()
        .map(|p| {
            let ty = if p.is_self {
                self_override.cloned().unwrap_or_else(|| self_ty(prefix))
            } else {
                p.ty.as_ref()
                    .map(|t| ty_of(t, &f.generics))
                    .unwrap_or(Ty::Unit)
            };
            ParamInfo {
                name: p.name.clone(),
                mode: p.mode,
                ty,
                default: p.default.clone(),
                span: p.span,
                fact: u32::MAX,
            }
        })
        .collect();
    let ret = f
        .ret
        .as_ref()
        .map(|t| ty_of(t, &f.generics))
        .unwrap_or(Ty::Unit);
    FuncInfo {
        path,
        generics: f.generics.clone(),
        generic_bounds: f.generic_bounds.clone(),
        params,
        ret,
        abi,
        extern_paths,
        is_trait: false,
        test: f.test,
        is_pub: f.is_pub,
        body: f.body.clone(),
        fact: u32::MAX,
    }
}

fn index_fn(f: &FnItem, prefix: &[String], abi: Option<String>, index: &mut Index) {
    index_fn_with_trait(f, prefix, abi, false, index);
}

fn index_fn_with_trait(
    f: &FnItem,
    prefix: &[String],
    abi: Option<String>,
    is_trait: bool,
    index: &mut Index,
) {
    // `Rust\n{prefix}` indexes as abi `Rust`; calls use the last path segment or extern_paths.
    let mut info = build_func_info(f, prefix, abi, None);
    info.is_trait = is_trait;
    let id = index.funcs.len();
    index.funcs.push(info);
    let sc = scope_mut(&mut index.root, prefix);
    sc.funcs.push(id);
    if f.is_pub {
        sc.has_pub = true;
    }
}

// Maps `extern "Rust\ncrate::path"` items to all callable path spellings.
fn extern_rust_paths(name: &str, raw_abi: Option<&str>) -> Vec<Vec<String>> {
    let Some(abi) = raw_abi else {
        return vec![];
    };
    if abi != "Rust" && !abi.starts_with("Rust\n") {
        return vec![];
    }
    let segs: Vec<String> = name.split("::").map(str::to_string).collect();
    let mut paths = Vec::new();
    if segs.len() >= 2 {
        paths.push(segs.clone());
    }
    if let Some(crate_prefix) = abi.strip_prefix("Rust\n") {
        if !crate_prefix.is_empty() {
            let mut full: Vec<String> = crate_prefix.split("::").map(str::to_string).collect();
            full.extend(segs);
            if full.len() >= 2 && !paths.contains(&full) {
                paths.push(full);
            }
        }
    }
    paths
}

fn ty_impl_key(ty: &Ty) -> String {
    match ty {
        Ty::Named { path, .. } => path.last().cloned().unwrap_or_default(),
        Ty::Bool => "bool".into(),
        Ty::Byte => "byte".into(),
        Ty::Int => "int".into(),
        Ty::Long => "long".into(),
        Ty::Uint => "uint".into(),
        Ty::Ulong => "ulong".into(),
        Ty::Float => "float".into(),
        Ty::String => "String".into(),
        _ => ty.korr(),
    }
}

fn self_ty(prefix: &[String]) -> Ty {
    // prefix ends with the type name for impl methods.
    let Some(last) = prefix.last() else {
        return Ty::Unit;
    };
    match last.as_str() {
        "bool" => Ty::Bool,
        "byte" => Ty::Byte,
        "int" => Ty::Int,
        "long" => Ty::Long,
        "uint" => Ty::Uint,
        "ulong" => Ty::Ulong,
        "float" => Ty::Float,
        "String" => Ty::String,
        _ => Ty::Named {
            path: vec![last.clone()],
            args: vec![],
        },
    }
}

fn indexed_abi(abi: String) -> String {
    if abi == "Rust" || abi.starts_with("Rust\n") {
        "Rust".into()
    } else {
        abi
    }
}

fn last_path_seg(name: &str) -> &str {
    name.rsplit_once("::").map_or(name, |(_, last)| last)
}

fn join(prefix: &[String], name: &str) -> Vec<String> {
    let mut p = prefix.to_vec();
    p.push(name.to_string());
    p
}

// ============================================================================
//  IDE HOVER & STD METHOD CATALOG — quick-info strings and autocomplete lists
// ============================================================================

pub(crate) fn mode_word(mode: Mode) -> &'static str {
    match mode {
        Mode::R => "r",
        Mode::W => "w",
        Mode::Own => "own",
    }
}

pub(crate) fn fn_hover(info: &FuncInfo) -> String {
    let ps = info
        .params
        .iter()
        .map(|p| {
            if p.name == "self" {
                format!("self {}", mode_word(p.mode))
            } else {
                format!("{} {} {}", p.name, mode_word(p.mode), p.ty.korr())
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let name = info.path.last().map(String::as_str).unwrap_or("");
    format!("fn {name}({ps}) {}", info.ret.korr())
}

/// Method names exposed on built-in types; powers both autocomplete and "did you mean?" hints.
pub(crate) fn std_methods(ty: &Ty) -> Vec<&'static str> {
    match ty {
        Ty::String => vec![
            "len",
            "is_empty",
            "is_digit",
            "is_alpha",
            "trim",
            "split",
            "contains",
            "starts_with",
            "ends_with",
            "replace",
            "to_upper",
            "to_lower",
            "chars",
            "parse_int",
            "parse_float",
            "push_str",
            "lines",
            "slice",
            "index_of",
            "repeat",
            "bytes",
        ],
        Ty::Vec(_) => vec![
            "push",
            "pop",
            "len",
            "is_empty",
            "get",
            "insert",
            "remove",
            "contains",
            "sort",
            "sort_by",
            "reverse",
            "extend",
            "iter",
            "join",
            "first",
            "last",
            "clear",
            "slice",
            "dedup",
            "retain",
            "chunk",
            "as_ptr",
            "as_mut_ptr",
        ],
        Ty::Array(_, _) => vec!["len", "as_ptr", "as_mut_ptr"],
        Ty::Json => vec![
            "get", "at", "as_str", "as_int", "as_float", "as_bool", "is_null", "len", "set", "push",
        ],
        Ty::Iter(_) => vec![
            "map",
            "filter",
            "sum",
            "count",
            "collect",
            "any",
            "all",
            "enumerate",
            "zip",
            "fold",
            "rev",
        ],
        Ty::Result(_, _) => vec!["unwrap_or", "map_err", "is_ok", "is_err"],
        Ty::Named { path, .. } => match path.last().map(String::as_str) {
            Some("HashMap") => {
                vec![
                    "get",
                    "insert",
                    "remove",
                    "contains_key",
                    "len",
                    "values",
                    "keys",
                    "get_or_insert",
                ]
            }
            Some("HashSet") => vec!["insert", "remove", "contains", "len", "is_empty", "iter"],
            Some("Option") => vec!["unwrap_or", "is_some", "is_none", "ok_or"],
            Some("Handle") => vec!["join"],
            Some("Sender") => vec!["send"],
            Some("Receiver") => vec!["recv", "try_recv", "recv_timeout"],
            Some("TcpListener") => vec!["accept", "local_addr"],
            Some("TcpStream") => vec![
                "write",
                "read_line",
                "read_all",
                "peer_addr",
                "set_read_timeout",
                "set_write_timeout",
            ],
            Some("UdpSocket") => vec!["local_addr", "send_to", "recv_from"],
            Some("HttpResponse") => vec!["status", "body", "header"],
            Some("HttpRequest") => vec!["method", "path", "query", "header", "body"],
            Some("Child") => vec!["pid", "wait", "kill", "stdout_read", "stdin_write"],
            Some("Mutex") => vec!["lock_get", "lock_set", "clone"],
            Some("AtomicInt") => vec!["load", "store", "fetch_add", "clone"],
            _ => vec![],
        },
        Ty::Float => vec![
            "abs", "min", "max", "pow", "sqrt", "floor", "ceil", "round", "sin", "cos", "tan",
            "log", "exp", "clamp",
        ],
        other if other.numeric() => vec!["abs", "min", "max", "pow", "clamp"],
        _ => vec![],
    }
}

// ============================================================================
//  FACT STAMPING — emit definition facts for hover, go-to-def, and tests
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn push_fact(
    facts: &mut Vec<Fact>,
    name: &str,
    file: &str,
    span: Span,
    ty_text: &str,
    mode: Option<Mode>,
    kind: u8,
    hover: String,
    owner: &str,
    test: bool,
) -> u32 {
    if name.is_empty() {
        return u32::MAX;
    }
    let id = facts.len() as u32;
    let end_col = span.col.saturating_add(name.chars().count() as u32);
    facts.push(Fact {
        name: name.to_string(),
        file: file.to_string(),
        line: span.line,
        col: span.col,
        end_col,
        ty_text: ty_text.to_string(),
        mode,
        kind,
        hover,
        def: id,
        is_def: true,
        scope_end_line: u32::MAX,
        scope_end_col: u32::MAX,
        owner: owner.to_string(),
        test,
    });
    id
}

/// Walks the AST once after indexing to emit definition `Fact` entries for every item.
fn stamp_items(
    items: &[Item],
    file: &str,
    prefix: &[String],
    index: &mut Index,
    facts: &mut Vec<Fact>,
) {
    for item in items {
        match item {
            Item::Fn(f) => stamp_fn(f, file, prefix, None, index, facts),
            Item::Struct(s) => {
                let path = join(prefix, &s.name);
                let owner = path.join("::");
                let hover = format!("struct {}", s.name);
                push_fact(
                    facts,
                    &s.name,
                    file,
                    s.name_span,
                    &s.name,
                    None,
                    F_STRUCT,
                    hover,
                    &owner,
                    false,
                );
                if let Some(info) = index.structs.iter().find(|st| st.path == path) {
                    let fields: Vec<(String, String)> = info
                        .fields
                        .iter()
                        .map(|(n, ty)| (n.clone(), ty.korr()))
                        .collect();
                    for (field, fty) in fields {
                        let fspan = s
                            .fields
                            .iter()
                            .find(|f| f.name == field)
                            .map(|f| f.span)
                            .unwrap_or(s.name_span);
                        push_fact(
                            facts,
                            &field,
                            file,
                            fspan,
                            &fty,
                            None,
                            F_FIELD,
                            format!("{field}: {fty}"),
                            &owner,
                            false,
                        );
                    }
                }
            }
            Item::Enum(e) => {
                let path = join(prefix, &e.name);
                let owner = path.join("::");
                push_fact(
                    facts,
                    &e.name,
                    file,
                    e.name_span,
                    &e.name,
                    None,
                    F_ENUM,
                    format!("enum {}", e.name),
                    &owner,
                    false,
                );
                if let Some(info) = index.enums.iter().find(|en| en.path == path) {
                    let variants: Vec<(String, String)> = info
                        .variants
                        .iter()
                        .map(|(n, tys)| {
                            let shown = if tys.is_empty() {
                                n.clone()
                            } else {
                                let inner = tys.iter().map(Ty::korr).collect::<Vec<_>>().join(", ");
                                format!("{n}({inner})")
                            };
                            (n.clone(), shown)
                        })
                        .collect();
                    for (name, shown) in variants {
                        let vspan = e
                            .variants
                            .iter()
                            .find(|v| v.name == name)
                            .map(|v| v.span)
                            .unwrap_or(e.name_span);
                        push_fact(
                            facts, &name, file, vspan, &e.name, None, F_VARIANT, shown, &owner,
                            false,
                        );
                    }
                }
            }
            Item::Const(c) => {
                let path = join(prefix, &c.name);
                if let Some(pos) = index.consts.iter().position(|ci| ci.path == path) {
                    let ty_text = index.consts[pos].ty.korr();
                    let owner = path.join("::");
                    let id = push_fact(
                        facts,
                        &c.name,
                        file,
                        c.name_span,
                        &ty_text,
                        None,
                        F_CONST,
                        format!("const {}: {ty_text}", c.name),
                        &owner,
                        false,
                    );
                    index.consts[pos].fact = id;
                }
            }
            Item::Static(s) => {
                let path = join(prefix, &s.name);
                if let Some(pos) = index.consts.iter().position(|ci| ci.path == path) {
                    let ty_text = index.consts[pos].ty.korr();
                    let owner = path.join("::");
                    let id = push_fact(
                        facts,
                        &s.name,
                        file,
                        s.name_span,
                        &ty_text,
                        None,
                        F_CONST,
                        format!("static {}: {ty_text}", s.name),
                        &owner,
                        false,
                    );
                    index.consts[pos].fact = id;
                }
            }
            Item::Trait(tr) => {
                let path = join(prefix, &tr.name);
                let owner = path.join("::");
                push_fact(
                    facts,
                    &tr.name,
                    file,
                    tr.name_span,
                    &tr.name,
                    None,
                    F_TRAIT,
                    format!("trait {}", tr.name),
                    &owner,
                    false,
                );
            }
            Item::Impl(im) => {
                let tname = ty_impl_key(&ty_of(&im.ty, &[]));
                let mut next = prefix.to_vec();
                next.push(tname);
                for f in &im.fns {
                    stamp_fn(f, file, &next, None, index, facts);
                }
            }
            Item::Extern(ex) => {
                for f in &ex.fns {
                    stamp_fn(f, file, prefix, Some(ex.abi.as_str()), index, facts);
                }
            }
            Item::Mod(m) => {
                push_fact(
                    facts,
                    &m.name,
                    file,
                    m.name_span,
                    "module",
                    None,
                    F_MODULE,
                    format!("mod {}", m.name),
                    "",
                    false,
                );
                let next_file = if m.origin.is_empty() {
                    file.to_string()
                } else {
                    m.origin.clone()
                };
                let mut next = prefix.to_vec();
                next.push(m.name.clone());
                if let Some(nested) = &m.items {
                    stamp_items(nested, &next_file, &next, index, facts);
                }
            }
            Item::Use(_) => {}
        }
    }
}

fn stamp_fn(
    f: &FnItem,
    file: &str,
    prefix: &[String],
    abi: Option<&str>,
    index: &mut Index,
    facts: &mut Vec<Fact>,
) {
    let abi = abi.map(|s| indexed_abi(s.to_string()));
    let visible = if abi.as_deref() == Some("Rust") {
        last_path_seg(&f.name)
    } else {
        f.name.as_str()
    };
    let path = join(prefix, visible);
    let Some(pos) = index.funcs.iter().position(|func| func.path == path) else {
        return;
    };
    let hover = fn_hover(&index.funcs[pos]);
    let owner = path.join("::");
    let test = index.funcs[pos].test;
    let id = push_fact(
        facts,
        visible,
        file,
        f.name_span,
        &hover,
        None,
        F_FUNC,
        hover.clone(),
        &owner,
        test,
    );
    index.funcs[pos].fact = id;
    let params: Vec<(String, Span, Ty, Mode)> = index.funcs[pos]
        .params
        .iter()
        .map(|p| (p.name.clone(), p.span, p.ty.clone(), p.mode))
        .collect();
    for (i, (name, span, ty, mode)) in params.into_iter().enumerate() {
        let show = if name == "self" {
            format!("self {}", mode_word(mode))
        } else {
            format!("{name}: {} {}", mode_word(mode), ty.korr())
        };
        let pid = push_fact(
            facts,
            &name,
            file,
            span,
            &ty.korr(),
            Some(mode),
            F_PARAM,
            show,
            &owner,
            false,
        );
        index.funcs[pos].params[i].fact = pid;
    }
}

pub(crate) fn builtin_hover(name: &str) -> &'static str {
    match name {
        "print" | "println" | "eprintln" => "fn(values...) ",
        "assert" => "fn assert(cond r bool)",
        "assert_eq" => "fn assert_eq(left r T, right r T)",
        "arg" => "fn arg(i r int) String",
        "args" => "fn args() Vec<String>",
        "env" => "fn env(key r String) String",
        "read_string" => "fn read_string(path r String) String!Error",
        "write_string" => "fn write_string(path r String, text r String) String!Error",
        "read_bytes" => "fn read_bytes(path r String) Vec<byte>!Error",
        "write_bytes" => "fn write_bytes(path r String, bytes r Vec<byte>) String!Error",
        "read_line" => "fn read_line() String",
        "exists" => "fn exists(path r String) bool",
        "list_dir" => "fn list_dir(path r String) Vec<String>!Error",
        "mkdir" => "fn mkdir(path r String) String!Error",
        "remove_file" => "fn remove_file(path r String) String!Error",
        "cwd" => "fn cwd() String",
        "time_ms" => "fn time_ms() int",
        "sleep_ms" => "fn sleep_ms(ms r int)",
        "exec" => "fn exec(cmd r String, args r Vec<String>) String!Error",
        "to_string" => "fn to_string(value) String",
        "words" => "fn words(text r String) Vec<String>",
        "keys" => "fn keys(map) Vec<String>",
        "bit_and" => "fn bit_and(a r int, b r int) int",
        "bit_or" => "fn bit_or(a r int, b r int) int",
        "bit_not" => "fn bit_not(a r int) int",
        "json_parse" => "fn json_parse(text r String) Json!Error",
        "json_stringify" => "fn json_stringify(value r Json) String",
        "spawn" => "fn spawn(f fn() ) Handle",
        "channel" => "fn channel() (Sender<T>, Receiver<T>)",
        "cpu_count" => "fn cpu_count() int",
        "par_map" => "fn par_map(xs r Vec<T>, f fn(T) U) Vec<U>",
        "tcp_listen" => "fn tcp_listen(addr r String) TcpListener!Error",
        "tcp_connect" => "fn tcp_connect(addr r String) TcpStream!Error",
        "udp_bind" => "fn udp_bind(addr r String) UdpSocket!Error",
        "walk_dir" => "fn walk_dir(path r String) Vec<String>!Error",
        "temp_dir" => "fn temp_dir() String",
        "is_dir" => "fn is_dir(path r String) bool",
        "is_file" => "fn is_file(path r String) bool",
        "remove_dir_all" => "fn remove_dir_all(path r String) int!Error",
        "stdin_read_all" => "fn stdin_read_all() String!Error",
        "env_vars" => "fn env_vars() HashMap<String, String>",
        "http_get" => "fn http_get(url r String) String!Error",
        "http_post" => "fn http_post(url r String, body r String) String!Error",
        "http_request" => "fn http_request(method r String, url r String, body r String, headers r HashMap<String, String>) HttpResponse!Error",
        "path_join" => "fn path_join(a r String, b r String) String",
        "path_parent" => "fn path_parent(p r String) String",
        "path_basename" => "fn path_basename(p r String) String",
        "path_ext" => "fn path_ext(p r String) String",
        "copy_file" => "fn copy_file(src r String, dst r String) int!Error",
        "rename_file" => "fn rename_file(src r String, dst r String) int!Error",
        "env_set" => "fn env_set(k r String, v r String)",
        "sha256" => "fn sha256(s r String) String",
        "hex_encode" => "fn hex_encode(bs r Vec<byte>) String",
        "base64_encode" => "fn base64_encode(s r String) String",
        "base64_decode" => "fn base64_decode(s r String) String!Error",
        "rand_int" => "fn rand_int(min r int, max r int) int",
        "now_iso" => "fn now_iso() String",
        "glob_match" => "fn glob_match(pat r String, text r String) bool",
        "regex_find" => "fn regex_find(pat r String, text r String) Option<String>",
        "spawn_process" => "fn spawn_process(cmd r String, args r Vec<String>) Child!Error",
        "http_serve" => "fn http_serve(addr r String, handler fn(HttpRequest) HttpResponse) int!Error",
        "flag_str" => "fn flag_str(name r String, default r String) String",
        "flag_int" => "fn flag_int(name r String, default r int) int",
        "flag_bool" => "fn flag_bool(name r String) bool",
        "log_info" => "fn log_info(msg r String)",
        "log_warn" => "fn log_warn(msg r String)",
        "log_err" => "fn log_err(msg r String)",
        "method" => "method() String",
        "path" => "path() String",
        "query" => "query() String",
        "pid" => "pid() int",
        "wait" => "wait() int!Error",
        "kill" => "kill() int!Error",
        "stdout_read" => "stdout_read() String!Error",
        "stdin_write" => "stdin_write(s r String) int!Error",
        "lock_get" => "lock_get() T",
        "lock_set" => "lock_set(v own T)",
        "load" => "load() int",
        "store" => "store(v r int)",
        "fetch_add" => "fetch_add(n r int) int",
        "status" => "status() int",
        "body" => "body() String",
        "header" => "header(k r String) Option<String>",
        "try_recv" => "try_recv() Option<T>",
        "recv_timeout" => "recv_timeout(ms r int) Option<T>",
        "accept" => "accept() TcpStream!Error",
        "local_addr" => "local_addr() String!Error",
        "write" => "write(data r String) int!Error",
        "read_all" => "read_all() String!Error",
        "peer_addr" => "peer_addr() String!Error",
        "set_read_timeout" => "set_read_timeout(ms r int) int!Error",
        "set_write_timeout" => "set_write_timeout(ms r int) int!Error",
        "send_to" => "send_to(data r String, addr r String) int!Error",
        "recv_from" => "recv_from() (String, String)!Error",
        "dedup" => "dedup()",
        "retain" => "retain(pred)",
        "chunk" => "chunk(size r int) Vec<Vec<T>>",
        "get_or_insert" => "get_or_insert(key own K, default own V) V",
        "exit" => "fn exit(code r int)",
        "len" => "len() int",
        "push" => "push(value)",
        "pop" => "pop() Option<T>",
        "get" => "get(key) Option<T>",
        "insert" => "insert(key, value)",
        "remove" => "remove(key)",
        "contains" => "contains(value) bool",
        "contains_key" => "contains_key(key) bool",
        "iter" => "iter() Iter<T>",
        "unwrap_or" => "unwrap_or(default) T",
        "is_some" => "is_some() bool",
        "is_none" => "is_none() bool",
        "ok_or" => "ok_or(err) T!E",
        "map_err" => "map_err(f) T!F",
        _ => "",
    }
}

// ============================================================================
//  MODULE SCOPES & IMPORT RESOLUTION — path lookup, visibility, AST-to-Ty
// ============================================================================

fn scope_mut<'a>(root: &'a mut ModScope, prefix: &[String]) -> &'a mut ModScope {
    let mut cur = root;
    for name in prefix {
        cur = cur
            .children
            .entry(name.clone())
            .or_insert_with(ModScope::new);
    }
    cur
}

fn scope_ref<'a>(root: &'a ModScope, prefix: &[String]) -> Option<&'a ModScope> {
    let mut cur = root;
    for name in prefix {
        cur = cur.children.get(name)?;
    }
    Some(cur)
}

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
            if args.is_empty() && generics.iter().any(|g| g == name) {
                return Ty::Param(name.to_string());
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

/// Checks that every `use` import resolves and doesn't punch through module privacy.
fn resolve_imports(scope: &ModScope, mod_path: &[String], index: &Index, errors: &mut Vec<Diag>) {
    for (alias, path, span) in &scope.imports {
        match lookup_any(index, &index.root, mod_path, path) {
            None => errors.push(Diag {
                code: "E_UNDEF",
                line: span.line,
                col: span.col,
                message: format!("undefined import {alias}"),
                fix: None,
                file: String::new(),
            }),
            Some(Found::Private(what)) => errors.push(Diag {
                code: "E_MODE",
                line: span.line,
                col: span.col,
                message: format!("{what} is private"),
                fix: Some("pub".into()),
                file: String::new(),
            }),
            Some(_) => {}
        }
    }
    for (name, child) in &scope.children {
        let mut next = mod_path.to_vec();
        next.push(name.clone());
        resolve_imports(child, &next, index, errors);
    }
}

enum Found {
    Fn(usize),
    Struct(usize),
    Enum(usize),
    Const(usize),
    Private(String),
}

/// Resolves a path from `mod_path`, walking up enclosing modules until found or out of scope.
fn lookup_any(
    index: &Index,
    scope: &ModScope,
    mod_path: &[String],
    path: &[String],
) -> Option<Found> {
    if path.is_empty() {
        return None;
    }
    if path.len() == 1 {
        let name = &path[0];
        let here = scope_ref(scope, mod_path).unwrap_or(scope);
        for (alias, full, _) in &here.imports {
            if alias == name {
                return lookup_any(index, scope, mod_path, full);
            }
        }
        if let Some(id) = here
            .funcs
            .iter()
            .copied()
            .find(|id| index.funcs[*id].path.last().map(String::as_str) == Some(name.as_str()))
        {
            return Some(Found::Fn(id));
        }
        if let Some(id) =
            here.structs.iter().copied().find(|id| {
                index.structs[*id].path.last().map(String::as_str) == Some(name.as_str())
            })
        {
            return Some(Found::Struct(id));
        }
        if let Some(id) = here
            .enums
            .iter()
            .copied()
            .find(|id| index.enums[*id].path.last().map(String::as_str) == Some(name.as_str()))
        {
            return Some(Found::Enum(id));
        }
        if let Some(id) = here
            .consts
            .iter()
            .copied()
            .find(|id| index.consts[*id].path.last().map(String::as_str) == Some(name.as_str()))
        {
            return Some(Found::Const(id));
        }
        if !mod_path.is_empty() {
            return lookup_any(index, scope, &mod_path[..mod_path.len() - 1], path);
        }
        return None;
    }
    let here = scope_ref(scope, mod_path).unwrap_or(scope);
    if let Some(child) = here.children.get(&path[0]) {
        return lookup_in_child(index, child, &path[1..], path);
    }
    if let Some(id) = here.funcs.iter().copied().find(|id| {
        index.funcs[*id].abi.as_deref() == Some("Rust")
            && index.funcs[*id].extern_paths.iter().any(|ep| ep == path)
    }) {
        return Some(Found::Fn(id));
    }
    if !mod_path.is_empty() {
        return lookup_any(index, scope, &mod_path[..mod_path.len() - 1], path);
    }
    None
}

fn lookup_in_child(
    index: &Index,
    scope: &ModScope,
    path: &[String],
    full_path: &[String],
) -> Option<Found> {
    if path.len() == 1 {
        let name = &path[0];
        if let Some(id) = scope
            .funcs
            .iter()
            .copied()
            .find(|id| index.funcs[*id].path.last().map(String::as_str) == Some(name))
        {
            if scope.has_pub && !index.funcs[id].is_pub {
                return Some(Found::Private(full_path.join("::")));
            }
            return Some(Found::Fn(id));
        }
        if let Some(id) = scope
            .structs
            .iter()
            .copied()
            .find(|id| index.structs[*id].path.last().map(String::as_str) == Some(name))
        {
            if scope.has_pub && !index.structs[id].is_pub {
                return Some(Found::Private(full_path.join("::")));
            }
            return Some(Found::Struct(id));
        }
        if let Some(id) = scope
            .enums
            .iter()
            .copied()
            .find(|id| index.enums[*id].path.last().map(String::as_str) == Some(name))
        {
            if scope.has_pub && !index.enums[id].is_pub {
                return Some(Found::Private(full_path.join("::")));
            }
            return Some(Found::Enum(id));
        }
        if let Some(id) = scope
            .consts
            .iter()
            .copied()
            .find(|id| index.consts[*id].path.last().map(String::as_str) == Some(name))
        {
            if scope.has_pub && !index.consts[id].is_pub {
                return Some(Found::Private(full_path.join("::")));
            }
            return Some(Found::Const(id));
        }
        return None;
    }
    if let Some(child) = scope.children.get(&path[0]) {
        if scope.has_pub && !child.is_pub {
            return Some(Found::Private(full_path.join("::")));
        }
        return lookup_in_child(index, child, &path[1..], full_path);
    }
    if let Some(id) = scope.funcs.iter().copied().find(|id| {
        index.funcs[*id].abi.as_deref() == Some("Rust")
            && index.funcs[*id].extern_paths.iter().any(|ep| ep == path)
    }) {
        if scope.has_pub && !index.funcs[id].is_pub {
            return Some(Found::Private(full_path.join("::")));
        }
        return Some(Found::Fn(id));
    }
    None
}

// ============================================================================
//  INDEX CANONICALIZATION, COPY & RECURSION — structural type properties
// ============================================================================

impl Index {
    /// Expands single-segment type paths to their full module-qualified paths so
    /// cross-module type comparisons don't trip on `Foo` vs `bar::Foo`.
    pub fn canonicalize(&mut self) {
        let structs: Vec<Vec<String>> = self.structs.iter().map(|s| s.path.clone()).collect();
        let enums: Vec<Vec<String>> = self.enums.iter().map(|e| e.path.clone()).collect();
        let canon = |path: Vec<String>| -> Vec<String> {
            if path.len() == 1 {
                if let Some(p) = structs.iter().find(|p| p.last() == path.last()) {
                    return p.clone();
                }
                if let Some(p) = enums.iter().find(|p| p.last() == path.last()) {
                    return p.clone();
                }
            }
            path
        };
        let fix = |ty: Ty| fix_ty(ty, &canon);
        for f in &mut self.funcs {
            for p in &mut f.params {
                p.ty = fix(p.ty.clone());
            }
            f.ret = fix(f.ret.clone());
        }
        for s in &mut self.structs {
            for field in &mut s.fields {
                field.1 = fix(field.1.clone());
            }
        }
        for e in &mut self.enums {
            for var in &mut e.variants {
                for t in &mut var.1 {
                    *t = fix(t.clone());
                }
            }
        }
        for tr in &mut self.traits {
            for f in &mut tr.fns {
                for p in &mut f.params {
                    p.ty = fix(p.ty.clone());
                }
                f.ret = fix(f.ret.clone());
            }
        }
        for im in &mut self.impl_traits {
            im.target_ty = fix(im.target_ty.clone());
            for f in &mut im.fns {
                for p in &mut f.params {
                    p.ty = fix(p.ty.clone());
                }
                f.ret = fix(f.ret.clone());
            }
        }
    }

    pub fn scope_has_pub(&self, prefix: &[String]) -> bool {
        scope_ref(&self.root, prefix).is_some_and(|sc| sc.has_pub)
    }

    pub fn has_trait_impl(&self, trait_name: &str, path: &[String]) -> bool {
        self.impl_traits.iter().any(|im| {
            im.trait_name == trait_name
                && matches!(
                    &im.target_ty,
                    Ty::Named { path: tp, .. }
                        if tp == path || (tp.len() == 1 && tp.last() == path.last())
                )
        })
    }

    pub fn has_drop(&self, path: &[String]) -> bool {
        self.has_trait_impl("Drop", path)
    }

    pub fn has_display(&self, path: &[String]) -> bool {
        !self
            .traits
            .iter()
            .any(|t| t.path.last().map(String::as_str) == Some("Display"))
            && self.has_trait_impl("Display", path)
    }

    /// Structural Copy check: primitives are Copy; structs/enums are Copy iff all fields/payloads are.
    /// `seen` breaks cycles on recursive types (which are never Copy anyway).
    pub fn is_copy(&self, ty: &Ty) -> bool {
        self.is_copy_seen(ty, &mut Vec::new())
    }

    fn is_copy_seen(&self, ty: &Ty, seen: &mut Vec<Vec<String>>) -> bool {
        match ty {
            Ty::Unit
            | Ty::Never
            | Ty::Bool
            | Ty::Byte
            | Ty::Int
            | Ty::Long
            | Ty::Uint
            | Ty::Ulong
            | Ty::Float
            | Ty::Ptr { .. } => true,
            Ty::String
            | Ty::Json
            | Ty::Vec(_)
            | Ty::Param(_)
            | Ty::Iter(_)
            | Ty::Closure { .. }
            | Ty::Fn { .. }
            | Ty::Dyn(_)
            | Ty::Infer => false,
            Ty::Result(a, b) => self.is_copy_seen(a, seen) && self.is_copy_seen(b, seen),
            Ty::Union(ms) => ms.iter().all(|t| self.is_copy_seen(t, seen)),
            Ty::Tuple(xs) => xs.iter().all(|t| self.is_copy_seen(t, seen)),
            Ty::Array(t, _) => self.is_copy_seen(t, seen),
            Ty::Named { path, args } => {
                if self.has_drop(path) {
                    return false;
                }
                if seen.iter().any(|p| p == path || p.last() == path.last()) {
                    return false;
                }
                seen.push(path.clone());
                let res = if let Some(s) = self
                    .structs
                    .iter()
                    .find(|s| &s.path == path || s.path.last() == path.last())
                {
                    let map = subst_map(&s.generics, args);
                    s.fields
                        .iter()
                        .all(|(_, t)| self.is_copy_seen(&apply(t, &map), seen))
                } else if let Some(e) = self
                    .enums
                    .iter()
                    .find(|e| &e.path == path || e.path.last() == path.last())
                {
                    let map = subst_map(&e.generics, args);
                    e.variants
                        .iter()
                        .all(|(_, fs)| fs.iter().all(|t| self.is_copy_seen(&apply(t, &map), seen)))
                } else {
                    false
                };
                seen.pop();
                res
            }
        }
    }
}

// Sanity cap so a mutually recursive type blows the depth check instead of the Rust stack.
const MAX_TYPE_DEPTH: u32 = 256;

/// Rejects infinite-size value structs (direct or mutual recursion without indirection).
fn struct_is_recursive(index: &Index, info: &StructInfo) -> bool {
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
            if let Some(info) = index
                .structs
                .iter()
                .find(|s| &s.path == path || s.path.last() == path.last())
            {
                if structs
                    .iter()
                    .any(|p| p == &info.path || p.last() == info.path.last())
                {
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
            } else if let Some(info) = index
                .enums
                .iter()
                .find(|e| &e.path == path || e.path.last() == path.last())
            {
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

fn fix_ty(ty: Ty, canon: &dyn Fn(Vec<String>) -> Vec<String>) -> Ty {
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

fn subst_map(params: &[String], args: &[Ty]) -> HashMap<String, Ty> {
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

// ============================================================================
//  CHECKER STATE & FUZZY SUGGESTIONS — Ck context, locals, and "did you mean?"
// ============================================================================

/// How an expression's value is being used — drives move vs. r/w borrow checking.
/// `Read` is for scalars/conditions; `R`, `W`, and `Own` correspond to Korr parameter modes.
#[derive(Clone, Copy)]
enum Need {
    Read,
    R,
    W,
    Own,
}

struct Local {
    ty: Ty,
    mode: Mode,
    mutbl: bool,
    moved: bool,
    is_const: bool,
    const_ref: Option<ConstRef>,
    fact: u32,
}

/// Mutable typechecker state: symbol scopes, active r/w loans, diagnostics, and LSP facts.
struct Ck<'a> {
    index: &'a Index,
    root_items: &'a [Item],
    errors: Vec<Diag>,
    exprs: HashMap<u32, Ty>,
    place_mode: HashMap<u32, Mode>,
    dropped: std::collections::HashSet<u32>,
    resolved_consts: HashMap<u32, ConstRef>,
    const_types: HashMap<Vec<String>, Ty>,
    const_is_fn: std::collections::HashSet<u32>,
    import_const_fns: std::collections::HashSet<Vec<String>>,
    checking_consts: std::collections::HashSet<Vec<String>>,
    resolved_calls: HashMap<u32, Vec<Expr>>,
    trait_calls: HashMap<u32, FuncInfo>,
    dyn_box: std::collections::HashSet<u32>,
    dyn_box_traits: HashMap<u32, String>,
    try_coerce: std::collections::HashSet<u32>,
    try_union_lift: HashMap<u32, UnionLift>,
    err_union_wrap: HashMap<u32, UnionLift>,
    debug_types: std::collections::HashSet<Vec<String>>,
    display_types: std::collections::HashSet<Vec<String>>,
    clone_types: std::collections::HashSet<Vec<String>>,
    union_types: std::collections::HashSet<Vec<String>>,
    scopes: Vec<HashMap<String, Local>>,
    loans_r: Vec<String>,
    loans_w: Vec<String>,
    ret: Ty,
    generics: Vec<String>,
    generic_bounds: Vec<(String, Vec<String>)>,
    mod_path: Vec<String>,
    loop_depth: u32,
    unsafe_depth: usize,
    capture: Option<Need>,
    file: String,
    facts: Vec<Fact>,
    scope_facts: Vec<Vec<u32>>,
    last_line: u32,
    last_col: u32,
    builtins: HashMap<String, u32>,
}

fn nearest(scopes: &[HashMap<String, Local>], name: &str) -> Option<String> {
    nearest_in(
        scopes.iter().flat_map(|s| s.keys().map(String::as_str)),
        name,
    )
}

// Only suggest a typo fix if there's an unambiguous winner within edit distance 2;
// guessing wrong is more annoying than saying nothing.
fn nearest_in<'a>(candidates: impl IntoIterator<Item = &'a str>, name: &str) -> Option<String> {
    let mut found: Vec<(u32, &'a str)> = Vec::new();
    for key in candidates {
        let d = edit_distance(name, key);
        if d > 0 && d <= 2 {
            found.push((d, key));
        }
    }
    found.sort_by_key(|p| p.0);
    found.dedup_by_key(|p| p.1);
    let best = found.first()?.0;
    let winners: Vec<&str> = found.iter().filter(|p| p.0 == best).map(|p| p.1).collect();
    if winners.len() == 1 {
        Some(winners[0].to_string())
    } else {
        None
    }
}

fn edit_distance(a: &str, b: &str) -> u32 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > 2 {
        return 3;
    }
    let mut prev: Vec<u32> = (0..=b.len() as u32).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i as u32 + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            let v = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
            cur.push(v);
        }
        prev = cur;
    }
    prev[b.len()]
}

fn const_int(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr,
        } => const_int(expr).map(|n| -n),
        _ => None,
    }
}

pub(crate) fn is_const_primitive(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Bool | Ty::Byte | Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong | Ty::Float
    )
}

fn mark_ty_set(index: &Index, ty: &Ty, set: &mut std::collections::HashSet<Vec<String>>) {
    match ty {
        Ty::Named { path, args } => {
            let canon_path = index
                .structs
                .iter()
                .map(|s| &s.path)
                .chain(index.enums.iter().map(|e| &e.path))
                .find(|p| *p == path || p.last() == path.last())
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
//  CONSTANTS, DEFAULTS & TOP-LEVEL ITEMS — pre-passes, traits, and functions
// ============================================================================

impl Ck<'_> {
    // True when an expression can emit as a Rust `const` rather than a `const fn`.
    fn is_rust_const_expr(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) => true,
            ExprKind::Unary { expr, .. } | ExprKind::Cast { expr, .. } => {
                self.is_rust_const_expr(expr)
            }
            ExprKind::Binary { left, right, .. } => {
                self.is_rust_const_expr(left) && self.is_rust_const_expr(right)
            }
            ExprKind::Path(_) => self.resolved_consts.get(&e.id).is_some_and(|c| !c.is_fn),
            _ => false,
        }
    }

    fn find_const_item<'a>(
        items: &'a [Item],
        prefix: &[String],
        target: &[String],
    ) -> Option<(&'a str, Option<&'a Type>, &'a Expr, Span, bool)> {
        for item in items {
            match item {
                Item::Const(c) => {
                    if join(prefix, &c.name) == target {
                        return Some((&c.name, c.ty.as_ref(), &c.expr, c.span, false));
                    }
                }
                Item::Static(s) => {
                    if join(prefix, &s.name) == target {
                        return Some((&s.name, s.ty.as_ref(), &s.expr, s.span, true));
                    }
                }
                Item::Mod(m) => {
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if target.starts_with(&p) {
                        if let Some(nested) = &m.items {
                            if let Some(found) = Self::find_const_item(nested, &p, target) {
                                return Some(found);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// On-demand constant evaluation/checking with cycle detection.
    fn ensure_const_checked(&mut self, path: &[String]) -> Ty {
        if let Some(ty) = self.const_types.get(path) {
            return ty.clone();
        }
        let path_vec = path.to_vec();
        let Some((name, cty, cexpr, cspan, is_static)) =
            Self::find_const_item(self.root_items, &[], &path_vec)
        else {
            return Ty::Unit;
        };
        if !self.checking_consts.insert(path_vec.clone()) {
            self.err(cspan, "E_TYPE", format!("cyclic constant {name}"));
            return Ty::Unit;
        }
        let saved_mod = self.mod_path.clone();
        let saved_gen = self.generics.clone();
        self.mod_path = path[..path.len().saturating_sub(1)].to_vec();
        self.generics = vec![];
        let want = cty.map(|t| ty_of(t, &[]));
        if let Some(w) = &want {
            self.validate_ty(w, cspan);
        }
        let got = self.check_expr(cexpr, want.as_ref(), Need::Own);
        if let Some(w) = &want {
            self.unify(
                w,
                &got,
                cexpr.span,
                if is_static { "static" } else { "const" },
            );
        }
        let final_ty = want.unwrap_or(got);
        let is_fn =
            !is_static && !(is_const_primitive(&final_ty) && self.is_rust_const_expr(cexpr));
        if is_fn {
            self.const_is_fn.insert(cexpr.id);
        }
        self.const_types.insert(path_vec.clone(), final_ty.clone());
        self.checking_consts.remove(&path_vec);
        if let Some(info) = self.index.consts.iter().find(|ci| ci.path == path_vec) {
            if info.fact != u32::MAX && (info.fact as usize) < self.facts.len() {
                let ty_text = final_ty.korr();
                let kw = if is_static { "static" } else { "const" };
                self.facts[info.fact as usize].ty_text = ty_text.clone();
                self.facts[info.fact as usize].hover = format!("{kw} {name}: {ty_text}");
            }
        }
        self.mod_path = saved_mod;
        self.generics = saved_gen;
        final_ty
    }

    fn check_consts(&mut self, items: &[Item], prefix: &[String]) {
        for item in items {
            match item {
                Item::Const(c) => {
                    let path = join(prefix, &c.name);
                    self.ensure_const_checked(&path);
                }
                Item::Static(s) => {
                    let path = join(prefix, &s.name);
                    self.ensure_const_checked(&path);
                }
                Item::Mod(m) => {
                    let saved = self.file.clone();
                    if !m.origin.is_empty() {
                        self.file = m.origin.clone();
                    }
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if let Some(nested) = &m.items {
                        self.check_consts(nested, &p);
                    }
                    self.file = saved;
                }
                _ => {}
            }
        }
    }

    fn check_defaults(&mut self, items: &[Item], prefix: &[String]) {
        for item in items {
            match item {
                Item::Fn(f) => self.check_fn_defaults(f, prefix),
                Item::Impl(im) => {
                    let ty = ty_of(&im.ty, &[]);
                    let tname = ty_impl_key(&ty);
                    let mut p = prefix.to_vec();
                    p.push(tname);
                    for f in &im.fns {
                        self.check_fn_defaults(f, &p);
                    }
                }
                Item::Mod(m) => {
                    let saved = self.file.clone();
                    if !m.origin.is_empty() {
                        self.file = m.origin.clone();
                    }
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if let Some(nested) = &m.items {
                        self.check_defaults(nested, &p);
                    }
                    self.file = saved;
                }
                _ => {}
            }
        }
    }

    fn check_fn_defaults(&mut self, f: &FnItem, prefix: &[String]) {
        let path = join(prefix, &f.name);
        let Some(info) = self.index.funcs.iter().find(|fn_| fn_.path == path) else {
            return;
        };
        let generics = info.generics.clone();
        let generic_bounds = info.generic_bounds.clone();
        let params = info.params.clone();
        self.generics = generics;
        self.generic_bounds = generic_bounds;
        self.mod_path = prefix.to_vec();
        self.scopes = vec![HashMap::new()];
        self.loans_r.clear();
        self.loans_w.clear();
        for (p_ast, p_info) in f.params.iter().zip(params.iter()) {
            if let Some(def) = &p_ast.default {
                if p_info.mode == Mode::W {
                    self.err(
                        p_ast.span,
                        "E_MODE",
                        "mutable borrow parameter cannot have a default value".into(),
                    );
                }
                let got = self.check_expr(def, Some(&p_info.ty), Need::Own);
                self.unify(&p_info.ty, &got, def.span, "default argument");
            }
        }
    }

    fn record_import_const_fns(&mut self, items: &[Item]) {
        for item in items {
            match item {
                Item::Use(u) => {
                    let path: Vec<String> = u.path.segs.iter().map(|s| s.name.clone()).collect();
                    if let Some(Found::Const(id)) =
                        lookup_any(self.index, &self.index.root, &[], &path)
                    {
                        let eid = self.index.consts[id].expr_id;
                        if self.const_is_fn.contains(&eid) {
                            self.import_const_fns.insert(path);
                        }
                    }
                }
                Item::Mod(m) => {
                    if let Some(nested) = &m.items {
                        self.record_import_const_fns(nested);
                    }
                }
                _ => {}
            }
        }
    }

    fn check_items(&mut self, items: &[Item], prefix: &[String]) {
        for item in items {
            match item {
                Item::Fn(f) => self.check_fn(f, prefix),
                Item::Impl(im) => {
                    if let Some(trait_name) = &im.trait_name {
                        self.check_impl_trait(trait_name, im, prefix);
                    }
                    let ty = ty_of(&im.ty, &[]);
                    let tname = ty_impl_key(&ty);
                    let mut p = prefix.to_vec();
                    p.push(tname);
                    for f in &im.fns {
                        self.check_fn(f, &p);
                    }
                }
                Item::Trait(_) => {}
                Item::Mod(m) => {
                    let saved = self.file.clone();
                    if !m.origin.is_empty() {
                        self.file = m.origin.clone();
                    }
                    let mut p = prefix.to_vec();
                    p.push(m.name.clone());
                    if let Some(items) = &m.items {
                        self.check_items(items, &p);
                    }
                    self.file = saved;
                }
                Item::Struct(s) => self.check_struct_finite(s, prefix),
                Item::Const(_)
                | Item::Static(_)
                | Item::Extern(_)
                | Item::Enum(_)
                | Item::Use(_) => {}
            }
        }
    }

    /// Verifies that an `impl Trait for Type` block matches every signature and mode in the trait.
    fn check_impl_trait(&mut self, trait_name: &str, im: &ImplItem, prefix: &[String]) {
        let target_ty = ty_of(&im.ty, &[]);
        if trait_name == "Drop" {
            let tname = ty_impl_key(&target_ty);
            let mut p = prefix.to_vec();
            p.push(tname);
            let Some(drop_ast) = im.fns.iter().find(|f| f.name == "drop") else {
                self.err(
                    im.ty.span,
                    "E_TYPE",
                    format!("missing method drop in impl Drop for {}", target_ty.korr()),
                );
                return;
            };
            let drop_info = build_func_info(drop_ast, &p, None, Some(&target_ty));
            if drop_info.params.len() != 1
                || !drop_ast.params.first().is_some_and(|p| p.is_self)
                || drop_info.params[0].mode != Mode::W
            {
                self.err(
                    drop_ast.span,
                    "E_TYPE",
                    "Drop::drop must take (self w)".into(),
                );
            }
            if drop_info.ret != Ty::Unit {
                self.err(
                    drop_ast.span,
                    "E_TYPE",
                    format!(
                        "Drop::drop must return unit, found {}",
                        drop_info.ret.korr()
                    ),
                );
            }
            for impl_ast in &im.fns {
                if impl_ast.name != "drop" {
                    self.err(
                        impl_ast.span,
                        "E_TYPE",
                        format!("method {} is not a member of trait Drop", impl_ast.name),
                    );
                }
            }
            return;
        }
        if trait_name == "Display"
            && !self
                .index
                .traits
                .iter()
                .any(|t| t.path.last().map(String::as_str) == Some("Display"))
        {
            let tname = ty_impl_key(&target_ty);
            let mut p = prefix.to_vec();
            p.push(tname);
            let Some(fmt_ast) = im.fns.iter().find(|f| f.name == "fmt") else {
                self.err(
                    im.ty.span,
                    "E_TYPE",
                    format!(
                        "missing method fmt in impl Display for {}",
                        target_ty.korr()
                    ),
                );
                return;
            };
            let fmt_info = build_func_info(fmt_ast, &p, None, Some(&target_ty));
            if fmt_info.params.len() != 1
                || !fmt_ast.params.first().is_some_and(|p| p.is_self)
                || fmt_info.params[0].mode != Mode::R
            {
                self.err(
                    fmt_ast.span,
                    "E_TYPE",
                    "Display::fmt must take (self r)".into(),
                );
            }
            if fmt_info.ret != Ty::String {
                self.err(
                    fmt_ast.span,
                    "E_TYPE",
                    format!(
                        "Display::fmt must return String, found {}",
                        fmt_info.ret.korr()
                    ),
                );
            }
            for impl_ast in &im.fns {
                if impl_ast.name != "fmt" {
                    self.err(
                        impl_ast.span,
                        "E_TYPE",
                        format!("method {} is not a member of trait Display", impl_ast.name),
                    );
                }
            }
            return;
        }
        let Some(tr) = self
            .index
            .traits
            .iter()
            .find(|t| t.path.last().map(String::as_str) == Some(trait_name))
            .cloned()
        else {
            self.err(
                im.ty.span,
                "E_UNDEF",
                format!("undefined trait {trait_name}"),
            );
            return;
        };
        let tname = ty_impl_key(&target_ty);
        let mut p = prefix.to_vec();
        p.push(tname);
        for req in &tr.fns {
            let mname = req.path.last().map(String::as_str).unwrap_or("");
            let Some(impl_ast) = im.fns.iter().find(|f| f.name == mname) else {
                self.err(
                    im.ty.span,
                    "E_TYPE",
                    format!(
                        "missing method {mname} in impl {trait_name} for {}",
                        target_ty.korr()
                    ),
                );
                continue;
            };
            let impl_info = build_func_info(impl_ast, &p, None, Some(&target_ty));
            if impl_info.params.len() != req.params.len() {
                self.err(
                    impl_ast.span,
                    "E_TYPE",
                    format!(
                        "method {mname} has {} parameters, trait {trait_name} expects {}",
                        impl_info.params.len(),
                        req.params.len()
                    ),
                );
                continue;
            }
            for (i, (rp, ip)) in req.params.iter().zip(impl_info.params.iter()).enumerate() {
                if rp.mode != ip.mode {
                    self.err(
                        impl_ast.span,
                        "E_TYPE",
                        format!(
                            "method {mname} parameter {} mode mismatch: expected {}, found {}",
                            i + 1,
                            mode_word(rp.mode),
                            mode_word(ip.mode)
                        ),
                    );
                }
                if rp.name != "self" && rp.ty != ip.ty {
                    self.err(
                        impl_ast.span,
                        "E_TYPE",
                        format!(
                            "method {mname} parameter {} expects {}, found {}",
                            i + 1,
                            rp.ty.korr(),
                            ip.ty.korr()
                        ),
                    );
                }
            }
            if impl_info.ret != req.ret {
                self.err(
                    impl_ast.span,
                    "E_TYPE",
                    format!(
                        "method {mname} returns {}, trait {trait_name} expects {}",
                        impl_info.ret.korr(),
                        req.ret.korr()
                    ),
                );
            }
        }
        for impl_ast in &im.fns {
            if !tr
                .fns
                .iter()
                .any(|req| req.path.last().map(String::as_str) == Some(impl_ast.name.as_str()))
            {
                self.err(
                    impl_ast.span,
                    "E_TYPE",
                    format!(
                        "method {} is not a member of trait {trait_name}",
                        impl_ast.name
                    ),
                );
            }
        }
    }

    fn check_struct_finite(&mut self, s: &StructItem, prefix: &[String]) {
        let path = join(prefix, &s.name);
        let Some(info) = self.index.structs.iter().find(|st| st.path == path) else {
            return;
        };
        if struct_is_recursive(self.index, info) {
            self.err(s.span, "E_TYPE", format!("recursive type {}", s.name));
        }
    }

    /// Typechecks a single function body, binding its parameters in the root frame.
    fn check_fn(&mut self, f: &FnItem, prefix: &[String]) {
        let Some(body) = &f.body else {
            return;
        };
        let path = join(prefix, &f.name);
        let info = self
            .index
            .funcs
            .iter()
            .find(|fn_| fn_.path == path)
            .map(|info| {
                (
                    info.ret.clone(),
                    info.generics.clone(),
                    info.generic_bounds.clone(),
                    info.params.clone(),
                )
            });
        let Some((ret, generics, generic_bounds, params)) = info else {
            return;
        };
        for (_, bounds) in &generic_bounds {
            for b in bounds {
                if !self
                    .index
                    .traits
                    .iter()
                    .any(|t| t.path.last().map(String::as_str) == Some(b.as_str()))
                {
                    self.err(f.span, "E_UNDEF", format!("undefined trait {b}"));
                }
            }
        }
        self.ret = ret.clone();
        self.generics = generics;
        self.generic_bounds = generic_bounds;
        self.mod_path = prefix.to_vec();
        self.validate_ty(&ret, f.span);
        for p in &params {
            self.validate_ty(&p.ty, f.span);
        }
        self.scopes = vec![HashMap::new()];
        self.scope_facts = vec![Vec::new()];
        self.loans_r.clear();
        self.loans_w.clear();
        for p in &params {
            self.bind_existing(&p.name, p.ty.clone(), p.mode, p.mode == Mode::W, p.fact);
        }
        let got = self.check_block(body, &ret);
        self.unify(&ret, &got, f.span, "function body");
        self.close_scopes();
    }

    // ============================================================================
    //  BLOCKS & STATEMENTS — control flow, bindings, assignments, and select
    // ============================================================================

    /// Loans are statement-scoped in Korr, so each statement starts with a clean slate.
    fn check_block(&mut self, b: &Block, expected: &Ty) -> Ty {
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
    fn check_stmt(&mut self, s: &Stmt, expected: &Ty) -> Ty {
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

    // ============================================================================
    //  EXPRESSIONS, OPERATORS & PATHS — literals, ? propagation, binops, and names
    // ============================================================================

    /// Checks an expression and records its resolved `Ty` in `self.exprs` for codegen.
    fn check_expr(&mut self, e: &Expr, expected: Option<&Ty>, need: Need) -> Ty {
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
                let to = ty_of(ty, &self.generics);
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
                self.check_struct(path, fields, base.as_deref(), e.span)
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
                let mut elem = want;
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
                None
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

    /// Resolves a path expression: local variable, unit enum variant, function item, struct, or const.
    fn check_path(
        &mut self,
        path: &Path,
        expected: Option<&Ty>,
        need: Need,
        span: Span,
        expr_id: u32,
    ) -> Ty {
        if path.segs.len() == 1 && path.segs[0].tys.is_empty() {
            let name = &path.segs[0].name;
            if let Some(cref) = self.lookup_local(name).and_then(|l| l.const_ref.clone()) {
                self.resolved_consts.insert(expr_id, cref);
            }
            if self.lookup_local(name).is_some() {
                return self.touch(name, need, span);
            }
            if let Some(ty) = self.unit_variant(name, expected, span) {
                return ty;
            }
        }
        let names: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
        if names.len() >= 2 {
            let vname = names.last().unwrap();
            match lookup_any(
                self.index,
                &self.index.root,
                &self.mod_path,
                &names[..names.len() - 1],
            ) {
                Some(Found::Enum(id)) => {
                    let en = &self.index.enums[id];
                    if en.variants.iter().any(|v| v.0 == *vname && v.1.is_empty()) {
                        let enum_path = en.path.clone();
                        let owner = enum_path.join("::");
                        let variant = vname.clone();
                        let at = path.segs.last().map(|s| s.span).unwrap_or(span);
                        let ty = Ty::Named {
                            path: enum_path,
                            args: vec![],
                        };
                        let fact = self.facts.iter().position(|f| {
                            f.is_def && f.kind == F_VARIANT && f.name == variant && f.owner == owner
                        });
                        if let Some(id) = fact {
                            self.note_use(at, id as u32, &ty, None);
                        }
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
        }
        match lookup_any(self.index, &self.index.root, &self.mod_path, &names) {
            Some(Found::Fn(id)) => {
                let fact = self.index.funcs[id].fact;
                let has_self = self.index.funcs[id].params.iter().any(|p| p.name == "self");
                let params: Vec<Ty> = self.index.funcs[id]
                    .params
                    .iter()
                    .map(|p| p.ty.clone())
                    .collect();
                let ret = self.index.funcs[id].ret.clone();
                if has_self {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("function {names:?} used as a value"),
                    );
                    return Ty::Unit;
                }
                let ty = Ty::Fn {
                    params,
                    ret: Box::new(ret),
                };
                let at = path.segs.last().map(|s| s.span).unwrap_or(span);
                self.note_use(at, fact, &ty, None);
                ty
            }
            Some(Found::Struct(id)) => {
                let struct_path = self.index.structs[id].path.clone();
                let owner = struct_path.join("::");
                let at = path.segs.last().map(|s| s.span).unwrap_or(span);
                let ty = Ty::Named {
                    path: struct_path,
                    args: vec![],
                };
                let fact = self
                    .facts
                    .iter()
                    .position(|f| f.is_def && f.kind == F_STRUCT && f.owner == owner);
                if let Some(id) = fact {
                    self.note_use(at, id as u32, &ty, None);
                }
                ty
            }
            Some(Found::Enum(id)) => {
                let enum_path = self.index.enums[id].path.clone();
                let owner = enum_path.join("::");
                let at = path.segs.last().map(|s| s.span).unwrap_or(span);
                let ty = Ty::Named {
                    path: enum_path,
                    args: vec![],
                };
                let fact = self
                    .facts
                    .iter()
                    .position(|f| f.is_def && f.kind == F_ENUM && f.owner == owner);
                if let Some(id) = fact {
                    self.note_use(at, id as u32, &ty, None);
                }
                ty
            }
            Some(Found::Const(id)) => {
                let const_path = self.index.consts[id].path.clone();
                let const_expr_id = self.index.consts[id].expr_id;
                let fact = self.index.consts[id].fact;
                let ty = self.ensure_const_checked(&const_path);
                let is_fn = self.const_is_fn.contains(&const_expr_id);
                self.resolved_consts.insert(
                    expr_id,
                    ConstRef {
                        is_fn,
                        local_id: None,
                    },
                );
                let at = path.segs.last().map(|s| s.span).unwrap_or(span);
                self.note_use(at, fact, &ty, None);
                ty
            }
            Some(Found::Private(what)) => {
                self.err_fix(
                    span,
                    "E_MODE",
                    format!("{what} is private"),
                    Some("pub".into()),
                );
                Ty::Unit
            }
            None => {
                let guess = if names.len() == 1 {
                    nearest(&self.scopes, &names[0])
                } else {
                    None
                };
                self.err_fix(
                    span,
                    "E_UNDEF",
                    format!("undefined name {}", names.join("::")),
                    guess,
                );
                Ty::Unit
            }
        }
    }

    /// Resolves a bare unit variant like `None` or `Red`, using `expected` to disambiguate.
    fn unit_variant(&mut self, name: &str, expected: Option<&Ty>, span: Span) -> Option<Ty> {
        if let Some(Ty::Named { path, args }) = expected {
            if let Some(en) = self
                .index
                .enums
                .iter()
                .find(|e| &e.path == path || e.path.last() == path.last())
            {
                if en.variants.iter().any(|v| v.0 == name && v.1.is_empty()) {
                    let ty = Ty::Named {
                        path: path.clone(),
                        args: args.clone(),
                    };
                    let owner = path.join("::");
                    let fact = self.facts.iter().position(|f| {
                        f.is_def && f.kind == F_VARIANT && f.name == name && f.owner == owner
                    });
                    if let Some(id) = fact {
                        self.note_use(span, id as u32, &ty, None);
                    }
                    return Some(ty);
                }
            }
        }
        let matches: Vec<&EnumInfo> = self
            .index
            .enums
            .iter()
            .filter(|e| {
                e.generics.is_empty() && e.variants.iter().any(|v| v.0 == name && v.1.is_empty())
            })
            .collect();
        if matches.len() == 1 {
            let enum_path = matches[0].path.clone();
            let ty = Ty::Named {
                path: enum_path.clone(),
                args: vec![],
            };
            let owner = enum_path.join("::");
            let fact = self.facts.iter().position(|f| {
                f.is_def && f.kind == F_VARIANT && f.name == name && f.owner == owner
            });
            if let Some(id) = fact {
                self.note_use(span, id as u32, &ty, None);
            }
            return Some(ty);
        }
        None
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
                    let target = ty_of(&path.segs[0].tys[0], &self.generics);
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
                        if let Some(ty) = self.ctor_on_path(&epath, vname, args, span) {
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
                    .map(|t| ty_of(t, &self.generics))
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
                    .map(|t| ty_of(t, &self.generics))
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
                    .map(|t| ty_of(t, &self.generics))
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
                    let ty = ty_of(t, &self.generics);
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

    fn reject_named_args(&mut self, arg_names: &[Option<String>], span: Span) {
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
    fn resolve_call_args(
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
    fn infer_call_resolved(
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
            let want = apply(&p.ty, &subst);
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

    fn type_implements_trait(&self, ty: &Ty, trait_name: &str) -> bool {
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
                (p1 == p2 || p1.last() == p2.last())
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
                    let hint = ann.as_ref().map(|t| ty_of(t, &self.generics));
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

    fn ctor_on_path(
        &mut self,
        path: &[String],
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        let en = self.index.enums.iter().find(|e| e.path == path)?.clone();
        let var = en.variants.iter().find(|v| v.0 == name)?;
        if var.1.len() != args.len() {
            self.err(
                span,
                "E_TYPE",
                format!("{name} takes {} arguments", var.1.len()),
            );
        }
        for (ft, a) in var.1.iter().zip(args.iter()) {
            let got = self.check_expr(a, Some(ft), Need::Own);
            self.unify(ft, &got, a.span, name);
        }
        Some(Ty::Named {
            path: path.to_vec(),
            args: vec![],
        })
    }

    /// Checks enum variant constructors (`Some`, `Ok`, `Err`, or user enums) with optional `Enum::` prefix.
    fn ctor(
        &mut self,
        enum_name: Option<&str>,
        name: &str,
        args: &[Expr],
        expected: Option<&Ty>,
        span: Span,
        call_id: u32,
    ) -> Option<Ty> {
        if enum_name.is_none() {
            if let Some(Ty::Result(ok, err)) = expected {
                if name == "Ok" || name == "Err" {
                    let want = if name == "Ok" {
                        ok.as_ref()
                    } else {
                        err.as_ref()
                    };
                    if args.len() != 1 {
                        self.err(span, "E_TYPE", format!("{name} takes one argument"));
                    }
                    if let Some(a) = args.first() {
                        if name == "Err" {
                            if let Ty::Union(members) = want {
                                let got = self.check_expr(a, None, Need::Own);
                                if got != *want {
                                    if let Some(lift) = union_lift(&got, members) {
                                        self.err_union_wrap.insert(call_id, lift);
                                    } else {
                                        self.unify(want, &got, a.span, name);
                                    }
                                }
                                return Some(Ty::Result(ok.clone(), err.clone()));
                            }
                        }
                        let got = self.check_expr(a, Some(want), Need::Own);
                        self.unify(want, &got, a.span, name);
                    }
                    return Some(Ty::Result(ok.clone(), err.clone()));
                }
            }
            if expected.is_none() {
                if name == "Some" && args.len() == 1 {
                    let inner = self.check_expr(&args[0], None, Need::Own);
                    return Some(self.option_of(inner));
                }
                if name == "Ok" && args.len() == 1 {
                    let inner = self.check_expr(&args[0], None, Need::Own);
                    return Some(Ty::Result(Box::new(inner), Box::new(Ty::Infer)));
                }
                if name == "Err" && args.len() == 1 {
                    let inner = self.check_expr(&args[0], None, Need::Own);
                    return Some(Ty::Result(Box::new(Ty::Infer), Box::new(inner)));
                }
            }
        }
        let target: Option<(Vec<String>, Vec<Ty>)> = if let Some(ename) = enum_name {
            self.index
                .enums
                .iter()
                .find(|e| {
                    e.path.last().map(String::as_str) == Some(ename)
                        && e.variants.iter().any(|v| v.0 == name)
                })
                .map(|e| (e.path.clone(), vec![]))
        } else if let Some(Ty::Named { path, args: targs }) = expected {
            self.index
                .enums
                .iter()
                .find(|e| {
                    (&e.path == path || e.path.last() == path.last())
                        && e.variants.iter().any(|v| v.0 == name)
                })
                .map(|_| (path.clone(), targs.clone()))
        } else {
            let matches: Vec<&EnumInfo> = self
                .index
                .enums
                .iter()
                .filter(|e| e.generics.is_empty() && e.variants.iter().any(|v| v.0 == name))
                .collect();
            if matches.len() == 1 {
                Some((matches[0].path.clone(), vec![]))
            } else {
                None
            }
        };
        let (path, targs) = target?;
        let en = self
            .index
            .enums
            .iter()
            .find(|e| e.path == path || e.path.last() == path.last())?;
        let var = en.variants.iter().find(|v| v.0 == name)?;
        let map = subst_map(&en.generics, &targs);
        if var.1.len() != args.len() {
            self.err(
                span,
                "E_TYPE",
                format!("{name} takes {} arguments", var.1.len()),
            );
        }
        for (ft, a) in var.1.iter().zip(args.iter()) {
            let want = apply(ft, &map);
            let got = self.check_expr(a, Some(&want), Need::Own);
            self.unify(&want, &got, a.span, name);
        }
        Some(Ty::Named { path, args: targs })
    }

    fn user_struct_or_enum_path(&self, path: &[String]) -> Option<Vec<String>> {
        self.index
            .structs
            .iter()
            .map(|s| &s.path)
            .chain(
                self.index
                    .enums
                    .iter()
                    .filter(|e| e.path.as_slice() != ["Option"])
                    .map(|e| &e.path),
            )
            .find(|p| *p == path || p.last() == path.last())
            .cloned()
    }

    fn is_displayable(&self, ty: &Ty) -> bool {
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

    // ============================================================================
    //  BUILTINS, CONCURRENCY & CLOSURES — runtime intrinsics, spawn/channel, lambdas
    // ============================================================================

    /// Typechecks Korr's built-in prelude functions (I/O, fs, JSON, net, bitwise, etc.).
    fn builtin_call(&mut self, name: &str, args: &[Expr], callee_id: u32, span: Span) -> Ty {
        let ty = match name {
            "println" | "print" | "eprintln" => {
                for a in args {
                    let t = self.check_expr(a, None, Need::R);
                    if !self.is_displayable(&t) {
                        self.err(
                            a.span,
                            "E_TYPE",
                            format!("{name} expects scalar or String, found {}", t.korr()),
                        );
                    } else {
                        self.mark_display_ty(&t);
                    }
                }
                Ty::Unit
            }
            "arg" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &t, a.span, "arg");
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "read_string" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, a.span, "read_string");
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "words" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, a.span, "words");
                }
                Ty::Vec(Box::new(Ty::String))
            }
            "to_string" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], None, Need::R);
                    if !self.is_displayable(&t) {
                        self.err(
                            args[0].span,
                            "E_TYPE",
                            format!("to_string expects scalar or String, found {}", t.korr()),
                        );
                    } else {
                        self.mark_display_ty(&t);
                    }
                }
                Ty::String
            }
            "write_string" => {
                if args.len() >= 2 {
                    let p = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    let t = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &p, args[0].span, "write_string");
                    self.unify(&Ty::String, &t, args[1].span, "write_string");
                } else {
                    self.err(span, "E_TYPE", "write_string takes two arguments".into());
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "read_line" => {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "read_line takes no arguments".into());
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "exit" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &t, a.span, "exit");
                }
                Ty::Never
            }
            "args" => {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "args takes no arguments".into());
                }
                Ty::Vec(Box::new(Ty::String))
            }
            "env" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                self.option_of(Ty::String)
            }
            "read_bytes" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::Vec(Box::new(Ty::Byte))), Box::new(Ty::String))
            }
            "write_bytes" => {
                if self.expect_args(args, 2, span, name) {
                    let p = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    let want = Ty::Vec(Box::new(Ty::Byte));
                    let b = self.check_expr(&args[1], Some(&want), Need::R);
                    self.unify(&Ty::String, &p, args[0].span, name);
                    self.unify(&want, &b, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "exists" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Bool
            }
            "list_dir" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Vec(Box::new(Ty::String))),
                    Box::new(Ty::String),
                )
            }
            "mkdir" | "remove_file" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "cwd" => {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "cwd takes no arguments".into());
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "time_ms" => {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "time_ms takes no arguments".into());
                }
                Ty::Long
            }
            "sleep_ms" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &t, args[0].span, name);
                }
                Ty::Unit
            }
            "exec" => {
                if self.expect_args(args, 2, span, name) {
                    let cmd = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &cmd, args[0].span, name);
                    let want = Ty::Vec(Box::new(Ty::String));
                    let got = self.check_expr(&args[1], Some(&want), Need::R);
                    self.unify(&want, &got, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "bit_and" | "bit_or" => self.check_bit_binop(name, args, span),
            "bit_not" => {
                let t = if self.expect_args(args, 1, span, name) {
                    self.check_expr(&args[0], None, Need::Read)
                } else {
                    Ty::Int
                };
                if !t.integer() {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("expected integer, found {}", t.korr()),
                    );
                }
                t
            }
            "json_parse" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::Json), Box::new(Ty::String))
            }
            "json_stringify" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::Json), Need::R);
                    self.unify(&Ty::Json, &t, args[0].span, name);
                }
                Ty::String
            }
            "tcp_listen" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["TcpListener".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "tcp_connect" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["TcpStream".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "udp_bind" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["UdpSocket".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "walk_dir" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Vec(Box::new(Ty::String))),
                    Box::new(Ty::String),
                )
            }
            "temp_dir" => {
                self.expect_args(args, 0, span, name);
                Ty::String
            }
            "is_dir" | "is_file" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Bool
            }
            "remove_dir_all" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "stdin_read_all" => {
                self.expect_args(args, 0, span, name);
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "env_vars" => {
                self.expect_args(args, 0, span, name);
                Ty::Named {
                    path: vec!["HashMap".into()],
                    args: vec![Ty::String, Ty::String],
                }
            }
            "http_get" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "http_post" => {
                if self.expect_args(args, 2, span, name) {
                    let u = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &u, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "http_request" => {
                if self.expect_args(args, 4, span, name) {
                    let m = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &m, args[0].span, name);
                    let u = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &u, args[1].span, name);
                    let b = self.check_expr(&args[2], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[2].span, name);
                    let h_want = Ty::Named {
                        path: vec!["HashMap".into()],
                        args: vec![Ty::String, Ty::String],
                    };
                    let h = self.check_expr(&args[3], Some(&h_want), Need::R);
                    self.unify(&h_want, &h, args[3].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["HttpResponse".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "path_join" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::String
            }
            "path_parent" | "path_basename" | "path_ext" | "sha256" | "base64_encode" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::String
            }
            "copy_file" | "rename_file" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "env_set" => {
                if self.expect_args(args, 2, span, name) {
                    let k = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &k, args[0].span, name);
                    let v = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &v, args[1].span, name);
                }
                Ty::Unit
            }
            "hex_encode" => {
                if self.expect_args(args, 1, span, name) {
                    let want = Ty::Vec(Box::new(Ty::Byte));
                    let got = self.check_expr(&args[0], Some(&want), Need::R);
                    self.unify(&want, &got, args[0].span, name);
                }
                Ty::String
            }
            "base64_decode" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "rand_int" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &b, args[1].span, name);
                }
                Ty::Int
            }
            "now_iso" => {
                self.expect_args(args, 0, span, name);
                Ty::String
            }
            "cpu_count" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "glob_match" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::Bool
            }
            "regex_find" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                self.option_of(Ty::String)
            }
            "spawn_process" => {
                if self.expect_args(args, 2, span, name) {
                    let c = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &c, args[0].span, name);
                    let v_want = Ty::Vec(Box::new(Ty::String));
                    let v = self.check_expr(&args[1], Some(&v_want), Need::R);
                    self.unify(&v_want, &v, args[1].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["Child".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "http_serve" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let req_ty = Ty::Named {
                        path: vec!["HttpRequest".into()],
                        args: vec![],
                    };
                    let resp_ty = Ty::Named {
                        path: vec!["HttpResponse".into()],
                        args: vec![],
                    };
                    let want_fn = Ty::Fn {
                        params: vec![req_ty],
                        ret: Box::new(resp_ty),
                    };
                    let got = self.check_expr(&args[1], Some(&want_fn), Need::Own);
                    self.unify(&want_fn, &got, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "flag_str" => {
                if self.expect_args(args, 2, span, name) {
                    let n = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &n, args[0].span, name);
                    let d = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &d, args[1].span, name);
                }
                Ty::String
            }
            "flag_int" => {
                if self.expect_args(args, 2, span, name) {
                    let n = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &n, args[0].span, name);
                    let d = self.check_expr(&args[1], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &d, args[1].span, name);
                }
                Ty::Int
            }
            "flag_bool" => {
                if self.expect_args(args, 1, span, name) {
                    let n = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &n, args[0].span, name);
                }
                Ty::Bool
            }
            "log_info" | "log_warn" | "log_err" => {
                if self.expect_args(args, 1, span, name) {
                    let m = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &m, args[0].span, name);
                }
                Ty::Unit
            }
            "keys" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, None, Need::R);
                    match &t {
                        Ty::Named { path, args }
                            if path.last().map(String::as_str) == Some("HashMap")
                                && args.len() == 2
                                && args[0] == Ty::String
                                && args[1] == Ty::Int =>
                        {
                            Ty::Vec(Box::new(Ty::String))
                        }
                        other => {
                            self.err(
                                a.span,
                                "E_TYPE",
                                format!("keys expects HashMap, found {}", other.korr()),
                            );
                            Ty::Vec(Box::new(Ty::String))
                        }
                    }
                } else {
                    self.err(span, "E_TYPE", "keys takes one argument".into());
                    Ty::Vec(Box::new(Ty::String))
                }
            }
            _ => Ty::Unit,
        };
        self.exprs.insert(callee_id, ty.clone());
        ty
    }

    fn builtin_spawn(&mut self, args: &[Expr], callee_id: u32, span: Span) -> Ty {
        let ret = if self.expect_args(args, 1, span, "spawn") {
            self.spawn_ret(&args[0])
        } else {
            Ty::Unit
        };
        let ty = named1("Handle", ret);
        self.exprs.insert(callee_id, ty.clone());
        ty
    }

    fn builtin_par_map(
        &mut self,
        args: &[Expr],
        expected: Option<&Ty>,
        callee_id: u32,
        span: Span,
    ) -> Ty {
        let out_elem = if self.expect_args(args, 2, span, "par_map") {
            let xs_ty = self.check_expr(&args[0], None, Need::R);
            let elem_ty = match xs_ty {
                Ty::Vec(t) => *t,
                Ty::Never => Ty::Never,
                other => {
                    self.err(
                        args[0].span,
                        "E_TYPE",
                        format!("par_map expects Vec<T>, found {}", other.korr()),
                    );
                    Ty::Unit
                }
            };
            let hint = match expected {
                Some(Ty::Vec(want_u)) => Ty::Fn {
                    params: vec![elem_ty.clone()],
                    ret: want_u.clone(),
                },
                _ => Ty::Closure {
                    params: vec![elem_ty.clone()],
                    ret: None,
                },
            };
            let f_ty = self.check_expr(&args[1], Some(&hint), Need::Own);
            match f_ty {
                Ty::Fn { params, ret } => {
                    if params.len() != 1 {
                        self.err(
                            args[1].span,
                            "E_TYPE",
                            format!(
                                "par_map callback expects 1 argument, found {}",
                                params.len()
                            ),
                        );
                    } else {
                        self.unify(&elem_ty, &params[0], args[1].span, "par_map");
                    }
                    *ret
                }
                Ty::Closure { params, ret } => {
                    if params.len() != 1 {
                        self.err(
                            args[1].span,
                            "E_TYPE",
                            format!(
                                "par_map callback expects 1 argument, found {}",
                                params.len()
                            ),
                        );
                    } else {
                        self.unify(&elem_ty, &params[0], args[1].span, "par_map");
                    }
                    ret.map(|r| *r).unwrap_or(Ty::Unit)
                }
                other => {
                    self.err(
                        args[1].span,
                        "E_TYPE",
                        format!("expected fn({}) U, found {}", elem_ty.korr(), other.korr()),
                    );
                    Ty::Unit
                }
            }
        } else {
            Ty::Unit
        };
        let ret = Ty::Vec(Box::new(out_elem));
        self.exprs.insert(callee_id, ret.clone());
        ret
    }

    fn spawn_ret(&mut self, arg: &Expr) -> Ty {
        let got = self.check_expr(
            arg,
            Some(&Ty::Fn {
                params: vec![],
                ret: Box::new(Ty::Infer),
            }),
            Need::Own,
        );
        match got {
            Ty::Fn { params, ret } if params.is_empty() => *ret,
            Ty::Closure {
                params,
                ret: Some(ret),
            } if params.is_empty() => *ret,
            other => {
                self.err(
                    arg.span,
                    "E_TYPE",
                    format!("expected fn() T, found {}", other.korr()),
                );
                Ty::Unit
            }
        }
    }

    /// `channel<T>()` or `let (tx, rx): (Sender<T>, Receiver<T>) = channel()` — either side can supply `T`.
    fn builtin_channel(
        &mut self,
        seg: &Seg,
        args: &[Expr],
        expected: Option<&Ty>,
        callee_id: u32,
        span: Span,
    ) -> Ty {
        if !args.is_empty() {
            self.err(span, "E_TYPE", "channel takes no arguments".into());
        }
        let explicit = self.channel_explicit(seg, span);
        let inferred = self.channel_expected(expected, span);
        let inner = match (explicit, inferred) {
            (Some(t), Some(u)) => {
                if !Self::ty_matches(&t, &u) {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("expected {}, found {}", u.korr(), t.korr()),
                    );
                }
                if t == Ty::Infer {
                    u
                } else {
                    t
                }
            }
            (Some(t), None) | (None, Some(t)) => t,
            (None, None) => Ty::Infer,
        };
        let ty = channel_ty(inner);
        self.exprs.insert(callee_id, ty.clone());
        ty
    }

    fn channel_explicit(&mut self, seg: &Seg, span: Span) -> Option<Ty> {
        if seg.tys.is_empty() {
            return None;
        }
        if seg.tys.len() != 1 {
            self.err(span, "E_TYPE", "channel takes one type argument".into());
            return None;
        }
        Some(ty_of(&seg.tys[0], &self.generics))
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

    fn channel_expected(&mut self, expected: Option<&Ty>, span: Span) -> Option<Ty> {
        let expected = expected?;
        if matches!(expected, Ty::Unit | Ty::Infer) {
            return None;
        }
        let Ty::Tuple(parts) = expected else {
            self.err(
                span,
                "E_TYPE",
                format!(
                    "expected (Sender<T>, Receiver<T>), found {}",
                    expected.korr()
                ),
            );
            return None;
        };
        if parts.len() != 2 {
            self.err(span, "E_TYPE", "expected (Sender<T>, Receiver<T>)".into());
            return None;
        }
        let (Some(t), Some(u)) = (
            named_arg(&parts[0], "Sender"),
            named_arg(&parts[1], "Receiver"),
        ) else {
            self.err(span, "E_TYPE", "expected (Sender<T>, Receiver<T>)".into());
            return None;
        };
        if !Self::ty_matches(&t, &u) {
            self.err(
                span,
                "E_TYPE",
                format!("channel type {} does not match {}", t.korr(), u.korr()),
            );
        }
        Some(if t == Ty::Infer { u } else { t })
    }

    fn check_bit_binop(&mut self, name: &str, args: &[Expr], span: Span) -> Ty {
        if !self.expect_args(args, 2, span, name) {
            return Ty::Int;
        }
        let a = self.check_expr(&args[0], None, Need::Read);
        let b = self.check_expr(&args[1], Some(&a), Need::Read);
        if !a.integer() {
            self.err(
                args[0].span,
                "E_TYPE",
                format!("expected integer, found {}", a.korr()),
            );
        }
        if a != b && b != Ty::Never {
            self.err(
                args[1].span,
                "E_TYPE",
                format!("expected {}, found {}", a.korr(), b.korr()),
            );
        }
        a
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
                ty_of(t, &self.generics)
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

    // ============================================================================
    //  STDLIB & USER METHODS — built-in type methods, trait/inherent dispatch
    // ============================================================================

    fn iter_method(
        &mut self,
        elem: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "map" | "filter" | "sum" | "count" | "collect" | "any" | "all" | "enumerate"
            | "zip" | "fold" | "rev" => {
                self.reborrow(recv, Need::R);
            }
            _ => return None,
        }
        let ty = match name {
            "map" => {
                let ret = if self.expect_args(args, 1, span, name) {
                    let hint = Ty::Closure {
                        params: vec![elem.clone()],
                        ret: None,
                    };
                    match self.check_expr(&args[0], Some(&hint), Need::Own) {
                        Ty::Closure { ret: Some(t), .. } => *t,
                        _ => Ty::Unit,
                    }
                } else {
                    Ty::Unit
                };
                Ty::Iter(Box::new(ret))
            }
            "filter" | "any" | "all" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = Ty::Closure {
                        params: vec![elem.clone()],
                        ret: Some(Box::new(Ty::Bool)),
                    };
                    let got = self.check_expr(&args[0], Some(&hint), Need::Own);
                    if let Ty::Closure { ret: Some(t), .. } = &got {
                        self.unify(&Ty::Bool, t, args[0].span, name);
                    }
                }
                if name == "filter" {
                    Ty::Iter(Box::new(elem.clone()))
                } else {
                    Ty::Bool
                }
            }
            "sum" => {
                self.expect_args(args, 0, span, name);
                if !elem.numeric() {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("sum needs a number, found {}", elem.korr()),
                    );
                }
                elem.clone()
            }
            "count" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "collect" => {
                self.expect_args(args, 0, span, name);
                Ty::Vec(Box::new(elem.clone()))
            }
            "enumerate" => {
                self.expect_args(args, 0, span, name);
                Ty::Iter(Box::new(Ty::Tuple(vec![Ty::Int, elem.clone()])))
            }
            "zip" => {
                let other = if self.expect_args(args, 1, span, name) {
                    match self.check_expr(&args[0], None, Need::R) {
                        Ty::Iter(t) => *t,
                        Ty::Vec(t) => *t,
                        other => {
                            self.err(
                                args[0].span,
                                "E_TYPE",
                                format!("zip needs an iterator, found {}", other.korr()),
                            );
                            Ty::Unit
                        }
                    }
                } else {
                    Ty::Unit
                };
                Ty::Iter(Box::new(Ty::Tuple(vec![elem.clone(), other])))
            }
            "fold" => {
                if self.expect_args(args, 2, span, name) {
                    let init = self.check_expr(&args[0], None, Need::Own);
                    let hint = Ty::Closure {
                        params: vec![init.clone(), elem.clone()],
                        ret: None,
                    };
                    match self.check_expr(&args[1], Some(&hint), Need::Own) {
                        Ty::Closure { ret: Some(t), .. } => {
                            self.unify(&init, &t, args[1].span, name);
                            init
                        }
                        _ => init,
                    }
                } else {
                    Ty::Unit
                }
            }
            "rev" => {
                self.expect_args(args, 0, span, name);
                Ty::Iter(Box::new(elem.clone()))
            }
            _ => Ty::Unit,
        };
        Some(ty)
    }

    /// Routes method calls on built-in types (`Vec`, `String`, `HashMap`, `Option`, `Tcp*`, etc.).
    fn std_method(
        &mut self,
        base: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        if let Ty::Iter(elem) = base {
            return self.iter_method(elem, recv, name, args, span);
        }
        if let Ty::Vec(inner) = base {
            return self.vec_method(inner, recv, name, args, span);
        }
        if let Ty::Array(elem, _) = base {
            match name {
                "len" => {
                    self.reborrow(recv, Need::R);
                    self.expect_args(args, 0, span, name);
                    return Some(Ty::Int);
                }
                "as_ptr" => {
                    self.reborrow(recv, Need::R);
                    self.expect_args(args, 0, span, name);
                    return Some(Ty::Ptr {
                        mutable: false,
                        inner: Box::new((**elem).clone()),
                    });
                }
                "as_mut_ptr" => {
                    self.reborrow(recv, Need::W);
                    self.expect_args(args, 0, span, name);
                    return Some(Ty::Ptr {
                        mutable: true,
                        inner: Box::new((**elem).clone()),
                    });
                }
                _ => return None,
            }
        }
        if base == &Ty::String {
            return self.string_method(recv, name, args, span);
        }
        if base.numeric() {
            return self.num_method(base, recv, name, args, span);
        }
        if base == &Ty::Json {
            return self.json_method(recv, name, args, span);
        }
        if let Ty::Named { path, args: targs } = base {
            if path.last().map(String::as_str) == Some("HashMap") && targs.len() == 2 {
                return self.map_method(&targs[0], &targs[1], recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("HashSet") && targs.len() == 1 {
                return self.set_method(&targs[0], recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("Option") && targs.len() == 1 {
                return self.option_method(&targs[0], recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("Handle") && targs.len() == 1 {
                return self.handle_method(&targs[0], recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("Sender") && targs.len() == 1 {
                return self.sender_method(&targs[0], recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("Receiver") && targs.len() == 1 {
                return self.receiver_method(&targs[0], recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("TcpListener") && targs.is_empty() {
                return self.tcp_listener_method(recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("TcpStream") && targs.is_empty() {
                return self.tcp_stream_method(recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("UdpSocket") && targs.is_empty() {
                return self.udp_socket_method(recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("HttpResponse") && targs.is_empty() {
                return self.http_response_method(recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("HttpRequest") && targs.is_empty() {
                return self.http_request_method(recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("Child") && targs.is_empty() {
                return self.child_method(recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("Mutex") && targs.len() == 1 {
                return self.mutex_method(&targs[0], recv, name, args, span);
            }
            if path.last().map(String::as_str) == Some("AtomicInt") && targs.is_empty() {
                return self.atomic_int_method(recv, name, args, span);
            }
        }
        if let Ty::Result(ok, err) = base {
            return self.result_method(ok, err, recv, name, args, span);
        }
        None
    }

    fn expect_args(&mut self, args: &[Expr], n: usize, span: Span, name: &str) -> bool {
        if args.len() == n {
            return true;
        }
        self.err(span, "E_TYPE", format!("{name} takes {n} arguments"));
        false
    }

    fn vec_method(
        &mut self,
        inner: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        // Mutating methods (`push`, `insert`, etc.) check args first, then roll back temporary
        // read loans and take a `Need::W` loan on the receiver so `v.push(v.len())` works.
        let write = matches!(
            name,
            "push"
                | "insert"
                | "remove"
                | "pop"
                | "sort"
                | "sort_by"
                | "reverse"
                | "extend"
                | "clear"
                | "dedup"
                | "retain"
                | "as_mut_ptr"
        );
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "push" | "pop" | "len" | "is_empty" | "get" | "insert" | "remove" | "contains"
            | "sort" | "sort_by" | "reverse" | "extend" | "iter" | "join" | "first" | "last"
            | "clear" | "slice" | "dedup" | "retain" | "chunk" | "as_ptr" | "as_mut_ptr" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let ty = match name {
            "push" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *inner == Ty::Infer {
                        None
                    } else {
                        Some(inner)
                    };
                    let got = self.check_expr(&args[0], hint, Need::Own);
                    if *inner == Ty::Infer && got != Ty::Infer {
                        self.refine_local(recv, Ty::Vec(Box::new(got)));
                    } else if let Ty::Dyn(tr) = inner {
                        self.coerce_dyn(&args[0], &got, tr, args[0].span, Need::Own);
                    } else {
                        self.unify(inner, &got, args[0].span, name);
                    }
                }
                Ty::Unit
            }
            "pop" => {
                self.expect_args(args, 0, span, name);
                self.option_of(inner.clone())
            }
            "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "is_empty" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "join" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                if inner != &Ty::String {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("join needs Vec<String>, found Vec<{}>", inner.korr()),
                    );
                }
                Ty::String
            }
            "get" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                    if !self.index.is_copy(inner) && inner != &Ty::String {
                        self.err(
                            span,
                            "E_TYPE",
                            format!("get needs a copy element, found {}", inner.korr()),
                        );
                    }
                }
                self.option_of(inner.clone())
            }
            "insert" => {
                if self.expect_args(args, 2, span, name) {
                    let ix = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    let hint = if *inner == Ty::Infer {
                        None
                    } else {
                        Some(inner)
                    };
                    let got = self.check_expr(&args[1], hint, Need::Own);
                    self.unify(&Ty::Int, &ix, args[0].span, name);
                    if *inner == Ty::Infer && got != Ty::Infer {
                        self.refine_local(recv, Ty::Vec(Box::new(got)));
                    } else {
                        self.unify(inner, &got, args[1].span, name);
                    }
                }
                Ty::Unit
            }
            "remove" => {
                if self.expect_args(args, 1, span, name) {
                    let ix = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &ix, args[0].span, name);
                }
                inner.clone()
            }
            "contains" => {
                if self.expect_args(args, 1, span, name) {
                    if !matches!(
                        inner,
                        Ty::Int
                            | Ty::Long
                            | Ty::Uint
                            | Ty::Ulong
                            | Ty::Float
                            | Ty::Bool
                            | Ty::String
                    ) {
                        self.err(
                            span,
                            "E_TYPE",
                            format!("contains needs a primitive element, found {}", inner.korr()),
                        );
                    }
                    let got = self.check_expr(&args[0], Some(inner), Need::R);
                    self.unify(inner, &got, args[0].span, name);
                }
                Ty::Bool
            }
            "sort_by" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = Ty::Fn {
                        params: vec![inner.clone(), inner.clone()],
                        ret: Box::new(Ty::Int),
                    };
                    let got = self.check_expr(&args[0], Some(&hint), Need::Own);
                    self.unify(&hint, &got, args[0].span, name);
                }
                Ty::Unit
            }
            "sort" | "reverse" => {
                self.expect_args(args, 0, span, name);
                if !matches!(inner, Ty::Int | Ty::String) {
                    self.err(
                        span,
                        "E_TYPE",
                        format!(
                            "{name} needs int or String elements, found {}",
                            inner.korr()
                        ),
                    );
                }
                Ty::Unit
            }
            "iter" => {
                self.expect_args(args, 0, span, name);
                return Some(Ty::Iter(Box::new(inner.clone())));
            }
            "extend" => {
                if self.expect_args(args, 1, span, name) {
                    let want = Ty::Vec(Box::new(inner.clone()));
                    let got = self.check_expr(&args[0], Some(&want), Need::Own);
                    self.unify(&want, &got, args[0].span, name);
                }
                Ty::Unit
            }
            "first" | "last" => {
                self.expect_args(args, 0, span, name);
                if !self.index.is_copy(inner) && inner != &Ty::String {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("{name} needs a copy element, found {}", inner.korr()),
                    );
                }
                self.option_of(inner.clone())
            }
            "clear" => {
                self.expect_args(args, 0, span, name);
                Ty::Unit
            }
            "dedup" => {
                self.expect_args(args, 0, span, name);
                if *inner != Ty::Infer
                    && !matches!(
                        inner,
                        Ty::Int
                            | Ty::Long
                            | Ty::Uint
                            | Ty::Ulong
                            | Ty::Float
                            | Ty::Bool
                            | Ty::Byte
                            | Ty::String
                    )
                {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("dedup needs a primitive element, found {}", inner.korr()),
                    );
                }
                Ty::Unit
            }
            "retain" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = Ty::Fn {
                        params: vec![inner.clone()],
                        ret: Box::new(Ty::Bool),
                    };
                    let got = self.check_expr(&args[0], Some(&hint), Need::Own);
                    self.unify(&hint, &got, args[0].span, name);
                }
                Ty::Unit
            }
            "chunk" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Ty::Vec(Box::new(Ty::Vec(Box::new(inner.clone()))))
            }
            "slice" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    let b = self.check_expr(&args[1], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &a, args[0].span, name);
                    self.unify(&Ty::Int, &b, args[1].span, name);
                }
                Ty::Vec(Box::new(inner.clone()))
            }
            "as_ptr" => {
                self.expect_args(args, 0, span, name);
                Ty::Ptr {
                    mutable: false,
                    inner: Box::new(inner.clone()),
                }
            }
            "as_mut_ptr" => {
                self.expect_args(args, 0, span, name);
                Ty::Ptr {
                    mutable: true,
                    inner: Box::new(inner.clone()),
                }
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn string_method(&mut self, recv: &Expr, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        let write = name == "push_str";
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "len" | "is_empty" | "is_digit" | "is_alpha" | "trim" | "split" | "contains"
            | "starts_with" | "ends_with" | "replace" | "to_upper" | "to_lower" | "chars"
            | "parse_int" | "parse_float" | "push_str" | "lines" | "slice" | "index_of"
            | "repeat" | "bytes" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let one_str = |this: &mut Self| {
            if this.expect_args(args, 1, span, name) {
                let got = this.check_expr(&args[0], Some(&Ty::String), Need::R);
                this.unify(&Ty::String, &got, args[0].span, name);
            }
        };
        let ty = match name {
            "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "is_empty" | "is_digit" | "is_alpha" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "trim" | "to_upper" | "to_lower" => {
                self.expect_args(args, 0, span, name);
                Ty::String
            }
            "contains" | "starts_with" | "ends_with" => {
                one_str(self);
                Ty::Bool
            }
            "push_str" => {
                one_str(self);
                Ty::Unit
            }
            "split" | "lines" | "chars" => {
                if name != "lines" && name != "chars" {
                    one_str(self);
                } else {
                    self.expect_args(args, 0, span, name);
                }
                Ty::Vec(Box::new(Ty::String))
            }
            "replace" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::String
            }
            "parse_int" => {
                self.expect_args(args, 0, span, name);
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "parse_float" => {
                self.expect_args(args, 0, span, name);
                Ty::Result(Box::new(Ty::Float), Box::new(Ty::String))
            }
            "slice" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    let b = self.check_expr(&args[1], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &a, args[0].span, name);
                    self.unify(&Ty::Int, &b, args[1].span, name);
                }
                Ty::String
            }
            "index_of" => {
                one_str(self);
                self.option_of(Ty::Int)
            }
            "repeat" => {
                if self.expect_args(args, 1, span, name) {
                    let n = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &n, args[0].span, name);
                }
                Ty::String
            }
            "bytes" => {
                self.expect_args(args, 0, span, name);
                Ty::Vec(Box::new(Ty::Byte))
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn num_method(
        &mut self,
        base: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "abs" | "min" | "max" | "pow" | "sqrt" | "floor" | "ceil" | "round" | "sin" | "cos"
            | "tan" | "log" | "exp" | "clamp" => self.reborrow(recv, Need::R),
            _ => return None,
        }
        let ty = match name {
            "abs" => {
                self.expect_args(args, 0, span, name);
                if !matches!(base, Ty::Int | Ty::Long | Ty::Float) {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("abs needs a signed number, found {}", base.korr()),
                    );
                }
                base.clone()
            }
            "min" | "max" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(base), Need::Read);
                    self.unify(base, &got, args[0].span, name);
                }
                base.clone()
            }
            "pow" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                    if matches!(base, Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong) {
                        if let Some(n) = const_int(&args[0]) {
                            if n < 0 {
                                self.err(
                                    args[0].span,
                                    "E_TYPE",
                                    "pow exponent must be >= 0".into(),
                                );
                            }
                        }
                    }
                }
                base.clone()
            }
            "sqrt" | "floor" | "ceil" | "round" | "sin" | "cos" | "tan" | "log" | "exp" => {
                self.expect_args(args, 0, span, name);
                if *base != Ty::Float {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("{name} needs float, found {}", base.korr()),
                    );
                }
                Ty::Float
            }
            "clamp" => {
                if self.expect_args(args, 2, span, name) {
                    let lo = self.check_expr(&args[0], Some(base), Need::Read);
                    self.unify(base, &lo, args[0].span, name);
                    let hi = self.check_expr(&args[1], Some(base), Need::Read);
                    self.unify(base, &hi, args[1].span, name);
                }
                base.clone()
            }
            _ => Ty::Unit,
        };
        Some(ty)
    }

    fn map_method(
        &mut self,
        key: &Ty,
        val: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        let write = matches!(name, "insert" | "remove" | "get_or_insert");
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "get" | "insert" | "remove" | "contains_key" | "len" | "values" | "keys"
            | "get_or_insert" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let ty = match name {
            "get" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *key == Ty::Infer { None } else { Some(key) };
                    let got = self.check_expr(&args[0], hint, Need::R);
                    if *key == Ty::Infer && got != Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![got, val.clone()],
                            },
                        );
                    } else {
                        self.unify(key, &got, args[0].span, name);
                    }
                }
                self.option_of(val.clone())
            }
            "insert" => {
                if self.expect_args(args, 2, span, name) {
                    let kh = if *key == Ty::Infer { None } else { Some(key) };
                    let vh = if *val == Ty::Infer { None } else { Some(val) };
                    let gk = self.check_expr(&args[0], kh, Need::Own);
                    let gv = self.check_expr(&args[1], vh, Need::Own);
                    let nk = if *key == Ty::Infer && gk != Ty::Infer {
                        gk.clone()
                    } else {
                        key.clone()
                    };
                    let nv = if *val == Ty::Infer && gv != Ty::Infer {
                        gv.clone()
                    } else {
                        val.clone()
                    };
                    if *key == Ty::Infer || *val == Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![nk, nv],
                            },
                        );
                    }
                    self.unify(key, &gk, args[0].span, name);
                    self.unify(val, &gv, args[1].span, name);
                }
                Ty::Unit
            }
            "remove" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *key == Ty::Infer { None } else { Some(key) };
                    let got = self.check_expr(&args[0], hint, Need::R);
                    if *key == Ty::Infer && got != Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![got, val.clone()],
                            },
                        );
                    } else {
                        self.unify(key, &got, args[0].span, name);
                    }
                }
                self.option_of(val.clone())
            }
            "contains_key" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *key == Ty::Infer { None } else { Some(key) };
                    let got = self.check_expr(&args[0], hint, Need::R);
                    if *key == Ty::Infer && got != Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![got, val.clone()],
                            },
                        );
                    } else {
                        self.unify(key, &got, args[0].span, name);
                    }
                }
                Ty::Bool
            }
            "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "keys" => {
                self.expect_args(args, 0, span, name);
                Ty::Vec(Box::new(key.clone()))
            }
            "values" => {
                self.expect_args(args, 0, span, name);
                if !self.index.is_copy(val) && val != &Ty::String {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("values needs a copy value, found {}", val.korr()),
                    );
                }
                Ty::Vec(Box::new(val.clone()))
            }
            "get_or_insert" => {
                let mut out_val = val.clone();
                if self.expect_args(args, 2, span, name) {
                    let kh = if *key == Ty::Infer { None } else { Some(key) };
                    let vh = if *val == Ty::Infer { None } else { Some(val) };
                    let gk = self.check_expr(&args[0], kh, Need::Own);
                    let gv = self.check_expr(&args[1], vh, Need::Own);
                    let nk = if *key == Ty::Infer && gk != Ty::Infer {
                        gk.clone()
                    } else {
                        key.clone()
                    };
                    let nv = if *val == Ty::Infer && gv != Ty::Infer {
                        gv.clone()
                    } else {
                        val.clone()
                    };
                    if *key == Ty::Infer || *val == Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![nk, nv.clone()],
                            },
                        );
                    }
                    self.unify(key, &gk, args[0].span, name);
                    self.unify(val, &gv, args[1].span, name);
                    out_val = nv;
                }
                out_val
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn option_method(
        &mut self,
        inner: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "unwrap_or" | "is_some" | "is_none" | "ok_or" => self.reborrow(recv, Need::R),
            _ => return None,
        }
        let ty = match name {
            "unwrap_or" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *inner == Ty::Infer {
                        None
                    } else {
                        Some(inner)
                    };
                    let got = self.check_expr(&args[0], hint, Need::Own);
                    self.unify(inner, &got, args[0].span, name);
                    if *inner == Ty::Infer {
                        got
                    } else {
                        inner.clone()
                    }
                } else {
                    inner.clone()
                }
            }
            "is_some" | "is_none" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "ok_or" => {
                let err = if self.expect_args(args, 1, span, name) {
                    self.check_expr(&args[0], None, Need::Own)
                } else {
                    Ty::String
                };
                Ty::Result(Box::new(inner.clone()), Box::new(err))
            }
            _ => Ty::Unit,
        };
        Some(ty)
    }

    fn result_method(
        &mut self,
        ok: &Ty,
        _err: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "unwrap_or" | "map_err" | "is_ok" | "is_err" => self.reborrow(recv, Need::R),
            _ => return None,
        }
        let ty = match name {
            "unwrap_or" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(ok), Need::Own);
                    self.unify(ok, &got, args[0].span, name);
                }
                ok.clone()
            }
            "map_err" => {
                let err = if self.expect_args(args, 1, span, name) {
                    self.check_expr(&args[0], None, Need::Own)
                } else {
                    Ty::String
                };
                Ty::Result(Box::new(ok.clone()), Box::new(err))
            }
            "is_ok" | "is_err" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            _ => Ty::Unit,
        };
        Some(ty)
    }

    fn set_method(
        &mut self,
        elem: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        let write = matches!(name, "insert" | "remove");
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "insert" | "remove" | "contains" | "len" | "is_empty" | "iter" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let ty = match name {
            "insert" | "remove" | "contains" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *elem == Ty::Infer { None } else { Some(elem) };
                    let need = if name == "contains" {
                        Need::R
                    } else {
                        Need::Own
                    };
                    let got = self.check_expr(&args[0], hint, need);
                    if *elem == Ty::Infer && got != Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashSet".into()],
                                args: vec![got],
                            },
                        );
                    } else {
                        self.unify(elem, &got, args[0].span, name);
                    }
                }
                Ty::Bool
            }
            "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "is_empty" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "iter" => {
                self.expect_args(args, 0, span, name);
                return Some(Ty::Iter(Box::new(elem.clone())));
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn json_method(&mut self, recv: &Expr, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        let write = matches!(name, "set" | "push");
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "get" | "at" | "as_str" | "as_int" | "as_float" | "as_bool" | "is_null" | "len"
            | "set" | "push" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let ty = match name {
            "get" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Ty::Json
            }
            "at" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Ty::Json
            }
            "as_str" => {
                self.expect_args(args, 0, span, name);
                Ty::String
            }
            "as_int" | "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "as_float" => {
                self.expect_args(args, 0, span, name);
                Ty::Float
            }
            "as_bool" | "is_null" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "set" => {
                if self.expect_args(args, 2, span, name) {
                    let gk = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &gk, args[0].span, name);
                    let gv = self.check_expr(&args[1], Some(&Ty::Json), Need::Own);
                    self.unify(&Ty::Json, &gv, args[1].span, name);
                }
                Ty::Unit
            }
            "push" => {
                if self.expect_args(args, 1, span, name) {
                    let gv = self.check_expr(&args[0], Some(&Ty::Json), Need::Own);
                    self.unify(&Ty::Json, &gv, args[0].span, name);
                }
                Ty::Unit
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn option_of(&self, inner: Ty) -> Ty {
        Ty::Named {
            path: vec!["Option".into()],
            args: vec![inner],
        }
    }

    fn handle_method(
        &mut self,
        inner: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        if name != "join" {
            return None;
        }
        self.reborrow(recv, Need::Own);
        self.expect_args(args, 0, span, name);
        Some(inner.clone())
    }

    fn sender_method(
        &mut self,
        elem: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        if name != "send" {
            return None;
        }
        self.reborrow(recv, Need::R);
        if self.expect_args(args, 1, span, name) {
            let hint = if *elem == Ty::Infer { None } else { Some(elem) };
            let got = self.check_expr(&args[0], hint, Need::Own);
            self.unify(elem, &got, args[0].span, name);
        }
        Some(Ty::Bool)
    }

    fn receiver_method(
        &mut self,
        elem: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "recv" | "try_recv" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(self.option_of(elem.clone()))
            }
            "recv_timeout" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Some(self.option_of(elem.clone()))
            }
            _ => None,
        }
    }

    fn tcp_listener_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "accept" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["TcpStream".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                ))
            }
            "local_addr" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
            }
            _ => None,
        }
    }

    fn tcp_stream_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "write" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            "read_line" | "read_all" | "peer_addr" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
            }
            "set_read_timeout" | "set_write_timeout" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            _ => None,
        }
    }

    fn udp_socket_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "local_addr" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
            }
            "send_to" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 2, span, name) {
                    let d = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &d, args[0].span, name);
                    let a = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[1].span, name);
                }
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            "recv_from" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(
                    Box::new(Ty::Tuple(vec![Ty::String, Ty::String])),
                    Box::new(Ty::String),
                ))
            }
            _ => None,
        }
    }

    fn http_response_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "status" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Int)
            }
            "body" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::String)
            }
            "header" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Some(self.option_of(Ty::String))
            }
            _ => None,
        }
    }

    fn http_request_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "method" | "path" | "query" | "body" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::String)
            }
            "header" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Some(self.option_of(Ty::String))
            }
            _ => None,
        }
    }

    fn child_method(&mut self, recv: &Expr, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        match name {
            "pid" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Int)
            }
            "wait" | "kill" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            "stdout_read" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
            }
            "stdin_write" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            _ => None,
        }
    }

    fn mutex_method(
        &mut self,
        inner: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "lock_get" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                self.mark_clone_ty(inner);
                Some(inner.clone())
            }
            "lock_set" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(inner), Need::Own);
                    self.unify(inner, &got, args[0].span, name);
                }
                Some(Ty::Unit)
            }
            "clone" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(named1("Mutex", inner.clone()))
            }
            _ => None,
        }
    }

    fn atomic_int_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "load" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Int)
            }
            "store" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Some(Ty::Unit)
            }
            "fetch_add" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Some(Ty::Int)
            }
            "clone" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Named {
                    path: vec!["AtomicInt".into()],
                    args: vec![],
                })
            }
            _ => None,
        }
    }

    /// Resolves a method call: stdlib types first, then bounded generic traits, then inherent `impl`s.
    #[allow(clippy::too_many_arguments)]
    fn check_method(
        &mut self,
        base: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        arg_names: &[Option<String>],
        span: Span,
        callee_id: u32,
        call_id: u32,
    ) -> Ty {
        if let Some(ty) = self.std_method(base, recv, name, args, span) {
            self.reject_named_args(arg_names, span);
            self.exprs.insert(callee_id, ty.clone());
            return ty;
        }
        if let Ty::Dyn(tr_name) = base {
            if let Some(tr) = self
                .index
                .traits
                .iter()
                .find(|t| t.path.last().map(String::as_str) == Some(tr_name.as_str()))
            {
                if let Some(m) = tr
                    .fns
                    .iter()
                    .find(|f| f.path.last().map(String::as_str) == Some(name))
                    .cloned()
                {
                    let self_mode = m.params.first().map(|p| p.mode).unwrap_or(Mode::R);
                    let need = match self_mode {
                        Mode::W => Need::W,
                        Mode::Own => Need::Own,
                        Mode::R => Need::R,
                    };
                    self.reborrow(recv, need);
                    let rest: Vec<ParamInfo> = m.params.iter().skip(1).cloned().collect();
                    let dummy = FuncInfo {
                        path: m.path.clone(),
                        generics: m.generics.clone(),
                        generic_bounds: m.generic_bounds.clone(),
                        params: rest,
                        ret: m.ret.clone(),
                        abi: None,
                        extern_paths: vec![],
                        is_trait: true,
                        test: false,
                        is_pub: false,
                        body: None,
                        fact: m.fact,
                    };
                    let ret = if let Some(resolved) =
                        self.resolve_call_args(&dummy, args, arg_names, span)
                    {
                        let subst = self.infer_call_resolved(&dummy, &resolved, span);
                        self.resolved_calls
                            .insert(call_id, resolved.into_iter().map(|(e, _)| e).collect());
                        apply(&m.ret, &subst)
                    } else {
                        m.ret.clone()
                    };
                    self.trait_calls.insert(call_id, m);
                    self.exprs.insert(callee_id, ret.clone());
                    return ret;
                }
            }
        }
        if let Ty::Param(tvar) = base {
            let bounds: Vec<String> = self
                .generic_bounds
                .iter()
                .find(|(n, _)| n == tvar)
                .map(|(_, bs)| bs.clone())
                .unwrap_or_default();
            for b in bounds {
                if let Some(tr) = self
                    .index
                    .traits
                    .iter()
                    .find(|t| t.path.last().map(String::as_str) == Some(b.as_str()))
                {
                    if let Some(m) = tr
                        .fns
                        .iter()
                        .find(|f| f.path.last().map(String::as_str) == Some(name))
                        .cloned()
                    {
                        let self_mode = m.params.first().map(|p| p.mode).unwrap_or(Mode::R);
                        let need = match self_mode {
                            Mode::W => Need::W,
                            Mode::Own => Need::Own,
                            Mode::R => Need::R,
                        };
                        self.reborrow(recv, need);
                        let rest: Vec<ParamInfo> = m.params.iter().skip(1).cloned().collect();
                        let dummy = FuncInfo {
                            path: m.path.clone(),
                            generics: m.generics.clone(),
                            generic_bounds: m.generic_bounds.clone(),
                            params: rest,
                            ret: m.ret.clone(),
                            abi: None,
                            extern_paths: vec![],
                            is_trait: true,
                            test: false,
                            is_pub: false,
                            body: None,
                            fact: m.fact,
                        };
                        let ret = if let Some(resolved) =
                            self.resolve_call_args(&dummy, args, arg_names, span)
                        {
                            let subst = self.infer_call_resolved(&dummy, &resolved, span);
                            self.resolved_calls
                                .insert(call_id, resolved.into_iter().map(|(e, _)| e).collect());
                            apply(&m.ret, &subst)
                        } else {
                            m.ret.clone()
                        };
                        self.trait_calls.insert(call_id, m);
                        self.exprs.insert(callee_id, ret.clone());
                        return ret;
                    }
                }
            }
        }
        if let Ty::Named { .. }
        | Ty::Int
        | Ty::Long
        | Ty::Uint
        | Ty::Ulong
        | Ty::Byte
        | Ty::Bool
        | Ty::Float
        | Ty::String = base
        {
            let tname = ty_impl_key(base);
            if let Some(func) = self
                .index
                .funcs
                .iter()
                .find(|f| {
                    f.path.len() >= 2
                        && f.path[f.path.len() - 2] == tname
                        && f.path.last().map(String::as_str) == Some(name)
                })
                .cloned()
            {
                let self_mode = func.params.first().map(|p| p.mode).unwrap_or(Mode::R);
                let need = match self_mode {
                    Mode::W => Need::W,
                    Mode::Own => Need::Own,
                    Mode::R => Need::R,
                };
                self.reborrow(recv, need);
                let rest: Vec<ParamInfo> = func.params.iter().skip(1).cloned().collect();
                let dummy = FuncInfo {
                    path: func.path.clone(),
                    generics: func.generics.clone(),
                    generic_bounds: func.generic_bounds.clone(),
                    params: rest,
                    ret: func.ret.clone(),
                    abi: None,
                    extern_paths: vec![],
                    is_trait: func.is_trait,
                    test: false,
                    is_pub: func.is_pub,
                    body: None,
                    fact: func.fact,
                };
                let ret =
                    if let Some(resolved) = self.resolve_call_args(&dummy, args, arg_names, span) {
                        let subst = self.infer_call_resolved(&dummy, &resolved, span);
                        self.resolved_calls
                            .insert(call_id, resolved.into_iter().map(|(e, _)| e).collect());
                        apply(&func.ret, &subst)
                    } else {
                        func.ret.clone()
                    };
                self.exprs.insert(callee_id, ret.clone());
                return ret;
            }
        }
        let guess = self.nearest_method(base, name);
        self.err_fix(span, "E_UNDEF", format!("no method {name}"), guess);
        Ty::Unit
    }

    fn nearest_method(&self, base: &Ty, name: &str) -> Option<String> {
        let mut cands = std_methods(base);
        if cands.is_empty() {
            if let Ty::Named { path, .. } = base {
                if let Some(tname) = path.last() {
                    cands = self
                        .index
                        .funcs
                        .iter()
                        .filter(|f| f.path.len() >= 2 && f.path[f.path.len() - 2] == *tname)
                        .filter_map(|f| f.path.last().map(String::as_str))
                        .collect();
                }
            }
        }
        cands.sort_unstable();
        nearest_in(cands, name)
    }

    // Re-applies the method's actual receiver mode (`R`, `W`, or `Own`) after typing the receiver.
    fn reborrow(&mut self, recv: &Expr, need: Need) {
        if let ExprKind::Path(p) = &recv.kind {
            if p.segs.len() == 1 {
                self.touch(&p.segs[0].name, need, recv.span);
            }
        }
    }

    // ============================================================================
    //  STRUCTS, PATTERNS & PLACES — literals, match arms, indexing, and field access
    // ============================================================================

    fn expr_is_borrowed_place(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Path(p) if p.segs.len() == 1 => self
                .lookup_local(&p.segs[0].name)
                .is_some_and(|l| matches!(l.mode, Mode::R | Mode::W)),
            ExprKind::Field { expr, .. } | ExprKind::Index { expr, .. } => {
                self.expr_is_borrowed_place(expr)
            }
            _ => false,
        }
    }

    fn check_struct(
        &mut self,
        path: &Path,
        fields: &[(String, Expr)],
        base: Option<&Expr>,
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
        let info = &self.index.structs[id];
        let ty = Ty::Named {
            path: info.path.clone(),
            args: vec![],
        };
        for (fname, fexpr) in fields {
            if !info.fields.iter().any(|(n, _)| n == fname) {
                self.check_expr(fexpr, None, Need::Own);
                self.err(
                    fexpr.span,
                    "E_TYPE",
                    format!("{} has no field {fname}", ty.korr()),
                );
            }
        }
        for (fname, fty) in &info.fields {
            match fields.iter().find(|(n, _)| n == fname) {
                Some((_, e)) => {
                    let got = self.check_expr(e, Some(fty), Need::Own);
                    self.unify(fty, &got, e.span, "field");
                }
                None if base.is_none() => {
                    self.err(span, "E_TYPE", format!("missing field {fname}"))
                }
                None => {}
            }
        }
        if let Some(base_expr) = base {
            let borrowed = self.expr_is_borrowed_place(base_expr);
            let got = self.check_expr(
                base_expr,
                Some(&ty),
                if borrowed { Need::R } else { Need::Own },
            );
            self.unify(&ty, &got, base_expr.span, "struct update");
            if (borrowed || matches!(base_expr.kind, ExprKind::Index { .. }))
                && !self.index.is_copy(&ty)
            {
                self.mark_clone_ty(&ty);
            }
        }
        ty
    }

    /// Checks a `match`, preserving `Mode::R` bindings when matching on a borrowed local.
    fn check_match(&mut self, expr: &Expr, arms: &[Arm], expected: Option<&Ty>) -> Ty {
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

    fn bind_pat(&mut self, pat: &Pat, ty: &Ty) {
        self.bind_pat_mode(pat, ty, false, Mode::Own);
    }

    fn bind_pat_mut(&mut self, pat: &Pat, ty: &Ty, mutbl: bool) {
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

    fn refine_local(&mut self, expr: &Expr, new_ty: Ty) {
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

    fn check_index(&mut self, expr: &Expr, index: &Expr, need: Need, span: Span) -> Ty {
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

    fn field_ty(&mut self, base: &Ty, name: &str, span: Span) -> Ty {
        let Ty::Named { path, args } = base else {
            self.err(
                span,
                "E_TYPE",
                format!("{} has no field {name}", base.korr()),
            );
            return Ty::Unit;
        };
        let Some(s) = self
            .index
            .structs
            .iter()
            .find(|s| &s.path == path || s.path.last() == path.last())
        else {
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

    fn assign_place_hint(&self, place: &Expr) -> Option<Ty> {
        match &place.kind {
            ExprKind::Path(p) if p.segs.len() == 1 => {
                self.lookup_local(&p.segs[0].name).map(|l| l.ty.clone())
            }
            ExprKind::Field { expr, name, .. } => {
                let base = self.assign_place_hint(expr)?;
                let Ty::Named { path, args } = base else {
                    return None;
                };
                let s = self
                    .index
                    .structs
                    .iter()
                    .find(|s| s.path == path || s.path.last() == path.last())?;
                let map = subst_map(&s.generics, &args);
                s.fields
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, t)| apply(t, &map))
            }
            ExprKind::Index { expr, .. } => match self.assign_place_hint(expr)? {
                Ty::Vec(inner) | Ty::Array(inner, _) => Some(*inner),
                _ => None,
            },
            _ => None,
        }
    }

    /// Validates the LHS of an assignment (mutability, non-const, writable place).
    fn check_place_write(&mut self, place: &Expr) -> Ty {
        match &place.kind {
            ExprKind::Path(p) if p.segs.len() == 1 => {
                let name = &p.segs[0].name;
                if self.lookup_local(name).is_none() {
                    let names = vec![name.clone()];
                    if matches!(
                        lookup_any(self.index, &self.index.root, &self.mod_path, &names),
                        Some(Found::Const(_))
                    ) {
                        self.err(
                            place.span,
                            "E_MODE",
                            format!("cannot assign to constant {name}"),
                        );
                        return Ty::Unit;
                    }
                }
                if let Some(loc) = self.lookup_local(name) {
                    self.place_mode.insert(place.id, loc.mode);
                }
                self.ensure_mut(name, place.span);
                self.touch(name, Need::W, place.span)
            }
            ExprKind::Field { expr, name, at } => {
                self.ensure_base_mut(expr, place.span);
                let base = self.check_expr(expr, None, Need::R);
                let ty = self.field_ty(&base, name, *at);
                self.note_field(&base, name, *at, &ty);
                ty
            }
            ExprKind::Index { expr, index } => {
                self.ensure_base_mut(expr, place.span);
                self.check_index(expr, index, Need::W, place.span)
            }
            _ => {
                self.err(
                    place.span,
                    "E_TYPE",
                    "cannot assign to this expression".into(),
                );
                Ty::Unit
            }
        }
    }

    fn ensure_mut(&mut self, name: &str, span: Span) {
        let Some(loc) = self.lookup_local(name) else {
            return;
        };
        if loc.is_const {
            self.err(span, "E_MODE", format!("cannot assign to constant {name}"));
            return;
        }
        if loc.mode != Mode::W && !loc.mutbl {
            self.err_fix(
                span,
                "E_MODE",
                format!("{name} is not mutable"),
                Some("mut".into()),
            );
        }
    }

    fn ensure_base_mut(&mut self, expr: &Expr, span: Span) {
        if let ExprKind::Path(p) = &expr.kind {
            if p.segs.len() == 1 {
                self.ensure_mut(&p.segs[0].name, span);
            }
        } else if let ExprKind::Field { expr, .. } = &expr.kind {
            self.ensure_base_mut(expr, span);
        }
    }

    // ============================================================================
    //  OWNERSHIP & MODE CHECKING — move tracking, r/w loans, and branch merges
    // ============================================================================

    /// The heart of Korr's mode/borrow checker: validates a local access against `need`
    /// (`Read`, `Own`, `R`, `W`), enforces r/w loan exclusivity, and marks non-Copy moves.
    fn touch(&mut self, name: &str, mut need: Need, span: Span) -> Ty {
        // Inside a closure, outer-scope locals inherit the closure's capture mode (`Own` or `R`).
        if let Some(cap) = self.capture {
            if let Some(at) = self.scopes.iter().rposition(|s| s.contains_key(name)) {
                if at + 1 < self.scopes.len() {
                    need = cap;
                }
            }
        }
        let Some((moved, ty, mode, fact, is_const)) = self
            .lookup_local(name)
            .map(|loc| (loc.moved, loc.ty.clone(), loc.mode, loc.fact, loc.is_const))
        else {
            self.err_fix(
                span,
                "E_UNDEF",
                format!("undefined name {name}"),
                nearest(&self.scopes, name),
            );
            return Ty::Unit;
        };
        self.note_use(span, fact, &ty, Some(mode));
        if is_const {
            if matches!(need, Need::W) {
                self.err(span, "E_MODE", format!("cannot assign to constant {name}"));
            }
            return ty;
        }
        if moved {
            self.err(span, "E_MOVED", format!("use of moved value {name}"));
            return ty;
        }
        let copy = self.index.is_copy(&ty);
        match need {
            Need::Read => {
                if !copy && mode != Mode::Own {
                    let loan = if mode == Mode::W {
                        "w borrow"
                    } else {
                        "r borrow"
                    };
                    self.err(span, "E_MODE", format!("cannot move out of {loan} {name}"));
                } else if !copy {
                    self.mark_moved(name);
                }
            }
            Need::Own => {
                if !copy && mode == Mode::W {
                    self.err(
                        span,
                        "E_MODE",
                        format!("cannot move out of w borrow {name}"),
                    );
                } else if !copy && mode == Mode::R {
                    self.err_fix(
                        span,
                        "E_MODE",
                        format!("cannot move out of r borrow {name}"),
                        Some("r".into()),
                    );
                } else if !copy {
                    if self.loans_w.iter().any(|n| n == name)
                        || self.loans_r.iter().any(|n| n == name)
                    {
                        self.err(
                            span,
                            "E_BORROW",
                            format!("cannot move {name} while borrowed"),
                        );
                    }
                    self.mark_moved(name);
                }
            }
            Need::R => {
                if self.loans_w.iter().any(|n| n == name) {
                    self.err(
                        span,
                        "E_BORROW",
                        format!("cannot borrow {name} as r while borrowed as w"),
                    );
                } else if !copy {
                    self.loans_r.push(name.to_string());
                }
            }
            Need::W => {
                if self.loans_w.iter().any(|n| n == name) || self.loans_r.iter().any(|n| n == name)
                {
                    self.err(
                        span,
                        "E_BORROW",
                        format!("cannot borrow {name} as w while borrowed"),
                    );
                } else if mode != Mode::W && !self.lookup_local(name).is_some_and(|l| l.mutbl) {
                    self.err_fix(
                        span,
                        "E_MODE",
                        format!("{name} is not mutable"),
                        Some("mut".into()),
                    );
                } else {
                    self.loans_w.push(name.to_string());
                }
            }
        }
        ty
    }

    fn moved_set(&self) -> Vec<(usize, String)> {
        let mut out = Vec::new();
        for (i, sc) in self.scopes.iter().enumerate() {
            for (n, l) in sc {
                if l.moved {
                    out.push((i, n.clone()));
                }
            }
        }
        out
    }

    fn union_moved(&mut self, other: &[(usize, String)]) {
        let mut all = self.moved_set();
        all.extend(other.iter().cloned());
        self.set_moved(&all);
    }

    fn set_moved(&mut self, set: &[(usize, String)]) {
        for (i, sc) in self.scopes.iter_mut().enumerate() {
            for (n, l) in sc.iter_mut() {
                l.moved = set.iter().any(|(j, m)| *j == i && m == n);
            }
        }
    }

    fn mark_moved(&mut self, name: &str) {
        if let Some(loc) = self.lookup_local_mut(name) {
            loc.moved = true;
        }
    }

    fn lookup_local(&self, name: &str) -> Option<&Local> {
        for scope in self.scopes.iter().rev() {
            if let Some(l) = scope.get(name) {
                return Some(l);
            }
        }
        None
    }

    fn lookup_local_mut(&mut self, name: &str) -> Option<&mut Local> {
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                return scope.get_mut(name);
            }
        }
        None
    }

    // ============================================================================
    //  UNIFICATION, SCOPES & DIAGNOSTICS — type matching, LSP facts, error helpers
    // ============================================================================

    fn has_infer(ty: &Ty) -> bool {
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

    /// Structural type compatibility check (handles `Never`, `Infer`, and generic `Param`).
    fn ty_matches(want: &Ty, got: &Ty) -> bool {
        if *got == Ty::Never || *want == Ty::Never || want == got {
            return true;
        }
        if matches!(want, Ty::Param(_) | Ty::Infer) || matches!(got, Ty::Param(_) | Ty::Infer) {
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

    fn validate_ty(&mut self, ty: &Ty, span: Span) {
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
            Ty::Named { args, .. } => {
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

    fn coerce_dyn(&mut self, expr: &Expr, got: &Ty, tr: &str, span: Span, need: Need) {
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

    fn unify(&mut self, want: &Ty, got: &Ty, span: Span, _what: &str) {
        if Self::ty_matches(want, got) {
            return;
        }
        self.err(
            span,
            "E_TYPE",
            format!("expected {}, found {}", want.korr(), got.korr()),
        );
    }

    fn mark(&mut self, span: Span) {
        if span.line > 0 {
            self.last_line = span.line;
            self.last_col = span.col;
        }
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.scope_facts.push(Vec::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
        self.seal_frame();
    }

    /// Stamps `scope_end_line` on all definitions in the popped frame so LSP hover/completion knows their lifetime.
    fn seal_frame(&mut self) {
        let line = self.last_line;
        let Some(ids) = self.scope_facts.pop() else {
            return;
        };
        for id in ids {
            if let Some(fact) = self.facts.get_mut(id as usize) {
                if fact.is_def {
                    fact.scope_end_line = line;
                    fact.scope_end_col = u32::MAX;
                }
            }
        }
    }

    fn close_scopes(&mut self) {
        while !self.scope_facts.is_empty() {
            self.seal_frame();
        }
        self.scopes.clear();
    }

    fn push_def(
        &mut self,
        name: &str,
        span: Span,
        ty_text: &str,
        mode: Option<Mode>,
        kind: u8,
        hover: String,
    ) -> u32 {
        let file = self.file.clone();
        push_fact(
            &mut self.facts,
            name,
            &file,
            span,
            ty_text,
            mode,
            kind,
            hover,
            "",
            false,
        )
    }

    fn track(&mut self, fact: u32) {
        if fact == u32::MAX {
            return;
        }
        if let Some(frame) = self.scope_facts.last_mut() {
            frame.push(fact);
        }
    }

    fn bind_local(&mut self, name: &str, ty: Ty, mode: Mode, mutbl: bool, span: Span) {
        let hover = format!("{name}: {}", ty.korr());
        let ty_text = ty.korr();
        let fact = self.push_def(name, span, &ty_text, Some(mode), F_LOCAL, hover);
        self.track(fact);
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.to_string(),
                Local {
                    ty,
                    mode,
                    mutbl,
                    moved: false,
                    is_const: false,
                    const_ref: None,
                    fact,
                },
            );
        }
    }

    fn bind_const_local(&mut self, name: &str, ty: Ty, span: Span, const_ref: ConstRef) {
        let ty_text = ty.korr();
        let hover = format!("const {name}: {ty_text}");
        let fact = self.push_def(name, span, &ty_text, None, F_CONST, hover);
        self.track(fact);
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.to_string(),
                Local {
                    ty,
                    mode: Mode::Own,
                    mutbl: false,
                    moved: false,
                    is_const: true,
                    const_ref: Some(const_ref),
                    fact,
                },
            );
        }
    }

    fn bind_existing(&mut self, name: &str, ty: Ty, mode: Mode, mutbl: bool, fact: u32) {
        self.track(fact);
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                name.to_string(),
                Local {
                    ty,
                    mode,
                    mutbl,
                    moved: false,
                    is_const: false,
                    const_ref: None,
                    fact,
                },
            );
        }
    }

    fn mark_debug_ty(&mut self, ty: &Ty) {
        mark_ty_set(self.index, ty, &mut self.debug_types);
    }

    fn mark_clone_ty(&mut self, ty: &Ty) {
        mark_ty_set(self.index, ty, &mut self.clone_types);
    }

    fn mark_display_ty(&mut self, ty: &Ty) {
        if let Ty::Named { path, .. } = ty {
            if let Some(canon_path) = self.user_struct_or_enum_path(path) {
                self.display_types.insert(canon_path.clone());
                if !self.index.has_display(&canon_path) {
                    mark_ty_set(self.index, ty, &mut self.debug_types);
                }
            }
        }
    }

    fn collect_union_member_types(&mut self) {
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

    fn scan_for_unions(&mut self, ty: &Ty) {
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

    fn note_use(&mut self, span: Span, fact: u32, ty: &Ty, mode: Option<Mode>) {
        if fact == u32::MAX || fact as usize >= self.facts.len() {
            return;
        }
        let (name, kind, hover, def, owner) = {
            let src = &self.facts[fact as usize];
            (
                src.name.clone(),
                src.kind,
                src.hover.clone(),
                src.def,
                src.owner.clone(),
            )
        };
        let end_col = span.col.saturating_add(name.chars().count() as u32);
        self.facts.push(Fact {
            name,
            file: self.file.clone(),
            line: span.line,
            col: span.col,
            end_col,
            ty_text: ty.korr(),
            mode,
            kind,
            hover,
            def,
            is_def: false,
            scope_end_line: 0,
            scope_end_col: 0,
            owner,
            test: false,
        });
    }

    fn note_method(&mut self, base: &Ty, name: &str, span: Span) {
        let found = if let Ty::Named { path, .. } = base {
            let tname = path.last().map(String::as_str).unwrap_or("");
            self.index
                .funcs
                .iter()
                .find(|func| {
                    func.path.len() >= 2
                        && func.path[func.path.len() - 2] == tname
                        && func.path.last().map(String::as_str) == Some(name)
                })
                .map(|func| func.fact)
        } else {
            None
        };
        if let Some(fact) = found {
            self.note_use(span, fact, &Ty::Unit, None);
            return;
        }
        self.note_builtin(name, span);
    }

    fn note_builtin(&mut self, name: &str, span: Span) {
        let fact = if let Some(id) = self.builtins.get(name).copied() {
            id
        } else {
            let hover = builtin_hover(name);
            let hover = if hover.is_empty() {
                name.to_string()
            } else {
                hover.to_string()
            };
            let id = push_fact(
                &mut self.facts,
                name,
                "",
                Span { line: 0, col: 0 },
                "",
                None,
                F_BUILTIN,
                hover,
                "",
                false,
            );
            self.builtins.insert(name.to_string(), id);
            id
        };
        self.note_use(span, fact, &Ty::Unit, None);
    }

    fn note_field(&mut self, base: &Ty, name: &str, span: Span, ty: &Ty) {
        let Ty::Named { path, .. } = base else {
            return;
        };
        let owner = path.join("::");
        let fact = self
            .facts
            .iter()
            .position(|f| f.is_def && f.kind == F_FIELD && f.name == name && f.owner == owner);
        if let Some(id) = fact {
            self.note_use(span, id as u32, ty, None);
        }
    }

    fn err(&mut self, span: Span, code: &'static str, message: String) {
        self.err_fix(span, code, message, None);
    }

    /// Records a diagnostic, deduplicating identical `(line, col, code)` errors from cascading checks.
    fn err_fix(&mut self, span: Span, code: &'static str, message: String, fix: Option<String>) {
        if self
            .errors
            .iter()
            .any(|e| e.line == span.line && e.col == span.col && e.code == code)
        {
            return;
        }
        self.errors.push(Diag {
            code,
            line: span.line,
            col: span.col,
            message,
            fix,
            file: self.file.clone(),
        });
    }
}

// ============================================================================
//  TYPE & SUBSTITUTION HELPERS — small utilities and literal coercion
// ============================================================================

fn bare_none(e: &Expr) -> bool {
    let ExprKind::Path(p) = &e.kind else {
        return false;
    };
    p.segs.last().is_some_and(|s| s.name == "None") && p.segs.iter().all(|s| s.tys.is_empty())
}

fn named1(name: &str, arg: Ty) -> Ty {
    Ty::Named {
        path: vec![name.to_string()],
        args: vec![arg],
    }
}

fn channel_ty(inner: Ty) -> Ty {
    Ty::Tuple(vec![
        named1("Sender", inner.clone()),
        named1("Receiver", inner),
    ])
}

fn named_arg(ty: &Ty, name: &str) -> Option<Ty> {
    let Ty::Named { path, args } = ty else {
        return None;
    };
    if path.last().map(String::as_str) != Some(name) || args.len() != 1 {
        return None;
    }
    args.first().cloned()
}

fn bind_subst(param: &Ty, got: &Ty, subst: &mut HashMap<String, Ty>) {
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

fn lit_fits(n: i64, ty: &Ty) -> bool {
    match ty {
        Ty::Byte => (0..=255).contains(&n),
        Ty::Int => (i32::MIN as i64) <= n && n <= (i32::MAX as i64),
        Ty::Uint => n >= 0 && n <= (u32::MAX as i64),
        Ty::Ulong => n >= 0,
        Ty::Long | Ty::Float => true,
        _ => (i32::MIN as i64) <= n && n <= (i32::MAX as i64),
    }
}

fn coerce_lit(expected: Option<&Ty>) -> Ty {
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
    fn fn_matches(a: &[Ty], ar: &Ty, b: &[Ty], br: &Ty) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(x, y)| Self::ty_matches(x, y))
            && Self::ty_matches(ar, br)
    }
}
