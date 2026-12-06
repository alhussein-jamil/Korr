//! Front end: parse, check, emit Rust, run Tier 1 tests.

mod ast;
mod check;
mod diag;
mod emit;
mod jit;
mod lex;
mod parse;

use std::collections::HashMap;

pub use check::check_source;
use check::Checked;
use diag::to_json;

pub fn diagnostics_json(src: &str) -> String {
    to_json(&check_source(src, &|_| None).errors)
}

pub fn diagnostics_project(entry: &str, files: &[(&str, &str)]) -> String {
    let map: HashMap<&str, &str> = files.iter().copied().collect();
    to_json(&check_source(entry, &|name| map.get(name).map(|s| (*s).to_string())).errors)
}

pub fn emit_rust(src: &str) -> Result<String, String> {
    let checked = check_source(src, &|_| None);
    emit::emit_checked(&checked)
}

pub fn emit_project(entry: &str, files: &[(&str, &str)]) -> Result<String, String> {
    let map: HashMap<&str, &str> = files.iter().copied().collect();
    let checked = check_source(entry, &|name| map.get(name).map(|s| (*s).to_string()));
    emit::emit_checked(&checked)
}

pub fn jit_tests(src: &str) -> Result<(), String> {
    let checked = check_source(src, &|_| None);
    jit::run_tests(&checked)
}

pub fn jit_project(entry: &str, files: &[(&str, &str)]) -> Result<(), String> {
    let map: HashMap<&str, &str> = files.iter().copied().collect();
    let checked = check_source(entry, &|name| map.get(name).map(|s| (*s).to_string()));
    jit::run_tests(&checked)
}

pub fn checked_ok(checked: &Checked) -> bool {
    checked.errors.is_empty()
}
