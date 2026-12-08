//! Types, name resolution, and mode checking.

use std::collections::HashMap;

use crate::ast::*;
use crate::diag::Diag;
use crate::parse::parse;

mod builtins;
mod expr;
mod facts;
mod index;
mod methods;
mod resolve;
mod stmt;
mod ty;

#[allow(unused_imports)]
pub(crate) use facts::{
    Checked, Fact, F_BUILTIN, F_CONST, F_ENUM, F_FIELD, F_FUNC, F_LOCAL, F_MODULE, F_PARAM,
    F_STRUCT, F_TRAIT, F_VARIANT,
};
#[allow(unused_imports)]
pub(crate) use index::{
    ConstInfo, ConstRef, EnumInfo, FuncInfo, ImplTraitInfo, Index, ParamInfo, StructInfo, TraitInfo,
};
#[allow(unused_imports)]
pub(crate) use resolve::{builtin_hover, fn_hover, mode_word, std_methods};
#[allow(unused_imports)]
pub(crate) use ty::{
    apply, canonical_union, is_const_primitive, ty_of, union_rust_name, union_variant_name, Ty,
    UnionLift,
};

use facts::stamp_items;
use index::{index_items, ModScope};
use resolve::resolve_imports;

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
//  CHECKER STATE & FUZZY SUGGESTIONS — Ck context, locals, and "did you mean?"
// ============================================================================

/// How an expression's value is being used — drives move vs. r/w borrow checking.
/// `Read` is for scalars/conditions; `R`, `W`, and `Own` correspond to Korr parameter modes.
#[derive(Clone, Copy)]
pub(super) enum Need {
    Read,
    R,
    W,
    Own,
}

pub(super) struct Local {
    pub(super) ty: Ty,
    pub(super) mode: Mode,
    pub(super) mutbl: bool,
    pub(super) moved: bool,
    pub(super) is_const: bool,
    pub(super) const_ref: Option<ConstRef>,
    pub(super) fact: u32,
}

/// Mutable typechecker state: symbol scopes, active r/w loans, diagnostics, and LSP facts.
pub(super) struct Ck<'a> {
    pub(super) index: &'a Index,
    pub(super) root_items: &'a [Item],
    pub(super) errors: Vec<Diag>,
    pub(super) exprs: HashMap<u32, Ty>,
    pub(super) place_mode: HashMap<u32, Mode>,
    pub(super) dropped: std::collections::HashSet<u32>,
    pub(super) resolved_consts: HashMap<u32, ConstRef>,
    pub(super) const_types: HashMap<Vec<String>, Ty>,
    pub(super) const_is_fn: std::collections::HashSet<u32>,
    pub(super) import_const_fns: std::collections::HashSet<Vec<String>>,
    pub(super) checking_consts: std::collections::HashSet<Vec<String>>,
    pub(super) resolved_calls: HashMap<u32, Vec<Expr>>,
    pub(super) trait_calls: HashMap<u32, FuncInfo>,
    pub(super) dyn_box: std::collections::HashSet<u32>,
    pub(super) dyn_box_traits: HashMap<u32, String>,
    pub(super) try_coerce: std::collections::HashSet<u32>,
    pub(super) try_union_lift: HashMap<u32, UnionLift>,
    pub(super) err_union_wrap: HashMap<u32, UnionLift>,
    pub(super) debug_types: std::collections::HashSet<Vec<String>>,
    pub(super) display_types: std::collections::HashSet<Vec<String>>,
    pub(super) clone_types: std::collections::HashSet<Vec<String>>,
    pub(super) union_types: std::collections::HashSet<Vec<String>>,
    pub(super) scopes: Vec<HashMap<String, Local>>,
    pub(super) loans_r: Vec<String>,
    pub(super) loans_w: Vec<String>,
    pub(super) ret: Ty,
    pub(super) generics: Vec<String>,
    pub(super) generic_bounds: Vec<(String, Vec<String>)>,
    pub(super) mod_path: Vec<String>,
    pub(super) loop_depth: u32,
    pub(super) unsafe_depth: usize,
    pub(super) capture: Option<Need>,
    pub(super) file: String,
    pub(super) facts: Vec<Fact>,
    pub(super) scope_facts: Vec<Vec<u32>>,
    pub(super) last_line: u32,
    pub(super) last_col: u32,
    pub(super) builtins: HashMap<String, u32>,
}
