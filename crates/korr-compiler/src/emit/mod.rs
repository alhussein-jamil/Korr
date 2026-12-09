//! Lower checked Korr to Rust source.

mod expr;
mod items;
mod runtime;
mod stmt;

use std::collections::HashMap;

use crate::check::{Checked, FuncInfo, Ty};
use crate::diag::to_json;

use items::{emit_items, emit_unions};
use runtime::{PANIC_HOOK_PLACEHOLDER, PRELUDE};

// ============================================================================
//  EMITTER STATE & ENTRY POINTS — single-file vs split-crate output
// ============================================================================

// Tracks `r`-mode String/Vec parameters that were lowered to `&str` / `&[T]`
// so call sites and operators know not to tack on redundant `.as_str()` or `&`.
#[derive(Clone, Default)]
pub(super) struct EmitScope {
    pub(super) views: HashMap<String, Ty>,
    pub(super) generics: Vec<String>,
}

pub(super) fn path_in(path: &[String], scope: &[String]) -> String {
    if scope.is_empty() || path == ["Option"] {
        path.join("::")
    } else if path.starts_with(scope) && path.len() > scope.len() {
        path[scope.len()..].join("::")
    } else {
        format!("crate::{}", path.join("::"))
    }
}

// Line-oriented code buffer. Stashes Korr source spans in `pending` and flushes
// a `// korr:line:col` breadcrumb right before the next emitted line when enabled.
pub(super) struct Out {
    pub(super) buf: String,
    pub(super) level: usize,
    pub(super) pending: Option<(u32, u32)>,
    pub(super) spans: bool,
    pub(super) kr_file: String,
    pub(super) map: Vec<(u32, String, u32)>,
    hook_span: Option<(usize, usize)>,
}

impl Out {
    pub(super) fn new(spans: bool, kr_file: impl Into<String>) -> Self {
        Self {
            buf: String::new(),
            level: 0,
            pending: None,
            spans,
            kr_file: kr_file.into(),
            map: Vec::new(),
            hook_span: None,
        }
    }

    pub(super) fn next_line(&self) -> u32 {
        self.buf.bytes().filter(|&b| b == b'\n').count() as u32 + 1
    }

    pub(super) fn line(&mut self, text: &str) {
        let pending = self.pending.take();
        if let Some((line, col)) = pending {
            if self.spans {
                for _ in 0..self.level {
                    self.buf.push_str("    ");
                }
                self.buf.push_str(&format!("// korr:{line}:{col}\n"));
            }
        }
        if let Some((kr_line, _)) = pending {
            if kr_line > 0 {
                let rs_line = self.next_line();
                self.map.push((rs_line, self.kr_file.clone(), kr_line));
            }
        }
        for _ in 0..self.level {
            self.buf.push_str("    ");
        }
        self.buf.push_str(text);
        self.buf.push('\n');
    }

    pub(super) fn emit_panic_hook_placeholder(&mut self) {
        self.line(&format!(
            "korr_install_panic_hook({PANIC_HOOK_PLACEHOLDER});"
        ));
        if let Some(pos) = self.buf.rfind(PANIC_HOOK_PLACEHOLDER) {
            self.hook_span = Some((pos, pos + PANIC_HOOK_PLACEHOLDER.len()));
        }
    }

    fn finalize_panic_hook(&mut self, line_offset: u32) {
        let Some((start, end)) = self.hook_span.take() else {
            return;
        };
        let mut entries = String::from("&[");
        for (i, (rs_line, kr_file, kr_line)) in self.map.iter().enumerate() {
            if i > 0 {
                entries.push_str(", ");
            }
            entries.push_str(&format!(
                "({}, {kr_file:?}, {kr_line})",
                rs_line + line_offset
            ));
        }
        entries.push(']');
        self.buf.replace_range(start..end, &entries);
    }
}

pub(crate) fn emit_checked(checked: &Checked) -> Result<String, String> {
    if !checked.errors.is_empty() {
        return Err(to_json(&checked.errors));
    }
    let mut out = Out::new(false, "main.kr");
    let mut files = Vec::new();
    emit_unions(&mut out, checked);
    emit_items(
        &mut out,
        checked,
        &checked.program.items,
        &[],
        false,
        &mut files,
        "main.rs",
    );
    // Cheap heuristic: only glue the prelude onto single-file output if the
    // generated code actually touches a `korr_*` helper or `Korr*` runtime type.
    if out.buf.contains("korr_") || out.buf.contains("Korr") {
        let prelude_lines = PRELUDE.bytes().filter(|&b| b == b'\n').count() as u32;
        out.finalize_panic_hook(prelude_lines);
        Ok(format!("{PRELUDE}{}", out.buf))
    } else {
        Ok(out.buf)
    }
}

pub(crate) fn emit_units(checked: &Checked) -> Result<Vec<(String, String)>, String> {
    if !checked.errors.is_empty() {
        return Err(to_json(&checked.errors));
    }
    let mut files = Vec::new();
    let mut out = Out::new(true, "main.kr");
    out.line("mod korr_prelude;");
    out.line("#[allow(unused_imports)]");
    out.line("use korr_prelude::*;");
    emit_unions(&mut out, checked);
    emit_items(
        &mut out,
        checked,
        &checked.program.items,
        &[],
        true,
        &mut files,
        "main.rs",
    );
    out.finalize_panic_hook(0);
    files.push(("main.rs".into(), out.buf));
    files.insert(0, ("korr_prelude.rs".into(), PRELUDE.to_string()));
    Ok(files)
}

// ============================================================================
//  SHARED HELPERS — escaping, union qualification, and checked function lookup
// ============================================================================

pub(super) fn qualify_union_enum(name: &str, prefix: &[String]) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("crate::{name}")
    }
}

pub(super) fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out
}

impl Checked {
    pub(super) fn funcs_named(&self, names: &[String]) -> Option<&FuncInfo> {
        self.index.funcs.iter().find(|f| {
            if f.path == names {
                return true;
            }
            if f.abi.as_deref() == Some("Rust")
                && f.extern_paths.iter().any(|ep| ep.as_slice() == names)
            {
                return true;
            }
            if names.len() != 1 || f.path.last() != names.last() {
                return false;
            }
            let method = f.path.len() >= 2
                && (self
                    .index
                    .structs
                    .iter()
                    .any(|s| s.path.last() == f.path.get(f.path.len() - 2))
                    || self
                        .index
                        .enums
                        .iter()
                        .any(|e| e.path.last() == f.path.get(f.path.len() - 2)));
            !method
        })
    }
}
