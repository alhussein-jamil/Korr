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
    apply, bind_subst, canonical_union, is_const_primitive, ty_of, union_rust_name,
    union_variant_name, Ty, UnionLift,
};

use facts::stamp_items;
use index::{index_items, ModScope};
use resolve::resolve_imports;

// ============================================================================
//  CHECK ENTRYPOINT & MODULE LOADING — parse, load submodules, index, check
// ============================================================================

/// Front-to-back typechecking pipeline for a Korr source file.
/// Parses the root, lazily loads `mod foo` files, builds the symbol index,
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
            resolved_calls: HashMap::new(),
            resolved_funcs: HashMap::new(),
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
    fill_mods(&mut program.items, load, &mut errors, &[], &mut Vec::new());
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
            resolved_calls: HashMap::new(),
            resolved_funcs: HashMap::new(),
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
        checking_consts: std::collections::HashSet::new(),
        resolved_calls: HashMap::new(),
        resolved_funcs: HashMap::new(),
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
        resolved_calls,
        resolved_funcs,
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
        resolved_calls,
        resolved_funcs,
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

/// Loads external `mod foo` declarations and attributes diagnostics to their source.
fn fill_mods(
    items: &mut [Item],
    load: &dyn Fn(&str) -> Option<String>,
    errors: &mut Vec<Diag>,
    mod_prefix: &[String],
    ancestors: &mut Vec<String>,
) {
    for item in items {
        let Item::Mod(m) = item else { continue };
        let diagnostic = |code, message| Diag {
            code,
            line: m.span.line,
            col: m.span.col,
            message,
            fix: None,
            file: ancestors.last().cloned().unwrap_or_default(),
        };
        if mod_prefix.len() >= crate::MAX_MODULE_DEPTH {
            errors.push(diagnostic(
                "E_PARSE",
                format!("module nesting exceeds {} levels", crate::MAX_MODULE_DEPTH),
            ));
            continue;
        }
        let mut next_prefix = mod_prefix.to_vec();
        next_prefix.push(m.name.clone());
        if let Some(nested) = m.items.as_mut() {
            fill_mods(nested, load, errors, &next_prefix, ancestors);
            continue;
        }
        let qualified = next_prefix.join("/");
        let loaded = load(&qualified).map(|src| (qualified, src)).or_else(|| {
            if mod_prefix.is_empty() {
                None
            } else {
                load(&m.name).map(|src| (m.name.clone(), src))
            }
        });
        let Some((origin_key, src)) = loaded else {
            errors.push(diagnostic("E_UNDEF", format!("missing module {}", m.name)));
            continue;
        };
        if ancestors.contains(&origin_key) {
            errors.push(diagnostic(
                "E_UNDEF",
                format!("cyclic module reference to {origin_key}"),
            ));
            continue;
        }
        let mut parsed = parse(&src);
        if parsed.errors.is_empty() {
            ancestors.push(origin_key.clone());
            fill_mods(
                &mut parsed.program.items,
                load,
                errors,
                &next_prefix,
                ancestors,
            );
            ancestors.pop();
        } else {
            errors.extend(parsed.errors.into_iter().map(|mut err| {
                err.file.clone_from(&origin_key);
                err
            }));
        }
        m.origin = origin_key;
        m.items = Some(parsed.program.items);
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
    pub(super) checking_consts: std::collections::HashSet<Vec<String>>,
    pub(super) resolved_calls: HashMap<u32, Vec<Expr>>,
    pub(super) resolved_funcs: HashMap<u32, usize>,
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
