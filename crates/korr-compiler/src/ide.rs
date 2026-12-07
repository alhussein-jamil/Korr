//! Editor queries over a checked program. Positions are 1-based, matching `Span`.
//! A column points at the character to the right of the cursor (`lsp character + 1`).

use std::collections::HashMap;

use crate::ast::*;
use crate::check::{
    self, builtin_hover, Fact, F_BUILTIN, F_CONST, F_ENUM, F_FIELD, F_FUNC, F_LOCAL, F_MODULE,
    F_PARAM, F_STRUCT, F_TRAIT, F_VARIANT,
};
use crate::lex::{self, Kind};

// ============================================================================
//  SEMANTIC TOKEN LEGEND & TABLES — LSP token types, keywords, and builtins
// ============================================================================

// Order here is the wire protocol contract: `IdeToken::ty` indexes into this slice.
pub const TOKEN_TYPES: &[&str] = &[
    "keyword",
    "string",
    "number",
    "comment",
    "operator",
    "function",
    "parameter",
    "variable",
    "type",
    "property",
    "enum",
    "enumMember",
    "method",
];

// Indices into `TOKEN_TYPES` — keep in lockstep with the slice above.
const KW: u32 = 0;
const STR: u32 = 1;
const NUM: u32 = 2;
const COM: u32 = 3;
const OP: u32 = 4;
const FN: u32 = 5;
const PARAM: u32 = 6;
const VAR: u32 = 7;
const TY: u32 = 8;
const PROP: u32 = 9;
const ENUM_TY: u32 = 10;
const ENUM_MEM: u32 = 11;
const METHOD: u32 = 12;

const KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "defer", "elif", "else", "enum", "extern", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "own", "pub", "r",
    "return", "select", "self", "struct", "trait", "true", "unsafe", "use", "w", "while",
];

const BUILTINS: &[&str] = &[
    "print",
    "println",
    "eprintln",
    "assert",
    "assert_eq",
    "arg",
    "args",
    "env",
    "read_string",
    "write_string",
    "read_bytes",
    "write_bytes",
    "read_line",
    "exists",
    "list_dir",
    "mkdir",
    "remove_file",
    "cwd",
    "time_ms",
    "sleep_ms",
    "exec",
    "to_string",
    "words",
    "keys",
    "bit_and",
    "bit_or",
    "bit_not",
    "json_parse",
    "json_stringify",
    "spawn",
    "channel",
    "tcp_listen",
    "tcp_connect",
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
    "exit",
];

// ============================================================================
//  PUBLIC IDE TYPES — wire structs returned to the LSP / editor frontend
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdePos {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub end_col: u32,
}

#[derive(Clone, Debug)]
pub struct IdeCompletion {
    pub label: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Debug)]
pub struct IdeSig {
    pub label: String,
    pub params: Vec<String>,
    pub active: u32,
}

#[derive(Clone, Debug)]
pub struct IdeSymbol {
    pub name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub children: Vec<IdeSymbol>,
}

#[derive(Clone, Debug)]
pub struct IdeToken {
    pub line: u32,
    pub col: u32,
    pub len: u32,
    pub ty: u32,
}

#[derive(Clone, Debug)]
pub struct IdeHint {
    pub line: u32,
    pub col: u32,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct IdeFold {
    pub start_line: u32,
    pub end_line: u32,
}

#[derive(Clone, Debug)]
pub struct IdeLens {
    pub name: String,
    pub line: u32,
    pub col: u32,
    pub end_col: u32,
}

#[derive(Clone, Debug)]
pub struct IdeError {
    pub file: String,
    pub code: String,
    pub line: u32,
    pub col: u32,
    pub end_col: u32,
    pub message: String,
    pub fix: Option<String>,
}

// ============================================================================
//  IDE SESSION — snapshot of a checked program ready for editor queries
// ============================================================================

pub struct IdeSession {
    checked: check::Checked,
    sources: HashMap<String, String>,
}

impl IdeSession {
    pub fn from_source(src: &str) -> Self {
        Self::from_project(src, &[])
    }

    // Type-check once, keep raw sources around for text-based completion & tokenizing.
    pub fn from_project(entry: &str, files: &[(&str, &str)]) -> Self {
        let map: HashMap<&str, &str> = files.iter().copied().collect();
        let checked =
            check::check_source(entry, &|name| map.get(name).map(|src| (*src).to_string()));
        let mut sources = HashMap::new();
        sources.insert(String::new(), entry.to_string());
        for (name, src) in files {
            sources.insert((*name).to_string(), (*src).to_string());
        }
        Self { checked, sources }
    }

    pub fn hover(&self, line: u32, col: u32) -> Option<String> {
        let fact = self.hit("", line, col)?;
        Some(display_fact(fact))
    }

    pub fn definition(&self, line: u32, col: u32) -> Option<IdePos> {
        let fact = self.hit("", line, col)?;
        let def = self.checked.facts.get(fact.def as usize)?;
        if !def.is_def || def.line == 0 || def.kind == F_BUILTIN {
            return None;
        }
        Some(pos_of(def))
    }

    pub fn references(&self, line: u32, col: u32) -> Vec<IdePos> {
        let Some(fact) = self.hit("", line, col) else {
            return Vec::new();
        };
        if self
            .checked
            .facts
            .get(fact.def as usize)
            .is_some_and(|d| d.kind == F_BUILTIN)
        {
            return Vec::new();
        }
        dedupe_pos(
            self.checked
                .facts
                .iter()
                .filter(|f| f.def == fact.def && f.line > 0)
                .map(pos_of),
        )
    }

    pub fn prepare_rename(&self, line: u32, col: u32) -> Option<IdePos> {
        let fact = self.hit("", line, col)?;
        let def = self.checked.facts.get(fact.def as usize)?;
        if !renameable(def) {
            return None;
        }
        Some(pos_of(fact))
    }

    pub fn rename(&self, line: u32, col: u32, new_name: &str) -> Option<Vec<IdePos>> {
        if !is_ident(new_name) {
            return None;
        }
        let fact = self.hit("", line, col)?;
        let def = self.checked.facts.get(fact.def as usize)?;
        if !renameable(def) {
            return None;
        }
        let mut edits = self.references(line, col);
        if edits.is_empty() {
            edits.push(pos_of(def));
        }
        // `new_name` was validated above; the caller applies the text replacement at each `IdePos`.
        let _ = new_name;
        Some(edits)
    }

    pub fn complete(&self, line: u32, col: u32) -> Vec<IdeCompletion> {
        let src = self.sources.get("").map(String::as_str).unwrap_or("");
        let (prefix, dot) = prefix_at(src, line, col);
        if dot {
            return self.field_complete(src, line, col, &prefix);
        }
        // If the file didn't even parse enough to produce facts, still offer keywords.
        if self.checked.facts.is_empty() {
            return keyword_complete(&prefix);
        }
        let mut out = Vec::new();
        for fact in &self.checked.facts {
            if !fact.is_def || fact.line == 0 || !fact.name.starts_with(&prefix) {
                continue;
            }
            if matches!(fact.kind, F_LOCAL | F_PARAM)
                && (!fact.file.is_empty() || !in_scope(fact, line, col))
            {
                continue;
            }
            if matches!(fact.kind, F_FIELD) {
                continue;
            }
            push_unique(
                &mut out,
                IdeCompletion {
                    label: fact.name.clone(),
                    kind: kind_name(fact.kind).to_string(),
                    detail: display_fact(fact),
                },
            );
        }
        for name in BUILTINS {
            if name.starts_with(&prefix) {
                push_unique(
                    &mut out,
                    IdeCompletion {
                        label: (*name).to_string(),
                        kind: "function".into(),
                        detail: builtin_hover(name).to_string(),
                    },
                );
            }
        }
        for item in keyword_complete(&prefix) {
            push_unique(&mut out, item);
        }
        out
    }

    pub fn signature(&self, line: u32, col: u32) -> Option<IdeSig> {
        let mut found: Option<IdeSig> = None;
        walk_exprs(&self.checked.program.items, &mut |expr| {
            let ExprKind::Call { callee, args, .. } = &expr.kind else {
                return;
            };
            let Some((label, params)) = self.call_sig(callee) else {
                return;
            };
            if !inside_call(callee, args, line, col) {
                return;
            }
            let active = active_param(args, line, col, params.len());
            found = Some(IdeSig {
                label,
                params,
                active,
            });
        });
        found
    }

    pub fn symbols(&self) -> Vec<IdeSymbol> {
        outline_items(&self.checked.program.items, "")
    }

    pub fn workspace_symbols(&self, query: &str) -> Vec<IdeSymbol> {
        let q = query.to_ascii_lowercase();
        let mut out = Vec::new();
        flatten_symbols(&self.symbols(), &q, &mut out);
        out
    }

    pub fn folds(&self) -> Vec<IdeFold> {
        let src = self.sources.get("").map(String::as_str).unwrap_or("");
        indent_folds(src)
    }

    pub fn tokens(&self) -> Vec<IdeToken> {
        let src = self.sources.get("").map(String::as_str).unwrap_or("");
        semantic_tokens(src, &self.checked.facts, "")
    }

    pub fn hints(&self) -> Vec<IdeHint> {
        let mut out = Vec::new();
        walk_stmts(&self.checked.program.items, &mut |stmt| {
            if let StmtKind::Let {
                pat: Pat::Bind(name, span),
                init,
                ..
            } = &stmt.kind
            {
                if let Some(ty) = self.checked.exprs.get(&init.id) {
                    if !matches!(ty, check::Ty::Unit | check::Ty::Infer) {
                        out.push(IdeHint {
                            line: span.line,
                            col: span.col + name.chars().count() as u32,
                            label: format!(": {}", ty.korr()),
                        });
                    }
                }
            }
        });
        walk_exprs(&self.checked.program.items, &mut |expr| {
            let ExprKind::Call {
                callee,
                args,
                arg_names,
            } = &expr.kind
            else {
                return;
            };
            let Some(params) = self.call_params(callee) else {
                return;
            };
            for (i, (arg, param)) in args.iter().zip(params.iter()).enumerate() {
                if param == "self" || arg_names.get(i).and_then(Option::as_ref).is_some() {
                    continue;
                }
                out.push(IdeHint {
                    line: arg.span.line,
                    col: arg.span.col,
                    label: format!("{param}:"),
                });
            }
        });
        out
    }

    pub fn lenses(&self) -> Vec<IdeLens> {
        self.checked
            .facts
            .iter()
            .filter(|f| f.is_def && f.test && f.file.is_empty() && f.kind == F_FUNC)
            .map(|f| IdeLens {
                name: f.name.clone(),
                line: f.line,
                col: f.col,
                end_col: f.end_col,
            })
            .collect()
    }

    pub fn errors(&self) -> Vec<IdeError> {
        self.checked
            .errors
            .iter()
            .map(|err| {
                let src = self
                    .sources
                    .get(&err.file)
                    .map(String::as_str)
                    .unwrap_or("");
                let end_col = token_end(src, err.line, err.col);
                IdeError {
                    file: err.file.clone(),
                    code: err.code.to_string(),
                    line: err.line,
                    col: err.col,
                    end_col,
                    message: err.message.clone(),
                    fix: err.fix.clone(),
                }
            })
            .collect()
    }

    // Reverse scan so inner/narrower spans (e.g. a field inside an expression) win first.
    fn hit(&self, file: &str, line: u32, col: u32) -> Option<&Fact> {
        self.checked.facts.iter().rev().find(|fact| {
            fact.file == file && fact.line == line && col >= fact.col && col < fact.end_col
        })
    }

    fn field_complete(&self, src: &str, line: u32, col: u32, prefix: &str) -> Vec<IdeCompletion> {
        let dot_col = dot_column(src, line, col);
        let mut out = Vec::new();
        if let Some(recv) = expr_ending_at(&self.checked.program.items, line, dot_col) {
            if let Some(ty) = self.checked.exprs.get(&recv.id) {
                self.complete_type(ty, prefix, &mut out);
            }
        }
        out
    }

    fn complete_type(&self, ty: &check::Ty, prefix: &str, out: &mut Vec<IdeCompletion>) {
        if let check::Ty::Named { path, .. } = ty {
            let owner = path.join("::");
            for fact in &self.checked.facts {
                if fact.is_def
                    && fact.kind == F_FIELD
                    && fact.owner == owner
                    && fact.name.starts_with(prefix)
                {
                    push_unique(
                        out,
                        IdeCompletion {
                            label: fact.name.clone(),
                            kind: "field".into(),
                            detail: display_fact(fact),
                        },
                    );
                }
            }
            let tname = path.last().map(String::as_str).unwrap_or("");
            for func in &self.checked.index.funcs {
                if func.path.len() >= 2
                    && func.path[func.path.len() - 2] == tname
                    && func.path.last().is_some_and(|n| n.starts_with(prefix))
                {
                    push_unique(
                        out,
                        IdeCompletion {
                            label: func.path.last().cloned().unwrap_or_default(),
                            kind: "method".into(),
                            detail: check::fn_hover(func),
                        },
                    );
                }
            }
        }
        for name in check::std_methods(ty) {
            if name.starts_with(prefix) {
                push_unique(
                    out,
                    IdeCompletion {
                        label: name.to_string(),
                        kind: "method".into(),
                        detail: {
                            let sig = builtin_hover(name);
                            if sig.is_empty() {
                                name.to_string()
                            } else {
                                sig.to_string()
                            }
                        },
                    },
                );
            }
        }
    }

    fn call_sig(&self, callee: &Expr) -> Option<(String, Vec<String>)> {
        let params = self.call_params(callee)?;
        let label = match &callee.kind {
            ExprKind::Path(path) => path.segs.last().map(|s| s.name.clone()).unwrap_or_default(),
            ExprKind::Field { name, .. } => name.clone(),
            _ => "call".into(),
        };
        let shown = params.join(", ");
        Some((format!("{label}({shown})"), params))
    }

    fn call_params(&self, callee: &Expr) -> Option<Vec<String>> {
        match &callee.kind {
            ExprKind::Path(path) if path.segs.len() == 1 => {
                let name = &path.segs[0].name;
                if let Some(func) = self.checked.index.funcs.iter().find(|f| {
                    f.path.last().map(String::as_str) == Some(name.as_str())
                        && f.params.iter().all(|p| p.name != "self")
                }) {
                    return Some(func.params.iter().map(|p| p.name.clone()).collect());
                }
                sig_params(builtin_hover(name))
            }
            ExprKind::Field { name, expr, .. } => {
                let ty = self.checked.exprs.get(&expr.id);
                if let Some(check::Ty::Named { path, .. }) = ty {
                    let tname = path.last().map(String::as_str).unwrap_or("");
                    if let Some(func) = self.checked.index.funcs.iter().find(|f| {
                        f.path.len() >= 2
                            && f.path[f.path.len() - 2] == tname
                            && f.path.last().map(String::as_str) == Some(name.as_str())
                    }) {
                        return Some(func.params.iter().skip(1).map(|p| p.name.clone()).collect());
                    }
                }
                sig_params(builtin_hover(name))
            }
            _ => None,
        }
    }
}

// ============================================================================
//  SOURCE FORMATTING — whitespace hygiene in 20 lines
// ============================================================================

// Normalizes CRLF -> LF, expands stray tabs, strips trailing spaces, and collapses
// consecutive blank lines. Not a full AST pretty-printer, just enough to keep diffs clean.
pub fn format_source(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut blank = false;
    for line in raw.replace("\r\n", "\n").lines() {
        let expanded = line.replace('\t', "  ");
        let trimmed = expanded.trim_end();
        if trimmed.is_empty() {
            if !blank && !out.is_empty() {
                out.push('\n');
                blank = true;
            }
        } else {
            out.push_str(trimmed);
            out.push('\n');
            blank = false;
        }
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    out
}

// ============================================================================
//  FACT & SCOPE HELPERS — formatting hovers, scope bounds, deduplication
// ============================================================================

fn display_fact(fact: &Fact) -> String {
    if !fact.hover.is_empty() {
        return fact.hover.clone();
    }
    match fact.mode {
        Some(Mode::R) => format!("{}: r {}", fact.name, fact.ty_text),
        Some(Mode::W) => format!("{}: w {}", fact.name, fact.ty_text),
        _ => format!("{}: {}", fact.name, fact.ty_text),
    }
}

fn pos_of(fact: &Fact) -> IdePos {
    IdePos {
        file: fact.file.clone(),
        line: fact.line,
        col: fact.col,
        end_col: fact.end_col,
    }
}

fn renameable(def: &Fact) -> bool {
    def.line > 0 && def.kind != F_BUILTIN && def.kind != F_MODULE
}

fn is_ident(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c == '_' || c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

fn in_scope(fact: &Fact, line: u32, col: u32) -> bool {
    let after_def = line > fact.line || (line == fact.line && col >= fact.end_col);
    let before_end = line <= fact.scope_end_line;
    after_def && before_end
}

fn kind_name(kind: u8) -> &'static str {
    match kind {
        F_FUNC => "function",
        F_PARAM => "parameter",
        F_LOCAL => "variable",
        F_STRUCT => "struct",
        F_FIELD => "field",
        F_ENUM => "enum",
        F_VARIANT => "enumMember",
        F_MODULE => "module",
        F_CONST => "constant",
        F_TRAIT => "interface",
        _ => "text",
    }
}

fn keyword_complete(prefix: &str) -> Vec<IdeCompletion> {
    KEYWORDS
        .iter()
        .filter(|kw| kw.starts_with(prefix))
        .map(|kw| IdeCompletion {
            label: (*kw).to_string(),
            kind: "keyword".into(),
            detail: String::new(),
        })
        .collect()
}

fn push_unique(out: &mut Vec<IdeCompletion>, item: IdeCompletion) {
    if out
        .iter()
        .any(|have| have.label == item.label && have.kind == item.kind)
    {
        return;
    }
    out.push(item);
}

fn dedupe_pos(items: impl Iterator<Item = IdePos>) -> Vec<IdePos> {
    let mut out = Vec::new();
    for pos in items {
        if out.iter().any(|have: &IdePos| {
            have.file == pos.file
                && have.line == pos.line
                && have.col == pos.col
                && have.end_col == pos.end_col
        }) {
            continue;
        }
        out.push(pos);
    }
    out
}

// ============================================================================
//  COMPLETION & SIGNATURE MATH — prefix hunting, dot receivers, active param
// ============================================================================

fn line_text(src: &str, line: u32) -> Option<&str> {
    src.lines().nth(line.saturating_sub(1) as usize)
}

fn prefix_at(src: &str, line: u32, col: u32) -> (String, bool) {
    let Some(text) = line_text(src, line) else {
        return (String::new(), false);
    };
    let bytes = text.as_bytes();
    let cursor = (col.saturating_sub(1) as usize).min(bytes.len());
    let mut start = cursor;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let prefix = text[start..cursor].to_string();
    let dot = if start > 0 {
        bytes[start - 1] == b'.'
    } else {
        false
    };
    (prefix, dot)
}

fn dot_column(src: &str, line: u32, col: u32) -> u32 {
    let (prefix, _) = prefix_at(src, line, col);
    col.saturating_sub(prefix.chars().count() as u32)
        .saturating_sub(1)
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn sig_params(sig: &str) -> Option<Vec<String>> {
    if sig.is_empty() {
        return None;
    }
    let start = sig.find('(')?;
    let end = sig.find(')')?;
    if end < start {
        return None;
    }
    let inner = &sig[start + 1..end];
    if inner.is_empty() || inner.contains("...") {
        return Some(Vec::new());
    }
    Some(
        inner
            .split(',')
            .map(|part| part.split_whitespace().next().unwrap_or("").to_string())
            .filter(|name| !name.is_empty())
            .collect(),
    )
}

fn inside_call(callee: &Expr, args: &[Expr], line: u32, col: u32) -> bool {
    let (end_line, end_col) = expr_end(callee);
    let after = line > end_line || (line == end_line && col > end_col);
    if !after {
        return false;
    }
    if let Some(last) = args.last() {
        let (last_line, _) = expr_end(last);
        line <= last_line.saturating_add(1)
    } else {
        line == end_line
    }
}

fn active_param(args: &[Expr], line: u32, col: u32, nparams: usize) -> u32 {
    let mut active = 0u32;
    for (i, arg) in args.iter().enumerate() {
        if line > arg.span.line || (line == arg.span.line && col >= arg.span.col) {
            active = i as u32;
        }
    }
    if nparams == 0 {
        0
    } else {
        active.min(nparams.saturating_sub(1) as u32)
    }
}

fn expr_end(expr: &Expr) -> (u32, u32) {
    match &expr.kind {
        ExprKind::Field { at, name, .. } => (at.line, at.col + name.chars().count() as u32),
        ExprKind::Path(path) => path
            .segs
            .last()
            .map(|seg| {
                (
                    seg.span.line,
                    seg.span.col + seg.name.chars().count() as u32,
                )
            })
            .unwrap_or((expr.span.line, expr.span.col)),
        ExprKind::Call { args, callee, .. } => args
            .last()
            .map(expr_end)
            .unwrap_or_else(|| expr_end(callee)),
        _ => (expr.span.line, expr.span.col.saturating_add(1)),
    }
}

fn expr_ending_at(items: &[Item], line: u32, dot_col: u32) -> Option<&Expr> {
    let mut found = None;
    walk_exprs(items, &mut |expr| {
        let (end_line, end_col) = expr_end(expr);
        if end_line == line && end_col == dot_col {
            found = Some(expr);
        }
    });
    found
}

// ============================================================================
//  AST WALKERS — expression and statement visitors for IDE queries
// ============================================================================

fn walk_exprs<'a>(items: &'a [Item], visit: &mut dyn FnMut(&'a Expr)) {
    for item in items {
        match item {
            Item::Fn(f) => {
                for p in &f.params {
                    if let Some(def) = &p.default {
                        walk_expr(def, visit);
                    }
                }
                if let Some(body) = &f.body {
                    walk_block(body, visit);
                }
            }
            Item::Const(c) => walk_expr(&c.expr, visit),
            Item::Static(s) => walk_expr(&s.expr, visit),
            Item::Impl(im) => {
                for f in &im.fns {
                    for p in &f.params {
                        if let Some(def) = &p.default {
                            walk_expr(def, visit);
                        }
                    }
                    if let Some(body) = &f.body {
                        walk_block(body, visit);
                    }
                }
            }
            Item::Mod(m) if m.origin.is_empty() => {
                if let Some(nested) = &m.items {
                    walk_exprs(nested, visit);
                }
            }
            _ => {}
        }
    }
}

fn walk_block<'a>(block: &'a Block, visit: &mut dyn FnMut(&'a Expr)) {
    for stmt in &block.stmts {
        walk_stmt(stmt, visit);
    }
}

fn walk_stmt<'a>(stmt: &'a Stmt, visit: &mut dyn FnMut(&'a Expr)) {
    match &stmt.kind {
        StmtKind::Let { init, .. } => walk_expr(init, visit),
        StmtKind::Const { expr, .. } | StmtKind::Defer(expr) => walk_expr(expr, visit),
        StmtKind::Return(e) | StmtKind::Expr(e) => walk_expr(e, visit),
        StmtKind::While { cond, body } => {
            walk_expr(cond, visit);
            walk_block(body, visit);
        }
        StmtKind::Loop { body } | StmtKind::Unsafe { body } => walk_block(body, visit),
        StmtKind::For {
            start, end, body, ..
        } => {
            walk_expr(start, visit);
            walk_expr(end, visit);
            walk_block(body, visit);
        }
        StmtKind::ForIn { iter, body, .. } => {
            walk_expr(iter, visit);
            walk_block(body, visit);
        }
        StmtKind::If { cond, then, els } => {
            walk_expr(cond, visit);
            walk_block(then, visit);
            if let Some(Else::Block(b)) = els {
                walk_block(b, visit);
            } else if let Some(Else::If(s)) = els {
                walk_stmt(s, visit);
            }
        }
        StmtKind::Assign { place, expr, .. } => {
            walk_expr(place, visit);
            walk_expr(expr, visit);
        }
        StmtKind::Select { arms } => {
            for arm in arms {
                match &arm.kind {
                    crate::ast::SelectArmKind::Recv { channel, .. } => walk_expr(channel, visit),
                    crate::ast::SelectArmKind::Timeout(ms) => walk_expr(ms, visit),
                }
                walk_block(&arm.body, visit);
            }
        }
        StmtKind::Break | StmtKind::Continue => {}
    }
}

fn walk_expr<'a>(expr: &'a Expr, visit: &mut dyn FnMut(&'a Expr)) {
    visit(expr);
    match &expr.kind {
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) => walk_expr(expr, visit),
        ExprKind::Binary { left, right, .. } | ExprKind::Coalesce { left, right } => {
            walk_expr(left, visit);
            walk_expr(right, visit);
        }
        ExprKind::Call { callee, args, .. } => {
            walk_expr(callee, visit);
            for arg in args {
                walk_expr(arg, visit);
            }
        }
        ExprKind::Field { expr, .. } => walk_expr(expr, visit),
        ExprKind::Index { expr, index } => {
            walk_expr(expr, visit);
            walk_expr(index, visit);
        }
        ExprKind::Cast { expr, .. } => walk_expr(expr, visit),
        ExprKind::Struct { fields, .. } => {
            for (_, value) in fields {
                walk_expr(value, visit);
            }
        }
        ExprKind::Match { expr, arms } => {
            walk_expr(expr, visit);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    walk_expr(guard, visit);
                }
                walk_expr(&arm.expr, visit);
                if let Some(block) = &arm.block {
                    walk_block(block, visit);
                }
            }
        }
        ExprKind::If(stmt) => walk_stmt(stmt, visit),
        ExprKind::Closure { body, .. } => walk_expr(body, visit),
        ExprKind::Tuple(xs) | ExprKind::List(xs) => {
            for x in xs {
                walk_expr(x, visit);
            }
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                walk_expr(k, visit);
                walk_expr(v, visit);
            }
        }
        ExprKind::Repeat { value, count } => {
            walk_expr(value, visit);
            walk_expr(count, visit);
        }
        ExprKind::Let { expr, .. } => walk_expr(expr, visit),
        ExprKind::Range { start, end, .. } => {
            walk_expr(start, visit);
            walk_expr(end, visit);
        }
        ExprKind::Interp(parts) => {
            for part in parts {
                if let InterpPart::Hole(hole) = part {
                    walk_expr(hole, visit);
                }
            }
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::Path(_) => {}
    }
}

fn walk_stmts(items: &[Item], visit: &mut dyn FnMut(&Stmt)) {
    for item in items {
        match item {
            Item::Fn(f) => {
                if let Some(body) = &f.body {
                    for stmt in &body.stmts {
                        visit_stmt(stmt, visit);
                    }
                }
            }
            Item::Impl(im) => {
                for f in &im.fns {
                    if let Some(body) = &f.body {
                        for stmt in &body.stmts {
                            visit_stmt(stmt, visit);
                        }
                    }
                }
            }
            Item::Mod(m) if m.origin.is_empty() => {
                if let Some(nested) = &m.items {
                    walk_stmts(nested, visit);
                }
            }
            _ => {}
        }
    }
}

fn visit_stmt(stmt: &Stmt, visit: &mut dyn FnMut(&Stmt)) {
    visit(stmt);
    match &stmt.kind {
        StmtKind::While { body, .. }
        | StmtKind::Loop { body }
        | StmtKind::Unsafe { body }
        | StmtKind::For { body, .. }
        | StmtKind::ForIn { body, .. } => {
            for stmt in &body.stmts {
                visit_stmt(stmt, visit);
            }
        }
        StmtKind::If { then, els, .. } => {
            for stmt in &then.stmts {
                visit_stmt(stmt, visit);
            }
            if let Some(Else::Block(b)) = els {
                for stmt in &b.stmts {
                    visit_stmt(stmt, visit);
                }
            } else if let Some(Else::If(s)) = els {
                visit_stmt(s, visit);
            }
        }
        StmtKind::Select { arms } => {
            for arm in arms {
                for stmt in &arm.body.stmts {
                    visit_stmt(stmt, visit);
                }
            }
        }
        _ => {}
    }
}

// ============================================================================
//  OUTLINE, FOLDS & SEMANTIC TOKENS — symbol trees, folds, and coloring
// ============================================================================

fn outline_items(items: &[Item], file: &str) -> Vec<IdeSymbol> {
    let mut out = Vec::new();
    for item in items {
        match item {
            Item::Fn(f) => out.push(fn_symbol(f, file)),
            Item::Struct(s) => {
                let children = s
                    .fields
                    .iter()
                    .map(|field| IdeSymbol {
                        name: field.name.clone(),
                        kind: "field".into(),
                        file: file.to_string(),
                        line: field.span.line,
                        col: field.span.col,
                        end_line: field.span.line,
                        end_col: field.span.col + field.name.chars().count() as u32,
                        children: Vec::new(),
                    })
                    .collect();
                out.push(IdeSymbol {
                    name: s.name.clone(),
                    kind: "struct".into(),
                    file: file.to_string(),
                    line: s.name_span.line,
                    col: s.name_span.col,
                    end_line: s.span.line.max(last_field_line(s)),
                    end_col: s.name_span.col + s.name.chars().count() as u32,
                    children,
                });
            }
            Item::Enum(e) => {
                let children = e
                    .variants
                    .iter()
                    .map(|variant| IdeSymbol {
                        name: variant.name.clone(),
                        kind: "enumMember".into(),
                        file: file.to_string(),
                        line: variant.span.line,
                        col: variant.span.col,
                        end_line: variant.span.line,
                        end_col: variant.span.col + variant.name.chars().count() as u32,
                        children: Vec::new(),
                    })
                    .collect();
                out.push(IdeSymbol {
                    name: e.name.clone(),
                    kind: "enum".into(),
                    file: file.to_string(),
                    line: e.name_span.line,
                    col: e.name_span.col,
                    end_line: e.span.line.max(last_variant_line(e)),
                    end_col: e.name_span.col + e.name.chars().count() as u32,
                    children,
                });
            }
            Item::Mod(m) => {
                let nested_file = if m.origin.is_empty() {
                    file
                } else {
                    m.origin.as_str()
                };
                let children = m
                    .items
                    .as_ref()
                    .map(|items| outline_items(items, nested_file))
                    .unwrap_or_default();
                out.push(IdeSymbol {
                    name: m.name.clone(),
                    kind: "module".into(),
                    file: file.to_string(),
                    line: m.name_span.line,
                    col: m.name_span.col,
                    end_line: m.span.line,
                    end_col: m.name_span.col + m.name.chars().count() as u32,
                    children,
                });
            }
            Item::Trait(tr) => {
                let children = tr.fns.iter().map(|f| fn_symbol(f, file)).collect();
                out.push(IdeSymbol {
                    name: tr.name.clone(),
                    kind: "interface".into(),
                    file: file.to_string(),
                    line: tr.name_span.line,
                    col: tr.name_span.col,
                    end_line: tr.span.line,
                    end_col: tr.name_span.col + tr.name.chars().count() as u32,
                    children,
                });
            }
            Item::Impl(im) => {
                for f in &im.fns {
                    out.push(fn_symbol(f, file));
                }
            }
            Item::Extern(ex) => {
                for f in &ex.fns {
                    out.push(fn_symbol(f, file));
                }
            }
            Item::Const(c) => out.push(IdeSymbol {
                name: c.name.clone(),
                kind: "constant".into(),
                file: file.to_string(),
                line: c.name_span.line,
                col: c.name_span.col,
                end_line: c.span.line,
                end_col: c.name_span.col + c.name.chars().count() as u32,
                children: Vec::new(),
            }),
            Item::Static(s) => out.push(IdeSymbol {
                name: s.name.clone(),
                kind: "constant".into(),
                file: file.to_string(),
                line: s.name_span.line,
                col: s.name_span.col,
                end_line: s.span.line,
                end_col: s.name_span.col + s.name.chars().count() as u32,
                children: Vec::new(),
            }),
            Item::Use(_) => {}
        }
    }
    out
}

fn fn_symbol(f: &FnItem, file: &str) -> IdeSymbol {
    let mut end = f.name_span.line.max(f.span.line);
    if let Some(body) = &f.body {
        end = end.max(block_end(body));
    }
    IdeSymbol {
        name: f.name.clone(),
        kind: "function".into(),
        file: file.to_string(),
        line: f.name_span.line,
        col: f.name_span.col,
        end_line: end,
        end_col: f.name_span.col + f.name.chars().count() as u32,
        children: Vec::new(),
    }
}

fn last_field_line(s: &StructItem) -> u32 {
    s.fields
        .iter()
        .map(|f| f.span.line)
        .max()
        .unwrap_or(s.span.line)
}

fn last_variant_line(e: &EnumItem) -> u32 {
    e.variants
        .iter()
        .map(|v| v.span.line)
        .max()
        .unwrap_or(e.span.line)
}

fn block_end(block: &Block) -> u32 {
    let mut end = 0;
    for stmt in &block.stmts {
        end = end.max(stmt_end(stmt));
    }
    end
}

fn stmt_end(stmt: &Stmt) -> u32 {
    let mut end = stmt.span.line;
    match &stmt.kind {
        StmtKind::While { body, .. }
        | StmtKind::Loop { body }
        | StmtKind::Unsafe { body }
        | StmtKind::For { body, .. }
        | StmtKind::ForIn { body, .. } => {
            end = end.max(block_end(body));
        }
        StmtKind::If { then, els, .. } => {
            end = end.max(block_end(then));
            if let Some(Else::Block(b)) = els {
                end = end.max(block_end(b));
            } else if let Some(Else::If(s)) = els {
                end = end.max(stmt_end(s));
            }
        }
        StmtKind::Select { arms } => {
            for arm in arms {
                end = end.max(block_end(&arm.body));
            }
        }
        _ => {}
    }
    end
}

fn flatten_symbols(symbols: &[IdeSymbol], query: &str, out: &mut Vec<IdeSymbol>) {
    for symbol in symbols {
        if query.is_empty() || symbol.name.to_ascii_lowercase().contains(query) {
            out.push(IdeSymbol {
                children: Vec::new(),
                ..symbol.clone()
            });
        }
        flatten_symbols(&symbol.children, query, out);
    }
}

fn indent_folds(src: &str) -> Vec<IdeFold> {
    let lines: Vec<&str> = src.lines().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        let indent = lines[i].chars().take_while(|c| *c == ' ').count();
        let mut end = None;
        let mut j = i + 1;
        while j < lines.len() {
            if lines[j].trim().is_empty() {
                j += 1;
                continue;
            }
            let next = lines[j].chars().take_while(|c| *c == ' ').count();
            if next <= indent {
                break;
            }
            end = Some(j);
            j += 1;
        }
        if let Some(end) = end {
            if end > i {
                out.push(IdeFold {
                    start_line: (i as u32) + 1,
                    end_line: (end as u32) + 1,
                });
            }
        }
        i += 1;
    }
    out
}

fn semantic_tokens(src: &str, facts: &[Fact], file: &str) -> Vec<IdeToken> {
    let mut out = comment_tokens(src);
    let Ok(toks) = lex::lex(src) else {
        out.sort_by_key(|tok| (tok.line, tok.col));
        return out;
    };
    // Reverse scan again: `facts` appends inner/more-specific symbols later.
    let mut prev_ident = false;
    for tok in &toks {
        let Some(ty) = token_ty(&tok.kind) else {
            prev_ident = false;
            continue;
        };
        let mut ty = ty;
        if let Kind::Ident(name) = &tok.kind {
            if let Some(fact) = facts.iter().rev().find(|fact| {
                fact.file == file
                    && fact.line == tok.line
                    && tok.col >= fact.col
                    && tok.col < fact.end_col
            }) {
                ty = fact_token(fact);
            } else if prev_ident && matches!(name.as_str(), "r" | "w" | "own") {
                // `r`, `w`, `own` are contextual mode keywords after a param name, not reserved globally.
                ty = KW;
            }
            prev_ident = true;
        } else {
            prev_ident = false;
        }
        out.push(IdeToken {
            line: tok.line,
            col: tok.col,
            len: tok.width.max(1),
            ty,
        });
    }
    out.sort_by_key(|tok| (tok.line, tok.col));
    out
}

fn fact_token(fact: &Fact) -> u32 {
    if fact.kind == F_FUNC && fact.hover.contains("(self") {
        return METHOD;
    }
    match fact.kind {
        F_FUNC => FN,
        F_PARAM => PARAM,
        F_STRUCT | F_TRAIT => TY,
        F_FIELD => PROP,
        F_ENUM => ENUM_TY,
        F_VARIANT => ENUM_MEM,
        F_LOCAL | F_CONST => VAR,
        _ => VAR,
    }
}

fn token_ty(kind: &Kind) -> Option<u32> {
    match kind {
        Kind::Ident(_) => Some(VAR),
        Kind::Int(_) | Kind::IntMin | Kind::Float(_) => Some(NUM),
        Kind::Str(_) | Kind::Template(_) => Some(STR),
        Kind::KwFn
        | Kind::KwStruct
        | Kind::KwEnum
        | Kind::KwImpl
        | Kind::KwExtern
        | Kind::KwMod
        | Kind::KwUse
        | Kind::KwLet
        | Kind::KwMut
        | Kind::KwIf
        | Kind::KwElif
        | Kind::KwElse
        | Kind::KwWhile
        | Kind::KwLoop
        | Kind::KwFor
        | Kind::KwIn
        | Kind::KwBreak
        | Kind::KwContinue
        | Kind::KwMatch
        | Kind::KwReturn
        | Kind::KwAs
        | Kind::KwTrue
        | Kind::KwFalse
        | Kind::KwSelf
        | Kind::KwMove
        | Kind::KwPub
        | Kind::KwConst
        | Kind::KwDefer
        | Kind::KwTrait
        | Kind::KwUnsafe
        | Kind::KwDyn
        | Kind::KwStatic
        | Kind::AtTest
        | Kind::AtRepr => Some(KW),
        Kind::Indent | Kind::Dedent | Kind::Newline | Kind::Eof => None,
        _ => Some(OP),
    }
}

fn comment_tokens(src: &str) -> Vec<IdeToken> {
    let mut out = Vec::new();
    for (idx, line) in src.lines().enumerate() {
        let bytes = line.as_bytes();
        let mut i = 0usize;
        let mut quote = false;
        while i + 1 < bytes.len() {
            if bytes[i] == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                quote = !quote;
            }
            if !quote && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                out.push(IdeToken {
                    line: (idx as u32) + 1,
                    col: (i as u32) + 1,
                    len: (bytes.len() - i) as u32,
                    ty: COM,
                });
                break;
            }
            i += 1;
        }
    }
    out
}

fn token_end(src: &str, line: u32, col: u32) -> u32 {
    let Some(text) = line_text(src, line) else {
        return col.saturating_add(1);
    };
    let start = col.saturating_sub(1) as usize;
    if start >= text.len() {
        return col.saturating_add(1);
    }
    let bytes = text.as_bytes();
    let mut i = start;
    if is_ident_byte(bytes[i]) {
        while i < bytes.len() && is_ident_byte(bytes[i]) {
            i += 1;
        }
    } else {
        i = (start + 1).min(bytes.len());
    }
    let end = (i as u32) + 1;
    if end > col {
        end
    } else {
        col.saturating_add(1)
    }
}
