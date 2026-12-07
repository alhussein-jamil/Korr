//! Front end: parse, check, emit Rust, run Tier 1 Cranelift JIT tests.

mod ast;
mod check;
mod diag;
mod emit;
mod ide;
mod jit;
mod lex;
mod parse;

use std::collections::HashMap;

use check::check_source;
pub use diag::span_before;
use diag::to_json;

fn checked_with(entry: &str, files: &[(&str, &str)]) -> check::Checked {
    let map: HashMap<&str, &str> = files.iter().copied().collect();
    check_source(entry, &|name| map.get(name).map(|src| (*src).to_string()))
}

pub fn diagnostics_json(src: &str) -> String {
    to_json(&check_source(src, &|_| None).errors)
}

pub fn diagnostics_project(entry: &str, files: &[(&str, &str)]) -> String {
    to_json(&checked_with(entry, files).errors)
}

pub fn emit_rust(src: &str) -> Result<String, String> {
    let checked = check_source(src, &|_| None);
    emit::emit_checked(&checked)
}

pub fn emit_units(entry: &str, files: &[(&str, &str)]) -> Result<Vec<(String, String)>, String> {
    emit::emit_units(&checked_with(entry, files))
}

pub fn jit_tests(src: &str) -> Result<(), String> {
    jit_tests_only(src, None)
}

pub fn jit_tests_only(src: &str, only: Option<&str>) -> Result<(), String> {
    let checked = check_source(src, &|_| None);
    jit::run_tests(&checked, only)
}

pub fn jit_project(entry: &str, files: &[(&str, &str)]) -> Result<(), String> {
    jit_project_only(entry, files, None)
}

pub fn jit_project_only(
    entry: &str,
    files: &[(&str, &str)],
    only: Option<&str>,
) -> Result<(), String> {
    jit::run_tests(&checked_with(entry, files), only)
}

pub use ide::{
    format_source, IdeCompletion, IdeError, IdeFold, IdeHint, IdeLens, IdePos, IdeSession, IdeSig,
    IdeSymbol, IdeToken, TOKEN_TYPES,
};
