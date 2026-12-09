//! Front end: parse, check, emit Rust, run Tier 1 Cranelift JIT tests.

// ============================================================================
//  COMPILER PIPELINE MODULES — front-end stages, in roughly execution order
// ============================================================================

mod ast;
mod check;
mod diag;
mod emit;
mod ide;
mod import;
mod jit;
mod lex;
mod parse;

use std::collections::HashMap;

use check::check_source;
pub use diag::span_before;
use diag::to_json;
pub use import::{import_rust, ImportDiagnostic};

// ============================================================================
//  INTERNAL HELPERS — project wiring
// ============================================================================

// Packages an in-memory `(name, source)` slice into a resolver closure so the
// checker can pull in `mod foo` files without touching the filesystem.
fn checked_with(entry: &str, files: &[(&str, &str)]) -> check::Checked {
    let map: HashMap<&str, &str> = files.iter().copied().collect();
    check_source(entry, &|name| map.get(name).map(|src| (*src).to_string()))
}

/// Maximum nesting of a project's module tree, including file-backed modules.
pub const MAX_MODULE_DEPTH: usize = 64;

/// Relative, slash-delimited paths of external `mod` declarations in a source file.
/// Inline modules contribute their names as path prefixes.
pub fn module_dependencies(src: &str) -> Vec<String> {
    fn collect(items: &[ast::Item], prefix: &str, paths: &mut Vec<String>) {
        for item in items {
            if let ast::Item::Mod(module) = item {
                let key = if prefix.is_empty() {
                    module.name.clone()
                } else {
                    format!("{prefix}/{}", module.name)
                };
                if let Some(nested) = &module.items {
                    collect(nested, &key, paths);
                } else {
                    paths.push(key);
                }
            }
        }
    }

    let parsed = parse::parse(src);
    let mut paths = Vec::new();
    if parsed.errors.is_empty() {
        collect(&parsed.program.items, "", &mut paths);
    }
    paths
}

// ============================================================================
//  PUBLIC API — diagnostics, Rust codegen, and Cranelift JIT execution
// ============================================================================

/// Single-file diagnostics as a JSON blob.
pub fn diagnostics_json(src: &str) -> String {
    to_json(&check_source(src, &|_| None).errors)
}

/// Multi-file diagnostics as a JSON blob.
pub fn diagnostics_project(entry: &str, files: &[(&str, &str)]) -> String {
    to_json(&checked_with(entry, files).errors)
}

/// Compile a single Korr source string down to Rust source.
pub fn emit_rust(src: &str) -> Result<String, String> {
    let checked = check_source(src, &|_| None);
    emit::emit_checked(&checked)
}

/// Compile a multi-file project into `(module_name, rust_source)` pairs.
pub fn emit_units(entry: &str, files: &[(&str, &str)]) -> Result<Vec<(String, String)>, String> {
    emit::emit_units(&checked_with(entry, files))
}

/// Run all `@test` functions in a single file via the Cranelift JIT.
pub fn jit_tests(src: &str) -> Result<(), String> {
    jit_tests_only(src, None)
}

/// Run `@test` functions in a single file, optionally filtering by name.
pub fn jit_tests_only(src: &str, only: Option<&str>) -> Result<(), String> {
    let checked = check_source(src, &|_| None);
    jit::run_tests(&checked, only)
}

/// Run all `@test` functions across a multi-file project via Cranelift JIT.
pub fn jit_project(entry: &str, files: &[(&str, &str)]) -> Result<(), String> {
    jit_project_only(entry, files, None)
}

/// Run `@test` functions across a multi-file project, optionally filtered.
pub fn jit_project_only(
    entry: &str,
    files: &[(&str, &str)],
    only: Option<&str>,
) -> Result<(), String> {
    jit::run_tests(&checked_with(entry, files), only)
}

// ============================================================================
//  IDE SURFACE — LSP-style queries and formatting re-exported for tooling
// ============================================================================

pub use ide::{
    format_source, IdeCompletion, IdeError, IdeFold, IdeHint, IdeLens, IdePos, IdeSession, IdeSig,
    IdeSymbol, IdeToken, TOKEN_TYPES,
};
