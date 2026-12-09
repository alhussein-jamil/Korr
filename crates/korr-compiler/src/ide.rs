//! Editor queries over a checked program. Positions are 1-based, matching `Span`.
//! A column points at the character to the right of the cursor (`lsp character + 1`).

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::check::{
    self, builtin_hover, Fact, FuncInfo, F_BUILTIN, F_CONST, F_ENUM, F_FIELD, F_FUNC, F_LOCAL,
    F_MODULE, F_PARAM, F_STRUCT, F_TRAIT, F_VARIANT,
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
    "as", "break", "const", "continue", "defer", "dyn", "elif", "else", "enum", "extern", "false",
    "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "own", "pub",
    "r", "return", "select", "self", "static", "struct", "trait", "true", "unsafe", "use", "w",
    "while",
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
    "cpu_count",
    "par_map",
    "tcp_listen",
    "tcp_connect",
    "udp_bind",
    "http_get",
    "http_post",
    "http_request",
    "walk_dir",
    "temp_dir",
    "is_dir",
    "is_file",
    "remove_dir_all",
    "stdin_read_all",
    "env_vars",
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
    "size_of",
    "ptr_read",
    "ptr_write",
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
    pub documentation: String,
    pub insert_text: Option<String>,
    pub is_snippet: bool,
    pub sort_text: String,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LintDiag {
    pub file: String,
    pub code: String,
    pub line: u32,
    pub col: u32,
    pub end_col: u32,
    pub message: String,
    pub fix: Option<String>,
    pub fix_title: Option<String>,
    pub fix_line: u32,
    pub fix_col: u32,
    pub fix_end_col: u32,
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
        let trigger = completion_trigger(src, line, col);
        if self.checked.facts.is_empty() {
            if matches!(trigger, Trigger::Dot(_) | Trigger::Path(..)) {
                if let Some(probed) = self.probe_session(src, line, col) {
                    return probed.complete_inner(src, line, col, &trigger);
                }
            }
            if let Trigger::Path(segs, prefix) = &trigger {
                let mut out = Vec::new();
                self.complete_path(segs, prefix, src, line, col, &mut out);
                out.sort_by(|a, b| {
                    a.sort_text
                        .cmp(&b.sort_text)
                        .then_with(|| a.label.cmp(&b.label))
                });
                return out;
            }
            if let Trigger::None(prefix) = &trigger {
                let mut out = Vec::new();
                self.add_builtins(prefix, src, line, col, &mut out);
                for item in keyword_complete(prefix) {
                    push_unique(&mut out, item);
                }
                out.sort_by(|a, b| {
                    a.sort_text
                        .cmp(&b.sort_text)
                        .then_with(|| a.label.cmp(&b.label))
                });
                return out;
            }
            return Vec::new();
        }
        self.complete_inner(src, line, col, &trigger)
    }

    fn complete_inner(
        &self,
        src: &str,
        line: u32,
        col: u32,
        trigger: &Trigger,
    ) -> Vec<IdeCompletion> {
        let mut out = Vec::new();
        match trigger {
            Trigger::Dot(prefix) => {
                self.field_complete(src, line, col, prefix, &mut out);
            }
            Trigger::Path(segs, prefix) => {
                self.complete_path(segs, prefix, src, line, col, &mut out);
            }
            Trigger::None(prefix) => {
                let paren_follows = next_non_ws_char(src, line, col) == Some('(');
                for fact in &self.checked.facts {
                    if !fact.is_def || fact.line == 0 || !fact.name.starts_with(prefix) {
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
                    if fact.kind == F_FUNC && fact.hover.contains("(self") {
                        continue;
                    }
                    let item = self.completion_from_fact(fact, paren_follows);
                    push_unique(&mut out, item);
                }
                self.add_builtins(prefix, src, line, col, &mut out);
                for item in keyword_complete(prefix) {
                    push_unique(&mut out, item);
                }
            }
        }
        out.sort_by(|a, b| {
            a.sort_text
                .cmp(&b.sort_text)
                .then_with(|| a.label.cmp(&b.label))
        });
        out
    }

    fn probe_session(&self, src: &str, line: u32, col: u32) -> Option<IdeSession> {
        let patched = insert_probe(src, line, col, "__korr_probe")?;
        let files: Vec<(&str, &str)> = self
            .sources
            .iter()
            .filter(|(k, _)| !k.is_empty())
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let probe = IdeSession::from_project(&patched, &files);
        if !probe.checked.facts.is_empty() {
            return Some(probe);
        }
        let simplified = simplify_probe_line(src, line, col, "__korr_probe")?;
        let probe2 = IdeSession::from_project(&simplified, &files);
        if !probe2.checked.facts.is_empty() {
            Some(probe2)
        } else {
            None
        }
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

    pub fn lint(&self) -> Vec<LintDiag> {
        if self.checked.facts.is_empty() || self.checked.errors.iter().any(|e| e.code == "E_PARSE")
        {
            return Vec::new();
        }
        let src = self.sources.get("").map(String::as_str).unwrap_or("");
        let mut out = Vec::new();
        lint_program(self, src, &mut out);
        out.sort_by_key(|d| (d.line, d.col));
        out
    }

    // Reverse scan so inner/narrower spans (e.g. a field inside an expression) win first.
    fn hit(&self, file: &str, line: u32, col: u32) -> Option<&Fact> {
        self.checked.facts.iter().rev().find(|fact| {
            fact.file == file && fact.line == line && col >= fact.col && col < fact.end_col
        })
    }

    fn field_complete(
        &self,
        src: &str,
        line: u32,
        col: u32,
        prefix: &str,
        out: &mut Vec<IdeCompletion>,
    ) {
        let dot_col = dot_column(src, line, col);
        let paren_follows = next_non_ws_char(src, line, col) == Some('(');
        if let Some(recv) = expr_ending_at_src(src, &self.checked.program.items, line, dot_col) {
            if let Some(ty) = self.checked.exprs.get(&recv.id) {
                self.complete_type(ty, prefix, line, col, paren_follows, out);
            }
        }
    }

    fn complete_path(
        &self,
        segs: &[String],
        prefix: &str,
        src: &str,
        line: u32,
        col: u32,
        out: &mut Vec<IdeCompletion>,
    ) {
        let paren_follows = next_non_ws_char(src, line, col) == Some('(');
        if segs.len() == 1 {
            let ctors: Option<&[CtorSpec]> = match segs[0].as_str() {
                "Json" => Some(JSON_CTORS),
                "HttpResponse" => Some(HTTP_RESPONSE_CTORS),
                "Mutex" => Some(MUTEX_CTORS),
                "AtomicInt" => Some(ATOMIC_INT_CTORS),
                _ => None,
            };
            if let Some(table) = ctors {
                for (name, detail, doc, snippet) in table {
                    if name.starts_with(prefix) {
                        let (insert_text, is_snippet) =
                            make_call_insert(name, *snippet, paren_follows);
                        push_unique(
                            out,
                            IdeCompletion {
                                label: (*name).to_string(),
                                kind: "function".into(),
                                detail: (*detail).to_string(),
                                documentation: (*doc).to_string(),
                                insert_text,
                                is_snippet,
                                sort_text: format!("2_{name}"),
                            },
                        );
                    }
                }
                return;
            }
            if matches!(segs[0].as_str(), "Vec" | "HashMap" | "HashSet") {
                if "new".starts_with(prefix) {
                    let detail = match segs[0].as_str() {
                        "Vec" => "fn new() Vec<T>",
                        "HashMap" => "fn new() HashMap<K, V>",
                        _ => "fn new() HashSet<T>",
                    };
                    let (insert_text, is_snippet) =
                        make_call_insert("new", Some("new()"), paren_follows);
                    push_unique(
                        out,
                        IdeCompletion {
                            label: "new".into(),
                            kind: "function".into(),
                            detail: detail.into(),
                            documentation: format!("Creates an empty {}.", segs[0]),
                            insert_text,
                            is_snippet,
                            sort_text: "2_new".into(),
                        },
                    );
                }
                return;
            }
        }

        // EnumName:: variants
        let enum_match = self
            .checked
            .index
            .enums
            .iter()
            .find(|e| e.path == segs || (segs.len() == 1 && e.path.last() == segs.last()));
        if let Some(en) = enum_match {
            let ename = en.path.join("::");
            for (vname, fields) in &en.variants {
                if !vname.starts_with(prefix) {
                    continue;
                }
                let (detail, insert_text, is_snippet) = if fields.is_empty() {
                    (format!("{ename}::{vname}"), None, false)
                } else {
                    let tys: Vec<String> = fields.iter().map(check::Ty::korr).collect();
                    let placeholders: Vec<String> =
                        (1..=fields.len()).map(|i| format!("${i}")).collect();
                    let snip = if paren_follows {
                        None
                    } else {
                        Some(format!("{vname}({})", placeholders.join(", ")))
                    };
                    (
                        format!("{ename}::{vname}({})", tys.join(", ")),
                        snip,
                        !paren_follows,
                    )
                };
                push_unique(
                    out,
                    IdeCompletion {
                        label: vname.clone(),
                        kind: "enumMember".into(),
                        detail,
                        documentation: format!("Variant of enum {ename}."),
                        insert_text,
                        is_snippet,
                        sort_text: format!("2_{vname}"),
                    },
                );
            }
            return;
        }

        // Module items: `mod_name::` (or nested `a::b::`)
        let mod_has_pub = self
            .checked
            .index
            .funcs
            .iter()
            .filter(|f| f.path.len() == segs.len() + 1 && &f.path[..segs.len()] == segs)
            .any(|f| f.is_pub)
            || self
                .checked
                .index
                .structs
                .iter()
                .filter(|s| s.path.len() == segs.len() + 1 && &s.path[..segs.len()] == segs)
                .any(|s| s.is_pub)
            || self
                .checked
                .index
                .enums
                .iter()
                .filter(|e| e.path.len() == segs.len() + 1 && &e.path[..segs.len()] == segs)
                .any(|e| e.is_pub)
            || self
                .checked
                .index
                .consts
                .iter()
                .filter(|c| c.path.len() == segs.len() + 1 && &c.path[..segs.len()] == segs)
                .any(|c| c.is_pub);

        for func in &self.checked.index.funcs {
            if func.path.len() == segs.len() + 1
                && &func.path[..segs.len()] == segs
                && (!mod_has_pub || func.is_pub)
            {
                let name = func.path.last().map(String::as_str).unwrap_or("");
                if !name.starts_with(prefix) {
                    continue;
                }
                let (insert_text, is_snippet) =
                    fn_call_snippet(name, &func.params, false, paren_follows);
                push_unique(
                    out,
                    IdeCompletion {
                        label: name.to_string(),
                        kind: "function".into(),
                        detail: check::fn_hover(func),
                        documentation: String::new(),
                        insert_text,
                        is_snippet,
                        sort_text: format!("2_{name}"),
                    },
                );
            }
        }
        for st in &self.checked.index.structs {
            if st.path.len() == segs.len() + 1
                && &st.path[..segs.len()] == segs
                && (!mod_has_pub || st.is_pub)
            {
                let name = st.path.last().map(String::as_str).unwrap_or("");
                if !name.starts_with(prefix) {
                    continue;
                }
                push_unique(
                    out,
                    IdeCompletion {
                        label: name.to_string(),
                        kind: "struct".into(),
                        detail: format!("struct {name}"),
                        documentation: String::new(),
                        insert_text: None,
                        is_snippet: false,
                        sort_text: format!("2_{name}"),
                    },
                );
            }
        }
        for en in &self.checked.index.enums {
            if en.path.len() == segs.len() + 1
                && &en.path[..segs.len()] == segs
                && (!mod_has_pub || en.is_pub)
            {
                let name = en.path.last().map(String::as_str).unwrap_or("");
                if !name.starts_with(prefix) {
                    continue;
                }
                push_unique(
                    out,
                    IdeCompletion {
                        label: name.to_string(),
                        kind: "enum".into(),
                        detail: format!("enum {name}"),
                        documentation: String::new(),
                        insert_text: None,
                        is_snippet: false,
                        sort_text: format!("2_{name}"),
                    },
                );
            }
        }
        for c in &self.checked.index.consts {
            if c.path.len() == segs.len() + 1
                && &c.path[..segs.len()] == segs
                && (!mod_has_pub || c.is_pub)
            {
                let name = c.path.last().map(String::as_str).unwrap_or("");
                if !name.starts_with(prefix) {
                    continue;
                }
                push_unique(
                    out,
                    IdeCompletion {
                        label: name.to_string(),
                        kind: "constant".into(),
                        detail: format!("const {name}: {}", c.ty.korr()),
                        documentation: String::new(),
                        insert_text: None,
                        is_snippet: false,
                        sort_text: format!("2_{name}"),
                    },
                );
            }
        }
    }

    fn complete_type(
        &self,
        ty: &check::Ty,
        prefix: &str,
        line: u32,
        col: u32,
        paren_follows: bool,
        out: &mut Vec<IdeCompletion>,
    ) {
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
                            documentation: String::new(),
                            insert_text: None,
                            is_snippet: false,
                            sort_text: format!("1_{}", fact.name),
                        },
                    );
                }
            }
        }

        // Inherent & trait impl methods on this type
        let tkey = type_impl_key(ty);
        for func in &self.checked.index.funcs {
            if func.path.len() >= 2 && func.path[func.path.len() - 2] == tkey {
                self.push_method_info(func, prefix, paren_follows, out);
            }
        }
        for im in &self.checked.index.impl_traits {
            if &im.target_ty == ty {
                for func in &im.fns {
                    self.push_method_info(func, prefix, paren_follows, out);
                }
            }
        }

        // `dyn Trait` methods
        if let check::Ty::Dyn(tr_name) = ty {
            if let Some(tr) = self
                .checked
                .index
                .traits
                .iter()
                .find(|t| t.path.last().map(String::as_str) == Some(tr_name.as_str()))
            {
                for func in &tr.fns {
                    self.push_method_info(func, prefix, paren_follows, out);
                }
            }
        }

        // Bounded generic `T: Trait` methods
        if let check::Ty::Param(tvar) = ty {
            for b in self.generic_bounds_at(line, col, tvar) {
                if let Some(tr) = self
                    .checked
                    .index
                    .traits
                    .iter()
                    .find(|t| t.path.last().map(String::as_str) == Some(b.as_str()))
                {
                    for func in &tr.fns {
                        self.push_method_info(func, prefix, paren_follows, out);
                    }
                }
            }
        }

        // Standard library methods
        for name in check::std_methods(ty) {
            if !name.starts_with(prefix) {
                continue;
            }
            let (detail, documentation, snippet) = std_method_info(ty, name);
            let (insert_text, is_snippet) =
                make_call_insert(name, snippet.as_deref(), paren_follows);
            push_unique(
                out,
                IdeCompletion {
                    label: name.to_string(),
                    kind: "method".into(),
                    detail,
                    documentation,
                    insert_text,
                    is_snippet,
                    sort_text: format!("1_{name}"),
                },
            );
        }
    }

    fn push_method_info(
        &self,
        func: &FuncInfo,
        prefix: &str,
        paren_follows: bool,
        out: &mut Vec<IdeCompletion>,
    ) {
        let Some(name) = func.path.last() else {
            return;
        };
        if !name.starts_with(prefix) {
            return;
        }
        let (insert_text, is_snippet) = fn_call_snippet(name, &func.params, true, paren_follows);
        push_unique(
            out,
            IdeCompletion {
                label: name.clone(),
                kind: "method".into(),
                detail: check::fn_hover(func),
                documentation: String::new(),
                insert_text,
                is_snippet,
                sort_text: format!("1_{name}"),
            },
        );
    }

    fn generic_bounds_at(&self, line: u32, _col: u32, tvar: &str) -> Vec<String> {
        let mut out = Vec::new();
        for item in &self.checked.program.items {
            match item {
                Item::Fn(f) if fn_contains_line(f, line) => {
                    for (n, bs) in &f.generic_bounds {
                        if n == tvar {
                            out.extend(bs.iter().cloned());
                        }
                    }
                }
                Item::Impl(im) => {
                    for f in &im.fns {
                        if fn_contains_line(f, line) {
                            for (n, bs) in &f.generic_bounds {
                                if n == tvar {
                                    out.extend(bs.iter().cloned());
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn completion_from_fact(&self, fact: &Fact, paren_follows: bool) -> IdeCompletion {
        let rank = match fact.kind {
            F_LOCAL | F_PARAM => "0",
            F_FIELD => "1",
            _ => "2",
        };
        let (insert_text, is_snippet) = if fact.kind == F_FUNC {
            if let Some(func) = self.checked.index.funcs.iter().find(|f| f.fact == fact.def) {
                fn_call_snippet(&fact.name, &func.params, false, paren_follows)
            } else {
                (None, false)
            }
        } else {
            (None, false)
        };
        IdeCompletion {
            label: fact.name.clone(),
            kind: kind_name(fact.kind).to_string(),
            detail: display_fact(fact),
            documentation: String::new(),
            insert_text,
            is_snippet,
            sort_text: format!("{rank}_{}", fact.name),
        }
    }

    fn add_builtins(
        &self,
        prefix: &str,
        src: &str,
        line: u32,
        col: u32,
        out: &mut Vec<IdeCompletion>,
    ) {
        let paren_follows = next_non_ws_char(src, line, col) == Some('(');
        for name in BUILTINS {
            if !name.starts_with(prefix) {
                continue;
            }
            let (detail, documentation, snippet) = builtin_info(name);
            let (insert_text, is_snippet) = make_call_insert(name, snippet, paren_follows);
            push_unique(
                out,
                IdeCompletion {
                    label: (*name).to_string(),
                    kind: "function".into(),
                    detail,
                    documentation,
                    insert_text,
                    is_snippet,
                    sort_text: format!("3_{name}"),
                },
            );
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

// Normalizes CRLF/CR -> LF, expands stray tabs outside string literals, strips
// trailing spaces outside multiline string bodies, and collapses consecutive
// blank lines outside multiline string bodies.
pub fn format_source(raw: &str) -> String {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Code,
        Comment,
        RawStr,
        Str {
            multiline: bool,
            hole_depth: u32,
            in_hole_str: bool,
        },
    }

    let normalized;
    let src = if raw.contains('\r') {
        normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        raw
    };

    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut cur_line = String::new();
    let mut blank = false;
    let mut state = State::Code;
    let mut i = 0usize;

    let flush_line = |out: &mut String, cur_line: &mut String, blank: &mut bool| {
        let trimmed = cur_line.trim_end_matches(' ');
        if trimmed.is_empty() {
            if !*blank && !out.is_empty() {
                out.push('\n');
                *blank = true;
            }
        } else {
            out.push_str(trimmed);
            out.push('\n');
            *blank = false;
        }
        cur_line.clear();
    };

    while i < bytes.len() {
        let b = bytes[i];
        match state {
            State::Code => {
                if b == b'\n' {
                    flush_line(&mut out, &mut cur_line, &mut blank);
                    i += 1;
                } else if b == b'\t' {
                    cur_line.push_str("  ");
                    i += 1;
                } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    cur_line.push_str("//");
                    i += 2;
                    state = State::Comment;
                } else if b == b'r'
                    && i + 1 < bytes.len()
                    && bytes[i + 1] == b'"'
                    && !cur_line
                        .bytes()
                        .last()
                        .is_some_and(|p| p.is_ascii_alphanumeric() || p == b'_')
                {
                    cur_line.push_str("r\"");
                    i += 2;
                    state = State::RawStr;
                } else if b == b'"'
                    && i + 2 < bytes.len()
                    && bytes[i + 1] == b'"'
                    && bytes[i + 2] == b'"'
                {
                    cur_line.push_str("\"\"\"");
                    i += 3;
                    state = State::Str {
                        multiline: true,
                        hole_depth: 0,
                        in_hole_str: false,
                    };
                } else if b == b'"' {
                    cur_line.push('"');
                    i += 1;
                    state = State::Str {
                        multiline: false,
                        hole_depth: 0,
                        in_hole_str: false,
                    };
                } else {
                    let ch = src[i..].chars().next().unwrap();
                    cur_line.push(ch);
                    i += ch.len_utf8();
                }
            }
            State::Comment => {
                if b == b'\n' {
                    flush_line(&mut out, &mut cur_line, &mut blank);
                    i += 1;
                    state = State::Code;
                } else if b == b'\t' {
                    cur_line.push_str("  ");
                    i += 1;
                } else {
                    let ch = src[i..].chars().next().unwrap();
                    cur_line.push(ch);
                    i += ch.len_utf8();
                }
            }
            State::RawStr => {
                if b == b'\n' {
                    flush_line(&mut out, &mut cur_line, &mut blank);
                    i += 1;
                    state = State::Code;
                } else if b == b'"' {
                    cur_line.push('"');
                    i += 1;
                    state = State::Code;
                } else {
                    let ch = src[i..].chars().next().unwrap();
                    cur_line.push(ch);
                    i += ch.len_utf8();
                }
            }
            State::Str {
                multiline,
                hole_depth,
                in_hole_str,
            } => {
                if b == b'\n' {
                    if multiline {
                        out.push_str(&cur_line);
                        out.push('\n');
                        cur_line.clear();
                        blank = false;
                    } else {
                        flush_line(&mut out, &mut cur_line, &mut blank);
                        state = State::Code;
                    }
                    i += 1;
                } else if b == b'\\' {
                    cur_line.push('\\');
                    i += 1;
                    if i < bytes.len() && bytes[i] != b'\n' {
                        let ch = src[i..].chars().next().unwrap();
                        cur_line.push(ch);
                        i += ch.len_utf8();
                    }
                } else if hole_depth == 0 {
                    if multiline
                        && i + 2 < bytes.len()
                        && bytes[i] == b'"'
                        && bytes[i + 1] == b'"'
                        && bytes[i + 2] == b'"'
                    {
                        cur_line.push_str("\"\"\"");
                        i += 3;
                        state = State::Code;
                    } else if !multiline && b == b'"' {
                        cur_line.push('"');
                        i += 1;
                        state = State::Code;
                    } else if b == b'{' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                        cur_line.push_str("{{");
                        i += 2;
                    } else if b == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                        cur_line.push_str("}}");
                        i += 2;
                    } else if b == b'{' {
                        cur_line.push('{');
                        i += 1;
                        state = State::Str {
                            multiline,
                            hole_depth: 1,
                            in_hole_str: false,
                        };
                    } else {
                        let ch = src[i..].chars().next().unwrap();
                        cur_line.push(ch);
                        i += ch.len_utf8();
                    }
                } else if multiline
                    && !in_hole_str
                    && i + 2 < bytes.len()
                    && bytes[i] == b'"'
                    && bytes[i + 1] == b'"'
                    && bytes[i + 2] == b'"'
                {
                    cur_line.push_str("\"\"\"");
                    i += 3;
                    state = State::Code;
                } else if b == b'"' {
                    cur_line.push('"');
                    i += 1;
                    state = State::Str {
                        multiline,
                        hole_depth,
                        in_hole_str: !in_hole_str,
                    };
                } else if !in_hole_str && b == b'{' {
                    cur_line.push('{');
                    i += 1;
                    state = State::Str {
                        multiline,
                        hole_depth: hole_depth + 1,
                        in_hole_str,
                    };
                } else if !in_hole_str && b == b'}' {
                    cur_line.push('}');
                    i += 1;
                    state = State::Str {
                        multiline,
                        hole_depth: hole_depth - 1,
                        in_hole_str,
                    };
                } else {
                    let ch = src[i..].chars().next().unwrap();
                    cur_line.push(ch);
                    i += ch.len_utf8();
                }
            }
        }
    }

    let in_multiline = matches!(
        state,
        State::Str {
            multiline: true,
            ..
        }
    );
    if in_multiline {
        out.push_str(&cur_line);
    } else if !cur_line.is_empty() {
        flush_line(&mut out, &mut cur_line, &mut blank);
    }
    if !in_multiline {
        while out.ends_with("\n\n") {
            out.pop();
        }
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
    if name == "_" || crate::lex::keyword(name).is_some() {
        return false;
    }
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
            documentation: String::new(),
            insert_text: None,
            is_snippet: false,
            sort_text: format!("4_{kw}"),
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

enum Trigger {
    None(String),
    Dot(String),
    Path(Vec<String>, String),
}

fn line_text(src: &str, line: u32) -> Option<&str> {
    src.lines().nth(line.saturating_sub(1) as usize)
}

fn completion_trigger(src: &str, line: u32, col: u32) -> Trigger {
    let Some(text) = line_text(src, line) else {
        return Trigger::None(String::new());
    };
    let bytes = text.as_bytes();
    let cursor = (col.saturating_sub(1) as usize).min(bytes.len());
    let mut start = cursor;
    while start > 0 && is_ident_byte(bytes[start - 1]) {
        start -= 1;
    }
    let prefix = text[start..cursor].to_string();
    if start > 0 && bytes[start - 1] == b'.' {
        return Trigger::Dot(prefix);
    }
    if start >= 2 && bytes[start - 2] == b':' && bytes[start - 1] == b':' {
        let mut segs = Vec::new();
        let mut pos = start - 2;
        loop {
            let seg_end = pos;
            while pos > 0 && is_ident_byte(bytes[pos - 1]) {
                pos -= 1;
            }
            if pos == seg_end {
                break;
            }
            segs.push(text[pos..seg_end].to_string());
            if pos >= 2 && bytes[pos - 2] == b':' && bytes[pos - 1] == b':' {
                pos -= 2;
            } else {
                break;
            }
        }
        segs.reverse();
        if !segs.is_empty() {
            return Trigger::Path(segs, prefix);
        }
    }
    Trigger::None(prefix)
}

fn prefix_at(src: &str, line: u32, col: u32) -> (String, bool) {
    match completion_trigger(src, line, col) {
        Trigger::Dot(p) => (p, true),
        Trigger::Path(_, p) | Trigger::None(p) => (p, false),
    }
}

fn dot_column(src: &str, line: u32, col: u32) -> u32 {
    let (prefix, _) = prefix_at(src, line, col);
    col.saturating_sub(prefix.chars().count() as u32)
        .saturating_sub(1)
}

fn next_non_ws_char(src: &str, line: u32, col: u32) -> Option<char> {
    let text = line_text(src, line)?;
    let start = (col.saturating_sub(1) as usize).min(text.len());
    text[start..].chars().find(|c| !c.is_whitespace())
}

fn insert_probe(src: &str, line: u32, col: u32, ident: &str) -> Option<String> {
    let mut out = String::with_capacity(src.len() + ident.len() + 1);
    let mut inserted = false;
    for (cur_line, segment) in (1u32..).zip(src.split_inclusive('\n')) {
        if cur_line == line && !inserted {
            let line_body = segment.strip_suffix('\n').unwrap_or(segment);
            let line_body = line_body.strip_suffix('\r').unwrap_or(line_body);
            let idx = (col.saturating_sub(1) as usize).min(line_body.len());
            out.push_str(&segment[..idx]);
            out.push_str(ident);
            out.push_str(&segment[idx..]);
            inserted = true;
        } else {
            out.push_str(segment);
        }
    }
    if !inserted {
        return None;
    }
    Some(out)
}

fn simplify_probe_line(src: &str, line: u32, col: u32, ident: &str) -> Option<String> {
    let mut out = String::with_capacity(src.len() + ident.len() + 1);
    let mut replaced = false;
    for (cur_line, segment) in (1u32..).zip(src.split_inclusive('\n')) {
        if cur_line == line && !replaced {
            let line_body = segment.strip_suffix('\n').unwrap_or(segment);
            let line_body = line_body.strip_suffix('\r').unwrap_or(line_body);
            let indent_len = line_body.chars().take_while(|c| *c == ' ').count();
            let idx = (col.saturating_sub(1) as usize).min(line_body.len());
            let before = &line_body[..idx];
            // Extract trailing `expr.` or `path::` token chain before cursor.
            let mut start = idx;
            let bytes = before.as_bytes();
            while start > indent_len
                && (is_ident_byte(bytes[start - 1])
                    || matches!(bytes[start - 1], b'.' | b':' | b'[' | b']'))
            {
                start -= 1;
            }
            out.push_str(&line_body[..indent_len]);
            out.push_str(&before[start..]);
            out.push_str(ident);
            if segment.ends_with("\r\n") {
                out.push_str("\r\n");
            } else if segment.ends_with('\n') {
                out.push('\n');
            }
            replaced = true;
        } else {
            out.push_str(segment);
        }
    }
    if replaced {
        Some(out)
    } else {
        None
    }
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

fn expr_end_in_src(src: &str, expr: &Expr) -> (u32, u32) {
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
        ExprKind::Bool(b) => (expr.span.line, expr.span.col + if *b { 4 } else { 5 }),
        ExprKind::Int(_) | ExprKind::Float(_) => (
            expr.span.line,
            scan_number_end(src, expr.span.line, expr.span.col),
        ),
        ExprKind::Str(_) | ExprKind::Interp(_) => {
            scan_string_end(src, expr.span.line, expr.span.col)
        }
        ExprKind::Try(inner) => {
            let (l, c) = expr_end_in_src(src, inner);
            find_char_after(src, l, c, b'?')
                .map(|(ql, qc)| (ql, qc + 1))
                .unwrap_or((l, c + 1))
        }
        ExprKind::Call { callee, args, .. } => {
            let (l, c) = args
                .last()
                .map(|a| expr_end_in_src(src, a))
                .unwrap_or_else(|| expr_end_in_src(src, callee));
            find_char_after(src, l, c, b')')
                .map(|(pl, pc)| (pl, pc + 1))
                .unwrap_or((l, c))
        }
        ExprKind::Index { index, .. } => {
            let (l, c) = expr_end_in_src(src, index);
            find_char_after(src, l, c, b']')
                .map(|(bl, bc)| (bl, bc + 1))
                .unwrap_or((l, c))
        }
        _ => expr_end(expr),
    }
}

fn scan_number_end(src: &str, line: u32, col: u32) -> u32 {
    let Some(text) = line_text(src, line) else {
        return col + 1;
    };
    let bytes = text.as_bytes();
    let mut i = col.saturating_sub(1) as usize;
    if i < bytes.len() && bytes[i] == b'-' {
        i += 1;
    }
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
    {
        if bytes[i] == b'.' && bytes.get(i + 1) == Some(&b'.') {
            break;
        }
        if bytes[i] == b'.' && !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            break;
        }
        i += 1;
    }
    (i as u32) + 1
}

fn scan_string_end(src: &str, line: u32, col: u32) -> (u32, u32) {
    let Some(text) = line_text(src, line) else {
        return (line, col + 2);
    };
    let bytes = text.as_bytes();
    let mut i = col.saturating_sub(1) as usize;
    if i < bytes.len() && bytes[i] == b'r' {
        i += 1;
        if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            return (line, (i as u32) + 1);
        }
    }
    if i < bytes.len() && bytes[i] == b'"' {
        i += 1;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                i += 1;
                break;
            }
            i += 1;
        }
    }
    (line, (i as u32) + 1)
}

fn find_char_after(src: &str, line: u32, col: u32, target: u8) -> Option<(u32, u32)> {
    let text = line_text(src, line)?;
    let bytes = text.as_bytes();
    let mut i = col.saturating_sub(1) as usize;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
        } else if b == target {
            return Some((line, (i as u32) + 1));
        }
        i += 1;
    }
    None
}

fn expr_ending_at_src<'a>(
    src: &str,
    items: &'a [Item],
    line: u32,
    dot_col: u32,
) -> Option<&'a Expr> {
    let mut found = None;
    walk_exprs(items, &mut |expr| {
        let (end_line, end_col) = expr_end_in_src(src, expr);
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
            start,
            end,
            parallel,
            body,
            ..
        } => {
            walk_expr(start, visit);
            walk_expr(end, visit);
            if let Some(Some(t)) = parallel {
                walk_expr(t, visit);
            }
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
        ExprKind::Struct { fields, base, .. } => {
            for (_, value) in fields {
                walk_expr(value, visit);
            }
            if let Some(b) = base {
                walk_expr(b, visit);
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
        ExprKind::ListComp {
            expr, iter, cond, ..
        } => {
            walk_expr(iter, visit);
            if let Some(c) = cond {
                walk_expr(c, visit);
            }
            walk_expr(expr, visit);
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
        | Kind::AtRepr
        | Kind::AtParallel => Some(KW),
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

// ============================================================================
//  STATIC LINT PASS — W_UNUSED_VAR, W_UNUSED_MUT, W_UNREACHABLE, W_REDUNDANT_BOOL, W_UNUSED_IMPORT
// ============================================================================

const MUTATING_STD_METHODS: &[&str] = &[
    "push",
    "pop",
    "insert",
    "remove",
    "clear",
    "sort",
    "sort_by",
    "reverse",
    "extend",
    "set",
    "push_str",
    "dedup",
    "retain",
    "get_or_insert",
    "as_mut_ptr",
];

fn lint_program(session: &IdeSession, src: &str, out: &mut Vec<LintDiag>) {
    let used_defs: HashSet<u32> = session
        .checked
        .facts
        .iter()
        .filter(|f| !f.is_def && f.file.is_empty())
        .map(|f| f.def)
        .collect();

    let mut mutated_defs = HashSet::new();
    collect_mutations(session, &session.checked.program.items, &mut mutated_defs);

    let mut used_names = HashSet::new();
    collect_referenced_names(session, &session.checked.program.items, &mut used_names);

    for item in &session.checked.program.items {
        if let Item::Use(u) = item {
            if let Some(last) = u.path.segs.last() {
                if !last.name.starts_with('_') && !used_names.contains(&last.name) {
                    let end_col = last
                        .span
                        .col
                        .saturating_add(last.name.chars().count() as u32);
                    out.push(LintDiag {
                        file: String::new(),
                        code: "W_UNUSED_IMPORT".into(),
                        line: u.path.span.line,
                        col: u.path.span.col,
                        end_col,
                        message: format!("unused import `{}`", last.name),
                        fix: None,
                        fix_title: None,
                        fix_line: 0,
                        fix_col: 0,
                        fix_end_col: 0,
                    });
                }
            }
        }
    }

    lint_items(
        session,
        src,
        &session.checked.program.items,
        &used_defs,
        &mutated_defs,
        out,
    );
}

fn lint_items(
    session: &IdeSession,
    src: &str,
    items: &[Item],
    used_defs: &HashSet<u32>,
    mutated_defs: &HashSet<u32>,
    out: &mut Vec<LintDiag>,
) {
    for item in items {
        match item {
            Item::Fn(f) => {
                for p in &f.params {
                    if let Some(def) = &p.default {
                        lint_expr(session, src, def, used_defs, mutated_defs, out);
                    }
                }
                if let Some(body) = &f.body {
                    lint_block(session, src, body, used_defs, mutated_defs, out);
                }
            }
            Item::Impl(im) => {
                for f in &im.fns {
                    for p in &f.params {
                        if let Some(def) = &p.default {
                            lint_expr(session, src, def, used_defs, mutated_defs, out);
                        }
                    }
                    if let Some(body) = &f.body {
                        lint_block(session, src, body, used_defs, mutated_defs, out);
                    }
                }
            }
            Item::Const(c) => lint_expr(session, src, &c.expr, used_defs, mutated_defs, out),
            Item::Static(s) => lint_expr(session, src, &s.expr, used_defs, mutated_defs, out),
            Item::Mod(m) if m.origin.is_empty() => {
                if let Some(nested) = &m.items {
                    lint_items(session, src, nested, used_defs, mutated_defs, out);
                }
            }
            _ => {}
        }
    }
}

fn lint_block(
    session: &IdeSession,
    src: &str,
    block: &Block,
    used_defs: &HashSet<u32>,
    mutated_defs: &HashSet<u32>,
    out: &mut Vec<LintDiag>,
) {
    let mut terminated = false;
    let mut reported_unreachable = false;
    for stmt in &block.stmts {
        if terminated && !reported_unreachable {
            reported_unreachable = true;
            let end_col = line_trimmed_end_col(src, stmt.span.line).max(token_end(
                src,
                stmt.span.line,
                stmt.span.col,
            ));
            out.push(LintDiag {
                file: String::new(),
                code: "W_UNREACHABLE".into(),
                line: stmt.span.line,
                col: stmt.span.col,
                end_col,
                message: "unreachable statement".into(),
                fix: None,
                fix_title: None,
                fix_line: 0,
                fix_col: 0,
                fix_end_col: 0,
            });
        }
        lint_stmt(session, src, stmt, used_defs, mutated_defs, out);
        if matches!(
            stmt.kind,
            StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue
        ) {
            terminated = true;
        }
    }
}

fn lint_stmt(
    session: &IdeSession,
    src: &str,
    stmt: &Stmt,
    used_defs: &HashSet<u32>,
    mutated_defs: &HashSet<u32>,
    out: &mut Vec<LintDiag>,
) {
    match &stmt.kind {
        StmtKind::Let {
            mutable, pat, init, ..
        } => {
            lint_expr(session, src, init, used_defs, mutated_defs, out);
            let mut binds = Vec::new();
            collect_pat_binds(pat, &mut binds);
            for (name, nspan) in binds {
                let Some(def_fact) = find_local_def(session, nspan.line, nspan.col, &name) else {
                    continue;
                };
                if !name.starts_with('_') && !used_defs.contains(&def_fact.def) {
                    let end_col = nspan.col.saturating_add(name.chars().count() as u32);
                    out.push(LintDiag {
                        file: String::new(),
                        code: "W_UNUSED_VAR".into(),
                        line: nspan.line,
                        col: nspan.col,
                        end_col,
                        message: format!("unused variable `{name}`"),
                        fix: Some(format!("_{name}")),
                        fix_title: Some("Prefix with _".into()),
                        fix_line: nspan.line,
                        fix_col: nspan.col,
                        fix_end_col: end_col,
                    });
                }
                if *mutable && !mutated_defs.contains(&def_fact.def) {
                    if let Some((mut_col, del_end_col)) = find_mut_span(src, stmt.span, nspan) {
                        out.push(LintDiag {
                            file: String::new(),
                            code: "W_UNUSED_MUT".into(),
                            line: stmt.span.line,
                            col: mut_col,
                            end_col: mut_col + 3,
                            message: format!("variable `{name}` does not need to be mutable"),
                            fix: Some(String::new()),
                            fix_title: Some("Remove mut".into()),
                            fix_line: stmt.span.line,
                            fix_col: mut_col,
                            fix_end_col: del_end_col,
                        });
                    }
                }
            }
        }
        StmtKind::Const { expr, .. }
        | StmtKind::Defer(expr)
        | StmtKind::Return(expr)
        | StmtKind::Expr(expr) => {
            lint_expr(session, src, expr, used_defs, mutated_defs, out);
        }
        StmtKind::While { cond, body } => {
            lint_expr(session, src, cond, used_defs, mutated_defs, out);
            lint_block(session, src, body, used_defs, mutated_defs, out);
        }
        StmtKind::Loop { body } | StmtKind::Unsafe { body } => {
            lint_block(session, src, body, used_defs, mutated_defs, out);
        }
        StmtKind::For {
            start,
            end,
            parallel,
            body,
            ..
        } => {
            lint_expr(session, src, start, used_defs, mutated_defs, out);
            lint_expr(session, src, end, used_defs, mutated_defs, out);
            if let Some(Some(t)) = parallel {
                lint_expr(session, src, t, used_defs, mutated_defs, out);
            }
            lint_block(session, src, body, used_defs, mutated_defs, out);
        }
        StmtKind::ForIn { iter, body, .. } => {
            lint_expr(session, src, iter, used_defs, mutated_defs, out);
            lint_block(session, src, body, used_defs, mutated_defs, out);
        }
        StmtKind::If { cond, then, els } => {
            lint_expr(session, src, cond, used_defs, mutated_defs, out);
            lint_block(session, src, then, used_defs, mutated_defs, out);
            if let Some(Else::Block(b)) = els {
                lint_block(session, src, b, used_defs, mutated_defs, out);
            } else if let Some(Else::If(s)) = els {
                lint_stmt(session, src, s, used_defs, mutated_defs, out);
            }
        }
        StmtKind::Assign { place, expr, .. } => {
            lint_expr(session, src, place, used_defs, mutated_defs, out);
            lint_expr(session, src, expr, used_defs, mutated_defs, out);
        }
        StmtKind::Select { arms } => {
            for arm in arms {
                match &arm.kind {
                    SelectArmKind::Recv { channel, .. } => {
                        lint_expr(session, src, channel, used_defs, mutated_defs, out);
                    }
                    SelectArmKind::Timeout(ms) => {
                        lint_expr(session, src, ms, used_defs, mutated_defs, out);
                    }
                }
                lint_block(session, src, &arm.body, used_defs, mutated_defs, out);
            }
        }
        StmtKind::Break | StmtKind::Continue => {}
    }
}

fn lint_expr(
    session: &IdeSession,
    src: &str,
    expr: &Expr,
    used_defs: &HashSet<u32>,
    mutated_defs: &HashSet<u32>,
    out: &mut Vec<LintDiag>,
) {
    if let ExprKind::Binary {
        op: op @ (BinOp::Eq | BinOp::Ne),
        left,
        right,
    } = &expr.kind
    {
        if let Some(diag) = redundant_bool_diag(src, *op, left, right) {
            out.push(diag);
        }
    }
    match &expr.kind {
        ExprKind::Unary { expr, .. } | ExprKind::Try(expr) | ExprKind::Cast { expr, .. } => {
            lint_expr(session, src, expr, used_defs, mutated_defs, out);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Coalesce { left, right } => {
            lint_expr(session, src, left, used_defs, mutated_defs, out);
            lint_expr(session, src, right, used_defs, mutated_defs, out);
        }
        ExprKind::Call { callee, args, .. } => {
            lint_expr(session, src, callee, used_defs, mutated_defs, out);
            for a in args {
                lint_expr(session, src, a, used_defs, mutated_defs, out);
            }
        }
        ExprKind::Field { expr, .. } | ExprKind::Let { expr, .. } => {
            lint_expr(session, src, expr, used_defs, mutated_defs, out);
        }
        ExprKind::Index { expr, index } => {
            lint_expr(session, src, expr, used_defs, mutated_defs, out);
            lint_expr(session, src, index, used_defs, mutated_defs, out);
        }
        ExprKind::Struct { fields, base, .. } => {
            for (_, v) in fields {
                lint_expr(session, src, v, used_defs, mutated_defs, out);
            }
            if let Some(b) = base {
                lint_expr(session, src, b, used_defs, mutated_defs, out);
            }
        }
        ExprKind::Match { expr, arms } => {
            lint_expr(session, src, expr, used_defs, mutated_defs, out);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    lint_expr(session, src, guard, used_defs, mutated_defs, out);
                }
                lint_expr(session, src, &arm.expr, used_defs, mutated_defs, out);
                if let Some(block) = &arm.block {
                    lint_block(session, src, block, used_defs, mutated_defs, out);
                }
            }
        }
        ExprKind::If(stmt) => lint_stmt(session, src, stmt, used_defs, mutated_defs, out),
        ExprKind::Closure { body, .. } => {
            lint_expr(session, src, body, used_defs, mutated_defs, out);
        }
        ExprKind::Tuple(xs) | ExprKind::List(xs) => {
            for x in xs {
                lint_expr(session, src, x, used_defs, mutated_defs, out);
            }
        }
        ExprKind::ListComp {
            expr, iter, cond, ..
        } => {
            lint_expr(session, src, iter, used_defs, mutated_defs, out);
            if let Some(c) = cond {
                lint_expr(session, src, c, used_defs, mutated_defs, out);
            }
            lint_expr(session, src, expr, used_defs, mutated_defs, out);
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                lint_expr(session, src, k, used_defs, mutated_defs, out);
                lint_expr(session, src, v, used_defs, mutated_defs, out);
            }
        }
        ExprKind::Repeat { value, count } => {
            lint_expr(session, src, value, used_defs, mutated_defs, out);
            lint_expr(session, src, count, used_defs, mutated_defs, out);
        }
        ExprKind::Range { start, end, .. } => {
            lint_expr(session, src, start, used_defs, mutated_defs, out);
            lint_expr(session, src, end, used_defs, mutated_defs, out);
        }
        ExprKind::Interp(parts) => {
            for part in parts {
                if let InterpPart::Hole(hole) = part {
                    lint_expr(session, src, hole, used_defs, mutated_defs, out);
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

fn redundant_bool_diag(src: &str, op: BinOp, left: &Expr, right: &Expr) -> Option<LintDiag> {
    let (inner, bool_val, bool_on_right) = match (&left.kind, &right.kind) {
        (_, ExprKind::Bool(b)) => (left, *b, true),
        (ExprKind::Bool(b), _) => (right, *b, false),
        _ => return None,
    };
    let line = left.span.line;
    let negate = (op == BinOp::Eq && !bool_val) || (op == BinOp::Ne && bool_val);
    let op_str = if op == BinOp::Eq { "==" } else { "!=" };
    let mut diag = LintDiag {
        file: String::new(),
        code: "W_REDUNDANT_BOOL".into(),
        line,
        col: left.span.col,
        end_col: left.span.col + 1,
        message: format!("redundant comparison with boolean literal `{bool_val}`"),
        fix: None,
        fix_title: None,
        fix_line: 0,
        fix_col: 0,
        fix_end_col: 0,
    };

    if right.span.line != line {
        return Some(diag);
    }
    let text = line_text(src, line)?;
    let bytes = text.as_bytes();
    let op_bytes = op_str.as_bytes();

    if bool_on_right {
        let right_idx = (right.span.col.saturating_sub(1) as usize).min(bytes.len());
        let left_idx = (left.span.col.saturating_sub(1) as usize).min(right_idx);
        let op_pos = find_op_before(text, left_idx, right_idx, op_bytes)?;
        let start_idx = expand_left_parens(bytes, left_idx, op_pos);
        let raw_inner = text[start_idx..op_pos].trim();
        let bool_len = if bool_val { 4 } else { 5 };
        let end_col = right.span.col + bool_len;
        let replacement = format_bool_fix(raw_inner, inner, negate);
        diag.col = (start_idx as u32) + 1;
        diag.end_col = end_col;
        diag.fix = Some(replacement);
        diag.fix_title = Some("Simplify boolean comparison".into());
        diag.fix_line = line;
        diag.fix_col = diag.col;
        diag.fix_end_col = end_col;
    } else {
        let bool_idx = (left.span.col.saturating_sub(1) as usize).min(bytes.len());
        let right_idx = (right.span.col.saturating_sub(1) as usize).min(bytes.len());
        let _op_pos = find_op_before(text, bool_idx, right_idx, op_bytes)?;
        let (end_l, mut end_c) = expr_end_in_src(src, inner);
        if end_l != line {
            return Some(diag);
        }
        let mut end_idx = (end_c.saturating_sub(1) as usize).min(bytes.len());
        // Include closing `)` if `inner` was parenthesized (e.g. `true == (a > 0)`).
        let before_inner = text[bool_idx..right_idx].trim_end();
        if before_inner.ends_with('(') && bytes.get(end_idx) == Some(&b')') {
            end_idx += 1;
            end_c += 1;
        }
        let raw_inner = text[right_idx..end_idx].trim();
        let replacement = format_bool_fix(raw_inner, inner, negate);
        diag.end_col = end_c;
        diag.fix = Some(replacement);
        diag.fix_title = Some("Simplify boolean comparison".into());
        diag.fix_line = line;
        diag.fix_col = diag.col;
        diag.fix_end_col = end_c;
    }
    Some(diag)
}

fn find_op_before(text: &str, start: usize, limit: usize, op: &[u8]) -> Option<usize> {
    let slice = &text.as_bytes()[start..limit];
    slice
        .windows(op.len())
        .rposition(|w| w == op)
        .map(|p| start + p)
}

fn expand_left_parens(bytes: &[u8], mut start: usize, end: usize) -> usize {
    let mut depth = 0i32;
    for &b in &bytes[start..end] {
        if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
        }
    }
    while depth < 0 && start > 0 {
        let mut p = start;
        while p > 0 && bytes[p - 1].is_ascii_whitespace() {
            p -= 1;
        }
        if p > 0 && bytes[p - 1] == b'(' {
            start = p - 1;
            depth += 1;
        } else {
            break;
        }
    }
    start
}

fn format_bool_fix(raw: &str, expr: &Expr, negate: bool) -> String {
    if !negate {
        return raw.to_string();
    }
    let already_wrapped = raw.starts_with('(') && raw.ends_with(')');
    let simple = matches!(
        expr.kind,
        ExprKind::Path(_)
            | ExprKind::Bool(_)
            | ExprKind::Call { .. }
            | ExprKind::Field { .. }
            | ExprKind::Index { .. }
            | ExprKind::Try(_)
    );
    if already_wrapped || simple {
        format!("!{raw}")
    } else {
        format!("!({raw})")
    }
}

fn collect_pat_binds(pat: &Pat, out: &mut Vec<(String, Span)>) {
    match pat {
        Pat::Bind(name, span) => out.push((name.clone(), *span)),
        Pat::Tuple(ps, _) | Pat::Or(ps) => {
            for p in ps {
                collect_pat_binds(p, out);
            }
        }
        Pat::Variant { fields, .. } => {
            for p in fields {
                collect_pat_binds(p, out);
            }
        }
        Pat::Struct { fields, .. } => {
            for (_, sub) in fields {
                if let Some(p) = sub {
                    collect_pat_binds(p, out);
                }
            }
        }
        Pat::Wild | Pat::Lit(_) | Pat::Range { .. } => {}
    }
}

fn find_local_def<'a>(
    session: &'a IdeSession,
    line: u32,
    col: u32,
    name: &str,
) -> Option<&'a Fact> {
    session.checked.facts.iter().find(|f| {
        f.is_def
            && f.file.is_empty()
            && f.kind == F_LOCAL
            && f.line == line
            && f.col == col
            && f.name == name
    })
}

fn find_mut_span(src: &str, let_span: Span, name_span: Span) -> Option<(u32, u32)> {
    if let_span.line != name_span.line {
        return None;
    }
    let text = line_text(src, let_span.line)?;
    let start = let_span.col.saturating_sub(1) as usize;
    let limit = (name_span.col.saturating_sub(1) as usize).min(text.len());
    if start >= limit {
        return None;
    }
    let slice = &text[start..limit];
    let rel = slice.find("mut")?;
    let abs = start + rel;
    let mut del_end = abs + 3;
    if text.as_bytes().get(del_end) == Some(&b' ') {
        del_end += 1;
    }
    Some(((abs as u32) + 1, (del_end as u32) + 1))
}

fn line_trimmed_end_col(src: &str, line: u32) -> u32 {
    let Some(text) = line_text(src, line) else {
        return 1;
    };
    (text.trim_end().chars().count() as u32) + 1
}

fn collect_mutations(session: &IdeSession, items: &[Item], mutated: &mut HashSet<u32>) {
    for item in items {
        match item {
            Item::Fn(f) => {
                if let Some(body) = &f.body {
                    collect_block_mutations(session, body, mutated);
                }
            }
            Item::Impl(im) => {
                for f in &im.fns {
                    if let Some(body) = &f.body {
                        collect_block_mutations(session, body, mutated);
                    }
                }
            }
            Item::Mod(m) if m.origin.is_empty() => {
                if let Some(nested) = &m.items {
                    collect_mutations(session, nested, mutated);
                }
            }
            _ => {}
        }
    }
}

fn collect_block_mutations(session: &IdeSession, block: &Block, mutated: &mut HashSet<u32>) {
    for stmt in &block.stmts {
        collect_stmt_mutations(session, stmt, mutated);
    }
}

fn collect_stmt_mutations(session: &IdeSession, stmt: &Stmt, mutated: &mut HashSet<u32>) {
    match &stmt.kind {
        StmtKind::Assign { place, expr, .. } => {
            mark_place_mutated(session, place, mutated);
            collect_expr_mutations(session, place, mutated);
            collect_expr_mutations(session, expr, mutated);
        }
        StmtKind::Let { init, .. } => collect_expr_mutations(session, init, mutated),
        StmtKind::Const { expr, .. }
        | StmtKind::Defer(expr)
        | StmtKind::Return(expr)
        | StmtKind::Expr(expr) => {
            collect_expr_mutations(session, expr, mutated);
        }
        StmtKind::While { cond, body } => {
            collect_expr_mutations(session, cond, mutated);
            collect_block_mutations(session, body, mutated);
        }
        StmtKind::Loop { body } | StmtKind::Unsafe { body } => {
            collect_block_mutations(session, body, mutated);
        }
        StmtKind::For {
            start,
            end,
            parallel,
            body,
            ..
        } => {
            collect_expr_mutations(session, start, mutated);
            collect_expr_mutations(session, end, mutated);
            if let Some(Some(t)) = parallel {
                collect_expr_mutations(session, t, mutated);
            }
            collect_block_mutations(session, body, mutated);
        }
        StmtKind::ForIn { iter, body, .. } => {
            collect_expr_mutations(session, iter, mutated);
            collect_block_mutations(session, body, mutated);
        }
        StmtKind::If { cond, then, els } => {
            collect_expr_mutations(session, cond, mutated);
            collect_block_mutations(session, then, mutated);
            if let Some(Else::Block(b)) = els {
                collect_block_mutations(session, b, mutated);
            } else if let Some(Else::If(s)) = els {
                collect_stmt_mutations(session, s, mutated);
            }
        }
        StmtKind::Select { arms } => {
            for arm in arms {
                match &arm.kind {
                    SelectArmKind::Recv { channel, .. } => {
                        collect_expr_mutations(session, channel, mutated)
                    }
                    SelectArmKind::Timeout(ms) => collect_expr_mutations(session, ms, mutated),
                }
                collect_block_mutations(session, &arm.body, mutated);
            }
        }
        StmtKind::Break | StmtKind::Continue => {}
    }
}

fn collect_expr_mutations(session: &IdeSession, expr: &Expr, mutated: &mut HashSet<u32>) {
    match &expr.kind {
        ExprKind::Call {
            callee,
            args,
            arg_names,
        } => {
            match &callee.kind {
                ExprKind::Field {
                    expr: recv,
                    name,
                    at,
                } => {
                    if let Some(func) = find_method_info(session, expr.id, recv, name, *at) {
                        if func.params.first().is_some_and(|p| p.mode == Mode::W) {
                            mark_place_mutated(session, recv, mutated);
                        }
                        mark_call_w_args(
                            session,
                            expr.id,
                            &func.params[1..],
                            args,
                            arg_names,
                            mutated,
                        );
                    } else if MUTATING_STD_METHODS.contains(&name.as_str()) {
                        mark_place_mutated(session, recv, mutated);
                    }
                }
                ExprKind::Path(path) => {
                    if let Some(func) = find_fn_info(session, path) {
                        mark_call_w_args(session, expr.id, &func.params, args, arg_names, mutated);
                    }
                }
                _ => {}
            }
            collect_expr_mutations(session, callee, mutated);
            for a in args {
                collect_expr_mutations(session, a, mutated);
            }
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::Field { expr, .. }
        | ExprKind::Cast { expr, .. }
        | ExprKind::Let { expr, .. } => collect_expr_mutations(session, expr, mutated),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Coalesce { left, right }
        | ExprKind::Index {
            expr: left,
            index: right,
        }
        | ExprKind::Repeat {
            value: left,
            count: right,
        }
        | ExprKind::Range {
            start: left,
            end: right,
            ..
        } => {
            collect_expr_mutations(session, left, mutated);
            collect_expr_mutations(session, right, mutated);
        }
        ExprKind::Struct { fields, base, .. } => {
            for (_, v) in fields {
                collect_expr_mutations(session, v, mutated);
            }
            if let Some(b) = base {
                collect_expr_mutations(session, b, mutated);
            }
        }
        ExprKind::Match { expr, arms } => {
            collect_expr_mutations(session, expr, mutated);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_expr_mutations(session, g, mutated);
                }
                collect_expr_mutations(session, &arm.expr, mutated);
                if let Some(b) = &arm.block {
                    collect_block_mutations(session, b, mutated);
                }
            }
        }
        ExprKind::If(stmt) => collect_stmt_mutations(session, stmt, mutated),
        ExprKind::Closure { body, .. } => collect_expr_mutations(session, body, mutated),
        ExprKind::Tuple(xs) | ExprKind::List(xs) => {
            for x in xs {
                collect_expr_mutations(session, x, mutated);
            }
        }
        ExprKind::ListComp {
            expr, iter, cond, ..
        } => {
            collect_expr_mutations(session, iter, mutated);
            if let Some(c) = cond {
                collect_expr_mutations(session, c, mutated);
            }
            collect_expr_mutations(session, expr, mutated);
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                collect_expr_mutations(session, k, mutated);
                collect_expr_mutations(session, v, mutated);
            }
        }
        ExprKind::Interp(parts) => {
            for p in parts {
                if let InterpPart::Hole(h) = p {
                    collect_expr_mutations(session, h, mutated);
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

fn mark_place_mutated(session: &IdeSession, place: &Expr, mutated: &mut HashSet<u32>) {
    if let Some((name, span)) = root_ident_span(place) {
        if let Some(fact) = session.checked.facts.iter().rev().find(|f| {
            f.file.is_empty() && f.line == span.line && f.col == span.col && f.name == name
        }) {
            mutated.insert(fact.def);
        }
    }
}

fn root_ident_span(expr: &Expr) -> Option<(&str, Span)> {
    match &expr.kind {
        ExprKind::Path(p) if p.segs.len() == 1 => Some((&p.segs[0].name, p.segs[0].span)),
        ExprKind::Field { expr, .. } | ExprKind::Index { expr, .. } => root_ident_span(expr),
        _ => None,
    }
}

fn mark_call_w_args(
    session: &IdeSession,
    call_id: u32,
    params: &[check::ParamInfo],
    args: &[Expr],
    arg_names: &[Option<String>],
    mutated: &mut HashSet<u32>,
) {
    if let Some(resolved) = session.checked.resolved_calls.get(&call_id) {
        for (p, arg) in params.iter().zip(resolved.iter()) {
            if p.mode == Mode::W {
                mark_place_mutated(session, arg, mutated);
            }
        }
        return;
    }
    for (idx, arg) in args.iter().enumerate() {
        let param = arg_names
            .get(idx)
            .and_then(Option::as_ref)
            .and_then(|aname| params.iter().find(|p| &p.name == aname))
            .or_else(|| params.get(idx));
        if param.is_some_and(|p| p.mode == Mode::W) {
            mark_place_mutated(session, arg, mutated);
        }
    }
}

fn find_fn_info<'a>(session: &'a IdeSession, path: &Path) -> Option<&'a FuncInfo> {
    if let Some(last) = path.segs.last() {
        if let Some(fact) = session.checked.facts.iter().rev().find(|f| {
            f.file.is_empty()
                && f.line == last.span.line
                && f.col == last.span.col
                && f.name == last.name
        }) {
            if let Some(func) = session
                .checked
                .index
                .funcs
                .iter()
                .find(|f| f.fact == fact.def)
            {
                return Some(func);
            }
        }
    }
    let segs: Vec<String> = path.segs.iter().map(|s| s.name.clone()).collect();
    session.checked.index.funcs.iter().find(|f| {
        f.path == segs
            || (segs.len() == 1
                && f.path.last() == segs.last()
                && f.params.iter().all(|p| p.name != "self"))
    })
}

fn find_method_info<'a>(
    session: &'a IdeSession,
    call_id: u32,
    recv: &Expr,
    name: &str,
    at: Span,
) -> Option<&'a FuncInfo> {
    if let Some(func) = session.checked.trait_calls.get(&call_id) {
        return Some(func);
    }
    if let Some(fact) = session
        .checked
        .facts
        .iter()
        .rev()
        .find(|f| f.file.is_empty() && f.line == at.line && f.col == at.col && f.name == name)
    {
        if let Some(func) = session
            .checked
            .index
            .funcs
            .iter()
            .find(|f| f.fact == fact.def)
        {
            return Some(func);
        }
    }
    if let Some(ty) = session.checked.exprs.get(&recv.id) {
        let tkey = type_impl_key(ty);
        if let Some(func) = session.checked.index.funcs.iter().find(|f| {
            f.path.len() >= 2
                && f.path[f.path.len() - 2] == tkey
                && f.path.last().map(String::as_str) == Some(name)
        }) {
            return Some(func);
        }
    }
    None
}

fn collect_referenced_names(session: &IdeSession, items: &[Item], out: &mut HashSet<String>) {
    for item in items {
        match item {
            Item::Use(_) => {}
            Item::Fn(f) => {
                for (_, bs) in &f.generic_bounds {
                    out.extend(bs.iter().cloned());
                }
                for p in &f.params {
                    if let Some(ty) = &p.ty {
                        collect_type_names(ty, out);
                    }
                    if let Some(def) = &p.default {
                        collect_expr_names(session, def, out);
                    }
                }
                if let Some(ret) = &f.ret {
                    collect_type_names(ret, out);
                }
                if let Some(body) = &f.body {
                    collect_block_names(session, body, out);
                }
            }
            Item::Struct(s) => {
                for field in &s.fields {
                    collect_type_names(&field.ty, out);
                }
            }
            Item::Enum(e) => {
                for v in &e.variants {
                    for ty in &v.fields {
                        collect_type_names(ty, out);
                    }
                }
            }
            Item::Trait(tr) => {
                for f in &tr.fns {
                    for p in &f.params {
                        if let Some(ty) = &p.ty {
                            collect_type_names(ty, out);
                        }
                    }
                    if let Some(ret) = &f.ret {
                        collect_type_names(ret, out);
                    }
                }
            }
            Item::Impl(im) => {
                if let Some(tr) = &im.trait_name {
                    out.insert(tr.clone());
                }
                collect_type_names(&im.ty, out);
                for f in &im.fns {
                    for (_, bs) in &f.generic_bounds {
                        out.extend(bs.iter().cloned());
                    }
                    for p in &f.params {
                        if let Some(ty) = &p.ty {
                            collect_type_names(ty, out);
                        }
                    }
                    if let Some(ret) = &f.ret {
                        collect_type_names(ret, out);
                    }
                    if let Some(body) = &f.body {
                        collect_block_names(session, body, out);
                    }
                }
            }
            Item::Const(c) => {
                if let Some(ty) = &c.ty {
                    collect_type_names(ty, out);
                }
                collect_expr_names(session, &c.expr, out);
            }
            Item::Static(s) => {
                if let Some(ty) = &s.ty {
                    collect_type_names(ty, out);
                }
                collect_expr_names(session, &s.expr, out);
            }
            Item::Extern(ex) => {
                for f in &ex.fns {
                    for p in &f.params {
                        if let Some(ty) = &p.ty {
                            collect_type_names(ty, out);
                        }
                    }
                    if let Some(ret) = &f.ret {
                        collect_type_names(ret, out);
                    }
                }
            }
            Item::Mod(m) if m.origin.is_empty() => {
                if let Some(nested) = &m.items {
                    collect_referenced_names(session, nested, out);
                }
            }
            Item::Mod(_) => {}
        }
    }
}

fn collect_type_names(ty: &Type, out: &mut HashSet<String>) {
    match &ty.kind {
        TypeKind::Path(path, args) => {
            if let Some(first) = path.segs.first() {
                out.insert(first.name.clone());
            }
            for seg in &path.segs {
                for t in &seg.tys {
                    collect_type_names(t, out);
                }
            }
            for a in args {
                collect_type_names(a, out);
            }
        }
        TypeKind::Bang(a, b) => {
            collect_type_names(a, out);
            collect_type_names(b, out);
        }
        TypeKind::Union(xs) | TypeKind::Tuple(xs) => {
            for t in xs {
                collect_type_names(t, out);
            }
        }
        TypeKind::Array(t, _) | TypeKind::Ptr { inner: t, .. } => collect_type_names(t, out),
        TypeKind::Fn { params, ret } => {
            for p in params {
                collect_type_names(p, out);
            }
            collect_type_names(ret, out);
        }
        TypeKind::Dyn(tr) => {
            out.insert(tr.clone());
        }
    }
}

fn collect_pat_names(session: &IdeSession, pat: &Pat, out: &mut HashSet<String>) {
    match pat {
        Pat::Variant { name, fields, .. } => {
            out.insert(name.clone());
            for p in fields {
                collect_pat_names(session, p, out);
            }
        }
        Pat::Struct { path, fields, .. } => {
            if let Some(first) = path.first() {
                out.insert(first.clone());
            }
            for (_, sub) in fields {
                if let Some(p) = sub {
                    collect_pat_names(session, p, out);
                }
            }
        }
        Pat::Tuple(ps, _) | Pat::Or(ps) => {
            for p in ps {
                collect_pat_names(session, p, out);
            }
        }
        Pat::Lit(e) => collect_expr_names(session, e, out),
        Pat::Wild | Pat::Bind(_, _) | Pat::Range { .. } => {}
    }
}

fn collect_block_names(session: &IdeSession, block: &Block, out: &mut HashSet<String>) {
    for stmt in &block.stmts {
        collect_stmt_names(session, stmt, out);
    }
}

fn collect_stmt_names(session: &IdeSession, stmt: &Stmt, out: &mut HashSet<String>) {
    match &stmt.kind {
        StmtKind::Let { pat, ty, init, .. } => {
            collect_pat_names(session, pat, out);
            if let Some(t) = ty {
                collect_type_names(t, out);
            }
            collect_expr_names(session, init, out);
        }
        StmtKind::Const { ty, expr, .. } => {
            if let Some(t) = ty {
                collect_type_names(t, out);
            }
            collect_expr_names(session, expr, out);
        }
        StmtKind::Defer(e) | StmtKind::Return(e) | StmtKind::Expr(e) => {
            collect_expr_names(session, e, out);
        }
        StmtKind::While { cond, body } => {
            collect_expr_names(session, cond, out);
            collect_block_names(session, body, out);
        }
        StmtKind::Loop { body } | StmtKind::Unsafe { body } => {
            collect_block_names(session, body, out);
        }
        StmtKind::For {
            start,
            end,
            parallel,
            body,
            ..
        } => {
            collect_expr_names(session, start, out);
            collect_expr_names(session, end, out);
            if let Some(Some(t)) = parallel {
                collect_expr_names(session, t, out);
            }
            collect_block_names(session, body, out);
        }
        StmtKind::ForIn { pat, iter, body } => {
            collect_pat_names(session, pat, out);
            collect_expr_names(session, iter, out);
            collect_block_names(session, body, out);
        }
        StmtKind::If { cond, then, els } => {
            collect_expr_names(session, cond, out);
            collect_block_names(session, then, out);
            if let Some(Else::Block(b)) = els {
                collect_block_names(session, b, out);
            } else if let Some(Else::If(s)) = els {
                collect_stmt_names(session, s, out);
            }
        }
        StmtKind::Assign { place, expr, .. } => {
            collect_expr_names(session, place, out);
            collect_expr_names(session, expr, out);
        }
        StmtKind::Select { arms } => {
            for arm in arms {
                match &arm.kind {
                    SelectArmKind::Recv { channel, .. } => {
                        collect_expr_names(session, channel, out)
                    }
                    SelectArmKind::Timeout(ms) => collect_expr_names(session, ms, out),
                }
                collect_block_names(session, &arm.body, out);
            }
        }
        StmtKind::Break | StmtKind::Continue => {}
    }
}

fn collect_expr_names(session: &IdeSession, expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Path(path) => {
            if path.segs.len() == 1 {
                let seg = &path.segs[0];
                let is_local = session
                    .hit("", seg.span.line, seg.span.col)
                    .is_some_and(|f| matches!(f.kind, F_LOCAL | F_PARAM));
                if !is_local {
                    out.insert(seg.name.clone());
                }
            } else if let Some(first) = path.segs.first() {
                out.insert(first.name.clone());
            }
            for seg in &path.segs {
                for t in &seg.tys {
                    collect_type_names(t, out);
                }
            }
        }
        ExprKind::Struct { path, fields, base } => {
            if let Some(first) = path.segs.first() {
                out.insert(first.name.clone());
            }
            for (_, v) in fields {
                collect_expr_names(session, v, out);
            }
            if let Some(b) = base {
                collect_expr_names(session, b, out);
            }
        }
        ExprKind::Cast { expr, ty } => {
            collect_expr_names(session, expr, out);
            collect_type_names(ty, out);
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::Field { expr, .. }
        | ExprKind::Let { expr, .. } => collect_expr_names(session, expr, out),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Coalesce { left, right }
        | ExprKind::Index {
            expr: left,
            index: right,
        }
        | ExprKind::Repeat {
            value: left,
            count: right,
        }
        | ExprKind::Range {
            start: left,
            end: right,
            ..
        } => {
            collect_expr_names(session, left, out);
            collect_expr_names(session, right, out);
        }
        ExprKind::Call { callee, args, .. } => {
            collect_expr_names(session, callee, out);
            for a in args {
                collect_expr_names(session, a, out);
            }
        }
        ExprKind::Match { expr, arms } => {
            collect_expr_names(session, expr, out);
            for arm in arms {
                collect_pat_names(session, &arm.pat, out);
                if let Some(g) = &arm.guard {
                    collect_expr_names(session, g, out);
                }
                collect_expr_names(session, &arm.expr, out);
                if let Some(b) = &arm.block {
                    collect_block_names(session, b, out);
                }
            }
        }
        ExprKind::If(stmt) => collect_stmt_names(session, stmt, out),
        ExprKind::Closure { params, body, .. } => {
            for (_, ty, _) in params {
                if let Some(t) = ty {
                    collect_type_names(t, out);
                }
            }
            collect_expr_names(session, body, out);
        }
        ExprKind::Tuple(xs) | ExprKind::List(xs) => {
            for x in xs {
                collect_expr_names(session, x, out);
            }
        }
        ExprKind::ListComp {
            expr,
            pat,
            iter,
            cond,
        } => {
            collect_expr_names(session, iter, out);
            collect_pat_names(session, pat, out);
            if let Some(c) = cond {
                collect_expr_names(session, c, out);
            }
            collect_expr_names(session, expr, out);
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                collect_expr_names(session, k, out);
                collect_expr_names(session, v, out);
            }
        }
        ExprKind::Interp(parts) => {
            for part in parts {
                if let InterpPart::Hole(h) = part {
                    collect_expr_names(session, h, out);
                }
            }
        }
        ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_) => {}
    }
}

// ============================================================================
//  COMPLETION METADATA TABLES — rich signatures, snippets, docs for stdlib/builtins
// ============================================================================

type CtorSpec = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

const JSON_CTORS: &[CtorSpec] = &[
    (
        "obj",
        "fn obj() Json",
        "Creates an empty JSON object.",
        Some("obj()"),
    ),
    (
        "arr",
        "fn arr() Json",
        "Creates an empty JSON array.",
        Some("arr()"),
    ),
    (
        "str",
        "fn str(s r String) Json",
        "Creates a JSON string value.",
        Some("str($1)"),
    ),
    (
        "int",
        "fn int(n r int) Json",
        "Creates a JSON integer value.",
        Some("int($1)"),
    ),
    (
        "float",
        "fn float(x r float) Json",
        "Creates a JSON floating-point value.",
        Some("float($1)"),
    ),
    (
        "bool",
        "fn bool(b r bool) Json",
        "Creates a JSON boolean value.",
        Some("bool($1)"),
    ),
    (
        "null",
        "fn null() Json",
        "Creates a JSON null value.",
        Some("null()"),
    ),
];

const HTTP_RESPONSE_CTORS: &[CtorSpec] = &[
    (
        "ok",
        "fn ok(body r String) HttpResponse",
        "Creates a 200 OK text/plain response.",
        Some("ok($1)"),
    ),
    (
        "json",
        "fn json(j r Json) HttpResponse",
        "Creates a 200 OK application/json response.",
        Some("json($1)"),
    ),
    (
        "with_status",
        "fn with_status(code r int, body r String) HttpResponse",
        "Creates an HTTP response with a custom status code.",
        Some("with_status($1, $2)"),
    ),
];

const MUTEX_CTORS: &[CtorSpec] = &[(
    "new",
    "fn new(v own T) Mutex<T>",
    "Creates a new thread-safe Arc-backed mutex wrapping v.",
    Some("new($1)"),
)];

const ATOMIC_INT_CTORS: &[CtorSpec] = &[(
    "new",
    "fn new(v r int) AtomicInt",
    "Creates a new thread-safe Arc-backed atomic integer.",
    Some("new($1)"),
)];

fn type_impl_key(ty: &check::Ty) -> String {
    match ty {
        check::Ty::Named { path, .. } => path.last().cloned().unwrap_or_default(),
        _ => ty.korr(),
    }
}

fn fn_contains_line(f: &FnItem, line: u32) -> bool {
    let start = f.span.line.min(f.name_span.line);
    let end = f
        .body
        .as_ref()
        .map(|b| block_end(b).max(start))
        .unwrap_or(start);
    line >= start && line <= end.saturating_add(1)
}

fn make_call_insert(
    name: &str,
    template: Option<&str>,
    paren_follows: bool,
) -> (Option<String>, bool) {
    if paren_follows {
        return (Some(name.to_string()), false);
    }
    match template {
        Some(snip) => {
            let is_snip = snip.contains('$');
            (Some(snip.to_string()), is_snip)
        }
        None => (None, false),
    }
}

fn fn_call_snippet(
    name: &str,
    params: &[check::ParamInfo],
    skip_self: bool,
    paren_follows: bool,
) -> (Option<String>, bool) {
    if paren_follows {
        return (Some(name.to_string()), false);
    }
    let count = if skip_self && params.first().is_some_and(|p| p.name == "self") {
        params.len().saturating_sub(1)
    } else {
        params.len()
    };
    if count == 0 {
        (Some(format!("{name}()")), false)
    } else {
        let placeholders: Vec<String> = (1..=count).map(|i| format!("${i}")).collect();
        (Some(format!("{name}({})", placeholders.join(", "))), true)
    }
}

fn std_method_info(ty: &check::Ty, name: &str) -> (String, String, Option<String>) {
    let (sig, doc, snip) = match ty {
        check::Ty::String => match name {
            "len" => (
                "len() int",
                "Returns the byte length of the string.",
                "len()",
            ),
            "is_empty" => (
                "is_empty() bool",
                "Returns true if the string has length zero.",
                "is_empty()",
            ),
            "trim" => (
                "trim() String",
                "Returns a string with leading and trailing whitespace removed.",
                "trim()",
            ),
            "split" => (
                "split(sep r String) Vec<String>",
                "Splits the string by the given separator.",
                "split($1)",
            ),
            "lines" => (
                "lines() Vec<String>",
                "Splits the string into lines.",
                "lines()",
            ),
            "chars" => (
                "chars() Vec<String>",
                "Returns the characters of the string as single-character strings.",
                "chars()",
            ),
            "bytes" => (
                "bytes() Vec<byte>",
                "Returns the raw UTF-8 bytes of the string.",
                "bytes()",
            ),
            "slice" => (
                "slice(start r int, end r int) String",
                "Returns the substring in [start, end).",
                "slice($1, $2)",
            ),
            "index_of" => (
                "index_of(sub r String) Option<int>",
                "Returns the byte index of the first occurrence of sub.",
                "index_of($1)",
            ),
            "repeat" => (
                "repeat(n r int) String",
                "Repeats the string n times.",
                "repeat($1)",
            ),
            "contains" => (
                "contains(sub r String) bool",
                "Returns true if the string contains sub.",
                "contains($1)",
            ),
            "starts_with" => (
                "starts_with(prefix r String) bool",
                "Returns true if the string starts with prefix.",
                "starts_with($1)",
            ),
            "ends_with" => (
                "ends_with(suffix r String) bool",
                "Returns true if the string ends with suffix.",
                "ends_with($1)",
            ),
            "replace" => (
                "replace(from r String, to r String) String",
                "Replaces all occurrences of from with to.",
                "replace($1, $2)",
            ),
            "to_upper" => (
                "to_upper() String",
                "Converts all ASCII/Unicode letters to uppercase.",
                "to_upper()",
            ),
            "to_lower" => (
                "to_lower() String",
                "Converts all ASCII/Unicode letters to lowercase.",
                "to_lower()",
            ),
            "parse_int" => (
                "parse_int() Result<int, String>",
                "Parses the string as a 32-bit integer.",
                "parse_int()",
            ),
            "parse_float" => (
                "parse_float() Result<float, String>",
                "Parses the string as a 64-bit float.",
                "parse_float()",
            ),
            "push_str" => (
                "push_str(s r String)",
                "Appends a string onto this mutable string.",
                "push_str($1)",
            ),
            "is_digit" => (
                "is_digit() bool",
                "Returns true if non-empty and all characters are digits.",
                "is_digit()",
            ),
            "is_alpha" => (
                "is_alpha() bool",
                "Returns true if non-empty and all characters are alphabetic.",
                "is_alpha()",
            ),
            _ => (name, "", name),
        },
        check::Ty::Vec(elem) => {
            let t = elem.korr();
            let (detail, doc, snip) = match name {
                "push" => (
                    format!("push(value own {t})"),
                    "Appends an element to the back of the vector.",
                    "push($1)",
                ),
                "pop" => (
                    format!("pop() Option<{t}>"),
                    "Removes and returns the last element, or None if empty.",
                    "pop()",
                ),
                "len" => (
                    "len() int".into(),
                    "Returns the number of elements in the vector.",
                    "len()",
                ),
                "is_empty" => (
                    "is_empty() bool".into(),
                    "Returns true if the vector contains no elements.",
                    "is_empty()",
                ),
                "get" => (
                    format!("get(index r int) Option<{t}>"),
                    "Returns the element at index, or None if out of bounds.",
                    "get($1)",
                ),
                "first" => (
                    format!("first() Option<{t}>"),
                    "Returns the first element, or None if empty.",
                    "first()",
                ),
                "last" => (
                    format!("last() Option<{t}>"),
                    "Returns the last element, or None if empty.",
                    "last()",
                ),
                "clear" => (
                    "clear()".into(),
                    "Removes all elements from the vector.",
                    "clear()",
                ),
                "slice" => (
                    format!("slice(start r int, end r int) Vec<{t}>"),
                    "Returns a new vector from [start, end).",
                    "slice($1, $2)",
                ),
                "insert" => (
                    format!("insert(index r int, value own {t})"),
                    "Inserts an element at index, shifting later elements right.",
                    "insert($1, $2)",
                ),
                "remove" => (
                    format!("remove(index r int) {t}"),
                    "Removes and returns the element at index.",
                    "remove($1)",
                ),
                "contains" => (
                    format!("contains(value r {t}) bool"),
                    "Returns true if the vector contains value.",
                    "contains($1)",
                ),
                "sort" => (
                    "sort()".into(),
                    "Sorts the vector in ascending order.",
                    "sort()",
                ),
                "sort_by" => (
                    format!("sort_by(cmp fn({t}, {t}) int)"),
                    "Sorts the vector using a comparator closure.",
                    "sort_by($1)",
                ),
                "reverse" => (
                    "reverse()".into(),
                    "Reverses the order of elements in place.",
                    "reverse()",
                ),
                "extend" => (
                    format!("extend(other own Vec<{t}>)"),
                    "Appends all elements from another vector.",
                    "extend($1)",
                ),
                "join" => (
                    "join(sep r String) String".into(),
                    "Joins a Vec<String> with separator sep.",
                    "join($1)",
                ),
                "iter" => (
                    format!("iter() Iter<{t}>"),
                    "Returns an iterator over the elements.",
                    "iter()",
                ),
                "dedup" => (
                    "dedup()".into(),
                    "Removes consecutive duplicate elements in place.",
                    "dedup()",
                ),
                "retain" => (
                    format!("retain(pred fn({t}) bool)"),
                    "Retains only elements satisfying predicate pred.",
                    "retain($1)",
                ),
                "chunk" => (
                    format!("chunk(size r int) Vec<Vec<{t}>>"),
                    "Splits the vector into chunks of at most size elements.",
                    "chunk($1)",
                ),
                "as_ptr" => (
                    format!("as_ptr() *const {t}"),
                    "Returns a raw const pointer to the vector buffer.",
                    "as_ptr()",
                ),
                "as_mut_ptr" => (
                    format!("as_mut_ptr() *mut {t}"),
                    "Returns a raw mutable pointer to the vector buffer.",
                    "as_mut_ptr()",
                ),
                _ => (name.to_string(), "", name),
            };
            return (detail, doc.to_string(), Some(snip.to_string()));
        }
        check::Ty::Array(elem, _) => {
            let t = elem.korr();
            let (detail, doc, snip) = match name {
                "len" => (
                    "len() int".into(),
                    "Returns the fixed length of the array.",
                    "len()",
                ),
                "as_ptr" => (
                    format!("as_ptr() *const {t}"),
                    "Returns a raw const pointer to the array.",
                    "as_ptr()",
                ),
                "as_mut_ptr" => (
                    format!("as_mut_ptr() *mut {t}"),
                    "Returns a raw mutable pointer to the array.",
                    "as_mut_ptr()",
                ),
                _ => (name.to_string(), "", name),
            };
            return (detail, doc.to_string(), Some(snip.to_string()));
        }
        check::Ty::Json => match name {
            "get" => (
                "get(key r String) Json",
                "Returns the JSON field for key, or null.",
                "get($1)",
            ),
            "at" => (
                "at(index r int) Json",
                "Returns the JSON array element at index, or null.",
                "at($1)",
            ),
            "as_str" => (
                "as_str() String",
                "Extracts the JSON value as a String.",
                "as_str()",
            ),
            "as_int" => (
                "as_int() int",
                "Extracts the JSON value as an int.",
                "as_int()",
            ),
            "as_float" => (
                "as_float() float",
                "Extracts the JSON value as a float.",
                "as_float()",
            ),
            "as_bool" => (
                "as_bool() bool",
                "Extracts the JSON value as a bool.",
                "as_bool()",
            ),
            "is_null" => (
                "is_null() bool",
                "Returns true if this JSON value is null.",
                "is_null()",
            ),
            "len" => (
                "len() int",
                "Returns the length of a JSON array or object.",
                "len()",
            ),
            "set" => (
                "set(key r String, value own Json)",
                "Sets a field on a mutable JSON object.",
                "set($1, $2)",
            ),
            "push" => (
                "push(value own Json)",
                "Appends a value to a mutable JSON array.",
                "push($1)",
            ),
            _ => (name, "", name),
        },
        check::Ty::Iter(elem) => {
            let t = elem.korr();
            let (detail, doc, snip) = match name {
                "map" => (
                    format!("map(f fn({t}) U) Iter<U>"),
                    "Transforms each element with closure f.",
                    "map($1)",
                ),
                "filter" => (
                    format!("filter(pred fn({t}) bool) Iter<{t}>"),
                    "Keeps elements satisfying pred.",
                    "filter($1)",
                ),
                "sum" => (
                    format!("sum() {t}"),
                    "Sums all numeric elements in the iterator.",
                    "sum()",
                ),
                "count" => (
                    "count() int".into(),
                    "Counts the number of elements in the iterator.",
                    "count()",
                ),
                "collect" => (
                    format!("collect() Vec<{t}>"),
                    "Collects iterator elements into a Vec.",
                    "collect()",
                ),
                "any" => (
                    format!("any(pred fn({t}) bool) bool"),
                    "Returns true if any element satisfies pred.",
                    "any($1)",
                ),
                "all" => (
                    format!("all(pred fn({t}) bool) bool"),
                    "Returns true if all elements satisfy pred.",
                    "all($1)",
                ),
                "enumerate" => (
                    format!("enumerate() Iter<(int, {t})>"),
                    "Pairs each element with its zero-based index.",
                    "enumerate()",
                ),
                "zip" => (
                    format!("zip(other r Iter<U>) Iter<({t}, U)>"),
                    "Zips this iterator elementwise with another.",
                    "zip($1)",
                ),
                "fold" => (
                    format!("fold(init own Acc, f fn(Acc, {t}) Acc) Acc"),
                    "Reduces the iterator to a single value from init.",
                    "fold($1, $2)",
                ),
                "rev" => (
                    format!("rev() Iter<{t}>"),
                    "Reverses the iteration order.",
                    "rev()",
                ),
                _ => (name.to_string(), "", name),
            };
            return (detail, doc.to_string(), Some(snip.to_string()));
        }
        check::Ty::Result(ok, err) => {
            let o = ok.korr();
            let e = err.korr();
            let (detail, doc, snip) = match name {
                "unwrap_or" => (
                    format!("unwrap_or(default own {o}) {o}"),
                    "Returns the Ok value or default on Err.",
                    "unwrap_or($1)",
                ),
                "map_err" => (
                    format!("map_err(f fn({e}) F) Result<{o}, F>"),
                    "Transforms the Err value using f.",
                    "map_err($1)",
                ),
                "is_ok" => (
                    "is_ok() bool".into(),
                    "Returns true if the result is Ok.",
                    "is_ok()",
                ),
                "is_err" => (
                    "is_err() bool".into(),
                    "Returns true if the result is Err.",
                    "is_err()",
                ),
                _ => (name.to_string(), "", name),
            };
            return (detail, doc.to_string(), Some(snip.to_string()));
        }
        check::Ty::Named { path, args } => {
            let tname = path.last().map(String::as_str).unwrap_or("");
            match tname {
                "HashMap" => {
                    let k = args
                        .first()
                        .map(check::Ty::korr)
                        .unwrap_or_else(|| "K".into());
                    let v = args
                        .get(1)
                        .map(check::Ty::korr)
                        .unwrap_or_else(|| "V".into());
                    let (detail, doc, snip) = match name {
                        "get" => (
                            format!("get(key r {k}) Option<{v}>"),
                            "Looks up the value for key.",
                            "get($1)",
                        ),
                        "insert" => (
                            format!("insert(key own {k}, value own {v})"),
                            "Inserts or overwrites a key-value pair.",
                            "insert($1, $2)",
                        ),
                        "remove" => (
                            format!("remove(key r {k}) Option<{v}>"),
                            "Removes key and returns its previous value.",
                            "remove($1)",
                        ),
                        "contains_key" => (
                            format!("contains_key(key r {k}) bool"),
                            "Returns true if key is present in the map.",
                            "contains_key($1)",
                        ),
                        "len" => (
                            "len() int".into(),
                            "Returns the number of entries in the map.",
                            "len()",
                        ),
                        "keys" => (
                            format!("keys() Vec<{k}>"),
                            "Returns a vector of all keys in the map.",
                            "keys()",
                        ),
                        "values" => (
                            format!("values() Vec<{v}>"),
                            "Returns a vector of all values in the map.",
                            "values()",
                        ),
                        "get_or_insert" => (
                            format!("get_or_insert(key own {k}, default own {v}) {v}"),
                            "Returns the value for key, inserting default if absent.",
                            "get_or_insert($1, $2)",
                        ),
                        _ => (name.to_string(), "", name),
                    };
                    return (detail, doc.to_string(), Some(snip.to_string()));
                }
                "HashSet" => {
                    let t = args
                        .first()
                        .map(check::Ty::korr)
                        .unwrap_or_else(|| "T".into());
                    let (detail, doc, snip) = match name {
                        "insert" => (
                            format!("insert(value own {t}) bool"),
                            "Adds value to the set; returns true if newly inserted.",
                            "insert($1)",
                        ),
                        "remove" => (
                            format!("remove(value own {t}) bool"),
                            "Removes value from the set; returns true if present.",
                            "remove($1)",
                        ),
                        "contains" => (
                            format!("contains(value r {t}) bool"),
                            "Returns true if the set contains value.",
                            "contains($1)",
                        ),
                        "len" => (
                            "len() int".into(),
                            "Returns the number of elements in the set.",
                            "len()",
                        ),
                        "is_empty" => (
                            "is_empty() bool".into(),
                            "Returns true if the set is empty.",
                            "is_empty()",
                        ),
                        "iter" => (
                            format!("iter() Iter<{t}>"),
                            "Returns an iterator over set elements.",
                            "iter()",
                        ),
                        _ => (name.to_string(), "", name),
                    };
                    return (detail, doc.to_string(), Some(snip.to_string()));
                }
                "Option" => {
                    let t = args
                        .first()
                        .map(check::Ty::korr)
                        .unwrap_or_else(|| "T".into());
                    let (detail, doc, snip) = match name {
                        "unwrap_or" => (
                            format!("unwrap_or(default own {t}) {t}"),
                            "Returns the Some value or default on None.",
                            "unwrap_or($1)",
                        ),
                        "is_some" => (
                            "is_some() bool".into(),
                            "Returns true if the option is Some.",
                            "is_some()",
                        ),
                        "is_none" => (
                            "is_none() bool".into(),
                            "Returns true if the option is None.",
                            "is_none()",
                        ),
                        "ok_or" => (
                            format!("ok_or(err own E) Result<{t}, E>"),
                            "Converts Some(v) to Ok(v) and None to Err(err).",
                            "ok_or($1)",
                        ),
                        _ => (name.to_string(), "", name),
                    };
                    return (detail, doc.to_string(), Some(snip.to_string()));
                }
                "Handle" => {
                    let t = args
                        .first()
                        .map(check::Ty::korr)
                        .unwrap_or_else(|| "T".into());
                    return (
                        format!("join() {t}"),
                        "Waits for the spawned thread to finish and returns its result.".into(),
                        Some("join()".into()),
                    );
                }
                "Sender" => {
                    let t = args
                        .first()
                        .map(check::Ty::korr)
                        .unwrap_or_else(|| "T".into());
                    return (
                        format!("send(value own {t}) bool"),
                        "Sends a value to the channel; returns false if disconnected.".into(),
                        Some("send($1)".into()),
                    );
                }
                "Receiver" => {
                    let t = args
                        .first()
                        .map(check::Ty::korr)
                        .unwrap_or_else(|| "T".into());
                    let (detail, doc, snip) = match name {
                        "recv" => (
                            format!("recv() Option<{t}>"),
                            "Blocks until a value arrives or channel closes.",
                            "recv()",
                        ),
                        "try_recv" => (
                            format!("try_recv() Option<{t}>"),
                            "Attempts to receive a value without blocking.",
                            "try_recv()",
                        ),
                        "recv_timeout" => (
                            format!("recv_timeout(ms r int) Option<{t}>"),
                            "Waits up to ms milliseconds for a value.",
                            "recv_timeout($1)",
                        ),
                        _ => (name.to_string(), "", name),
                    };
                    return (detail, doc.to_string(), Some(snip.to_string()));
                }
                "TcpListener" => match name {
                    "accept" => (
                        "accept() TcpStream!String",
                        "Accepts a new incoming TCP connection.",
                        "accept()",
                    ),
                    "local_addr" => (
                        "local_addr() String!String",
                        "Returns the local address the listener is bound to.",
                        "local_addr()",
                    ),
                    _ => (name, "", name),
                },
                "TcpStream" => match name {
                    "write" => (
                        "write(data r String) int!String",
                        "Writes data to the TCP stream.",
                        "write($1)",
                    ),
                    "read_line" => (
                        "read_line() String!String",
                        "Reads a single line from the TCP stream.",
                        "read_line()",
                    ),
                    "read_all" => (
                        "read_all() String!String",
                        "Reads all remaining bytes from the TCP stream.",
                        "read_all()",
                    ),
                    "peer_addr" => (
                        "peer_addr() String!String",
                        "Returns the remote peer socket address.",
                        "peer_addr()",
                    ),
                    "set_read_timeout" => (
                        "set_read_timeout(ms r int) int!String",
                        "Sets the socket read timeout in milliseconds.",
                        "set_read_timeout($1)",
                    ),
                    "set_write_timeout" => (
                        "set_write_timeout(ms r int) int!String",
                        "Sets the socket write timeout in milliseconds.",
                        "set_write_timeout($1)",
                    ),
                    _ => (name, "", name),
                },
                "UdpSocket" => match name {
                    "local_addr" => (
                        "local_addr() String!String",
                        "Returns the local socket address the UDP socket is bound to.",
                        "local_addr()",
                    ),
                    "send_to" => (
                        "send_to(data r String, addr r String) int!String",
                        "Sends data as a datagram to addr and returns bytes sent.",
                        "send_to($1, $2)",
                    ),
                    "recv_from" => (
                        "recv_from() (String, String)!String",
                        "Receives a datagram and returns (data, sender_addr).",
                        "recv_from()",
                    ),
                    _ => (name, "", name),
                },
                "HttpResponse" => match name {
                    "status" => ("status() int", "Returns the HTTP status code.", "status()"),
                    "body" => (
                        "body() String",
                        "Returns the HTTP response body as a string.",
                        "body()",
                    ),
                    "header" => (
                        "header(name r String) Option<String>",
                        "Looks up a response header by name.",
                        "header($1)",
                    ),
                    _ => (name, "", name),
                },
                "HttpRequest" => match name {
                    "method" => (
                        "method() String",
                        "Returns the HTTP request method.",
                        "method()",
                    ),
                    "path" => (
                        "path() String",
                        "Returns the request path without query string.",
                        "path()",
                    ),
                    "query" => (
                        "query() String",
                        "Returns the query string after '?'.",
                        "query()",
                    ),
                    "header" => (
                        "header(k r String) Option<String>",
                        "Looks up a request header case-insensitively.",
                        "header($1)",
                    ),
                    "body" => ("body() String", "Returns the request body.", "body()"),
                    _ => (name, "", name),
                },
                "Child" => match name {
                    "pid" => ("pid() int", "Returns the child process ID.", "pid()"),
                    "wait" => (
                        "wait() int!Error",
                        "Waits for the child to exit and returns its status code (-1 on signal).",
                        "wait()",
                    ),
                    "kill" => ("kill() int!Error", "Kills the child process.", "kill()"),
                    "stdout_read" => (
                        "stdout_read() String!Error",
                        "Reads all output from child stdout.",
                        "stdout_read()",
                    ),
                    "stdin_write" => (
                        "stdin_write(s r String) int!Error",
                        "Writes s to child stdin and closes stdin.",
                        "stdin_write($1)",
                    ),
                    _ => (name, "", name),
                },
                "Mutex" => {
                    let t = args
                        .first()
                        .map(check::Ty::korr)
                        .unwrap_or_else(|| "T".into());
                    let (detail, doc, snip) = match name {
                        "lock_get" => (
                            format!("lock_get() {t}"),
                            "Locks the mutex and returns a clone of the inner value.",
                            "lock_get()",
                        ),
                        "lock_set" => (
                            format!("lock_set(v own {t})"),
                            "Locks the mutex and replaces the inner value.",
                            "lock_set($1)",
                        ),
                        "clone" => (
                            format!("clone() Mutex<{t}>"),
                            "Clones the shared mutex handle.",
                            "clone()",
                        ),
                        _ => (name.to_string(), "", name),
                    };
                    return (detail, doc.to_string(), Some(snip.to_string()));
                }
                "AtomicInt" => match name {
                    "load" => (
                        "load() int",
                        "Atomically loads the current integer value.",
                        "load()",
                    ),
                    "store" => ("store(v r int)", "Atomically stores v.", "store($1)"),
                    "fetch_add" => (
                        "fetch_add(n r int) int",
                        "Atomically adds n and returns the previous value.",
                        "fetch_add($1)",
                    ),
                    "clone" => (
                        "clone() AtomicInt",
                        "Clones the shared atomic integer handle.",
                        "clone()",
                    ),
                    _ => (name, "", name),
                },
                _ => (name, "", name),
            }
        }
        other if other.numeric() => {
            let t = other.korr();
            let (detail, doc, snip) = match name {
                "abs" => (format!("abs() {t}"), "Returns the absolute value.", "abs()"),
                "min" => (
                    format!("min(other r {t}) {t}"),
                    "Returns the minimum of self and other.",
                    "min($1)",
                ),
                "max" => (
                    format!("max(other r {t}) {t}"),
                    "Returns the maximum of self and other.",
                    "max($1)",
                ),
                "pow" => (
                    format!("pow(exp r int) {t}"),
                    "Raises self to the power exp.",
                    "pow($1)",
                ),
                "sqrt" => ("sqrt() float".into(), "Returns the square root.", "sqrt()"),
                "floor" => (
                    "floor() float".into(),
                    "Returns the largest integer <= self.",
                    "floor()",
                ),
                "ceil" => (
                    "ceil() float".into(),
                    "Returns the smallest integer >= self.",
                    "ceil()",
                ),
                "round" => (
                    "round() float".into(),
                    "Rounds to the nearest integer.",
                    "round()",
                ),
                "sin" => (
                    "sin() float".into(),
                    "Returns the sine of the angle in radians.",
                    "sin()",
                ),
                "cos" => (
                    "cos() float".into(),
                    "Returns the cosine of the angle in radians.",
                    "cos()",
                ),
                "tan" => (
                    "tan() float".into(),
                    "Returns the tangent of the angle in radians.",
                    "tan()",
                ),
                "log" => (
                    "log() float".into(),
                    "Returns the natural logarithm.",
                    "log()",
                ),
                "exp" => (
                    "exp() float".into(),
                    "Returns e raised to the power self.",
                    "exp()",
                ),
                "clamp" => (
                    format!("clamp(lo r {t}, hi r {t}) {t}"),
                    "Clamps self to the inclusive range [lo, hi].",
                    "clamp($1, $2)",
                ),
                _ => (name.to_string(), "", name),
            };
            return (detail, doc.to_string(), Some(snip.to_string()));
        }
        _ => (name, "", name),
    };
    (sig.to_string(), doc.to_string(), Some(snip.to_string()))
}

fn builtin_info(name: &str) -> (String, String, Option<&'static str>) {
    let (sig, doc, snip) = match name {
        "print" => ("fn print(values...)", "Prints values to stdout without a trailing newline.", Some("print($1)")),
        "println" => ("fn println(values...)", "Prints values to stdout followed by a newline.", Some("println($1)")),
        "eprintln" => ("fn eprintln(values...)", "Prints values to stderr followed by a newline.", Some("eprintln($1)")),
        "assert" => ("fn assert(cond r bool)", "Panics if condition cond evaluates to false.", Some("assert($1)")),
        "assert_eq" => ("fn assert_eq(left r T, right r T)", "Panics if left != right.", Some("assert_eq($1, $2)")),
        "arg" => ("fn arg(i r int) String!String", "Returns the i-th CLI argument or an error.", Some("arg($1)")),
        "args" => ("fn args() Vec<String>", "Returns all command-line arguments.", Some("args()")),
        "env" => ("fn env(key r String) Option<String>", "Reads an environment variable.", Some("env($1)")),
        "read_string" => ("fn read_string(path r String) String!Error", "Reads an entire file as a UTF-8 string.", Some("read_string($1)")),
        "write_string" => ("fn write_string(path r String, text r String) int!Error", "Writes a UTF-8 string to a file.", Some("write_string($1, $2)")),
        "read_bytes" => ("fn read_bytes(path r String) Vec<byte>!Error", "Reads an entire file as raw bytes.", Some("read_bytes($1)")),
        "write_bytes" => ("fn write_bytes(path r String, bytes r Vec<byte>) int!Error", "Writes raw bytes to a file.", Some("write_bytes($1, $2)")),
        "read_line" => ("fn read_line() String!Error", "Reads one line from stdin.", Some("read_line()")),
        "exists" => ("fn exists(path r String) bool", "Returns true if a path exists on disk.", Some("exists($1)")),
        "list_dir" => ("fn list_dir(path r String) Vec<String>!Error", "Lists entry names in a directory.", Some("list_dir($1)")),
        "mkdir" => ("fn mkdir(path r String) int!Error", "Creates a directory and missing parents.", Some("mkdir($1)")),
        "remove_file" => ("fn remove_file(path r String) int!Error", "Deletes a file from disk.", Some("remove_file($1)")),
        "cwd" => ("fn cwd() String!Error", "Returns the current working directory.", Some("cwd()")),
        "time_ms" => ("fn time_ms() long", "Returns current Unix epoch time in milliseconds.", Some("time_ms()")),
        "sleep_ms" => ("fn sleep_ms(ms r int)", "Sleeps the current thread for ms milliseconds.", Some("sleep_ms($1)")),
        "exec" => ("fn exec(cmd r String, args r Vec<String>) String!Error", "Executes a subprocess and captures stdout.", Some("exec($1, $2)")),
        "to_string" => ("fn to_string(value) String", "Converts a scalar or String value to String.", Some("to_string($1)")),
        "words" => ("fn words(text r String) Vec<String>", "Splits text on whitespace into words.", Some("words($1)")),
        "keys" => ("fn keys(map r HashMap<String, int>) Vec<String>", "Returns the keys of a map.", Some("keys($1)")),
        "bit_and" => ("fn bit_and(a r T, b r T) T", "Computes bitwise AND of two integers.", Some("bit_and($1, $2)")),
        "bit_or" => ("fn bit_or(a r T, b r T) T", "Computes bitwise OR of two integers.", Some("bit_or($1, $2)")),
        "bit_not" => ("fn bit_not(a r T) T", "Computes bitwise NOT of an integer.", Some("bit_not($1)")),
        "json_parse" => ("fn json_parse(text r String) Json!Error", "Parses a JSON string into a Json value.", Some("json_parse($1)")),
        "json_stringify" => ("fn json_stringify(value r Json) String", "Serializes a Json value to a JSON string.", Some("json_stringify($1)")),
        "spawn" => ("fn spawn(f fn() T) Handle<T>", "Spawns a thread executing closure f.", Some("spawn($1)")),
        "channel" => ("fn channel() (Sender<T>, Receiver<T>)", "Creates an MPSC channel pair.", Some("channel()")),
        "cpu_count" => ("fn cpu_count() int", "Returns available hardware parallelism thread count.", Some("cpu_count()")),
        "par_map" => ("fn par_map(xs r Vec<T>, f fn(T) U) Vec<U>", "Maps f across xs in parallel using scoped worker threads.", Some("par_map($1, $2)")),
        "tcp_listen" => ("fn tcp_listen(addr r String) TcpListener!Error", "Binds a TCP listener to addr.", Some("tcp_listen($1)")),
        "tcp_connect" => ("fn tcp_connect(addr r String) TcpStream!Error", "Connects a TCP stream to addr.", Some("tcp_connect($1)")),
        "udp_bind" => ("fn udp_bind(addr r String) UdpSocket!Error", "Binds a UDP socket to addr.", Some("udp_bind($1)")),
        "http_get" => ("fn http_get(url r String) String!Error", "Performs an HTTP GET request and returns body.", Some("http_get($1)")),
        "http_post" => ("fn http_post(url r String, body r String) String!Error", "Performs an HTTP POST request and returns body.", Some("http_post($1, $2)")),
        "http_request" => ("fn http_request(method r String, url r String, body r String, headers r HashMap<String, String>) HttpResponse!Error", "Performs an HTTP request returning status, headers, and body.", Some("http_request($1, $2, $3, $4)")),
        "walk_dir" => ("fn walk_dir(path r String) Vec<String>!Error", "Recursively lists all file paths under path.", Some("walk_dir($1)")),
        "temp_dir" => ("fn temp_dir() String", "Returns the system temporary directory path.", Some("temp_dir()")),
        "is_dir" => ("fn is_dir(path r String) bool", "Returns true if path exists and is a directory.", Some("is_dir($1)")),
        "is_file" => ("fn is_file(path r String) bool", "Returns true if path exists and is a regular file.", Some("is_file($1)")),
        "remove_dir_all" => ("fn remove_dir_all(path r String) int!Error", "Recursively removes a directory and all its contents.", Some("remove_dir_all($1)")),
        "stdin_read_all" => ("fn stdin_read_all() String!Error", "Reads all bytes from stdin as a UTF-8 string.", Some("stdin_read_all()")),
        "env_vars" => ("fn env_vars() HashMap<String, String>", "Returns all environment variables as a map.", Some("env_vars()")),
        "path_join" => ("fn path_join(a r String, b r String) String", "Joins two path segments.", Some("path_join($1, $2)")),
        "path_parent" => ("fn path_parent(p r String) String", "Returns the parent directory of path p.", Some("path_parent($1)")),
        "path_basename" => ("fn path_basename(p r String) String", "Returns the final component of path p.", Some("path_basename($1)")),
        "path_ext" => ("fn path_ext(p r String) String", "Returns the file extension of path p.", Some("path_ext($1)")),
        "copy_file" => ("fn copy_file(src r String, dst r String) int!Error", "Copies file src to dst.", Some("copy_file($1, $2)")),
        "rename_file" => ("fn rename_file(src r String, dst r String) int!Error", "Renames or moves src to dst.", Some("rename_file($1, $2)")),
        "env_set" => ("fn env_set(k r String, v r String)", "Sets environment variable k to v.", Some("env_set($1, $2)")),
        "sha256" => ("fn sha256(s r String) String", "Computes the hex-encoded SHA-256 digest of s.", Some("sha256($1)")),
        "hex_encode" => ("fn hex_encode(bs r Vec<byte>) String", "Encodes bytes as lowercase hexadecimal.", Some("hex_encode($1)")),
        "base64_encode" => ("fn base64_encode(s r String) String", "Encodes a string in Base64.", Some("base64_encode($1)")),
        "base64_decode" => ("fn base64_decode(s r String) String!Error", "Decodes a Base64 string.", Some("base64_decode($1)")),
        "rand_int" => ("fn rand_int(min r int, max r int) int", "Returns a random integer in [min, max].", Some("rand_int($1, $2)")),
        "now_iso" => ("fn now_iso() String", "Returns the current UTC timestamp in ISO-8601 format.", Some("now_iso()")),
        "glob_match" => ("fn glob_match(pat r String, text r String) bool", "Matches text against a glob pattern.", Some("glob_match($1, $2)")),
        "regex_find" => ("fn regex_find(pat r String, text r String) Option<String>", "Finds the first regex match in text.", Some("regex_find($1, $2)")),
        "spawn_process" => ("fn spawn_process(cmd r String, args r Vec<String>) Child!Error", "Spawns a child process with piped stdin and stdout.", Some("spawn_process($1, $2)")),
        "http_serve" => ("fn http_serve(addr r String, handler fn(HttpRequest) HttpResponse) int!Error", "Starts an HTTP/1.1 server bound to addr.", Some("http_serve($1, $2)")),
        "flag_str" => ("fn flag_str(name r String, default r String) String", "Parses a string CLI flag (--name val or --name=val).", Some("flag_str($1, $2)")),
        "flag_int" => ("fn flag_int(name r String, default r int) int", "Parses an integer CLI flag (--name val or --name=val).", Some("flag_int($1, $2)")),
        "flag_bool" => ("fn flag_bool(name r String) bool", "Returns true if --name is passed on the command line.", Some("flag_bool($1)")),
        "log_info" => ("fn log_info(msg r String)", "Writes a timestamped [INFO] log line to stderr.", Some("log_info($1)")),
        "log_warn" => ("fn log_warn(msg r String)", "Writes a timestamped [WARN] log line to stderr.", Some("log_warn($1)")),
        "log_err" => ("fn log_err(msg r String)", "Writes a timestamped [ERROR] log line to stderr.", Some("log_err($1)")),
        "size_of" => ("fn size_of<T>() int", "Returns the byte size of type T.", Some("size_of<$1>()")),
        "ptr_read" => ("fn ptr_read(ptr r *const T) T", "Unsafe: reads a value from a raw pointer.", Some("ptr_read($1)")),
        "ptr_write" => ("fn ptr_write(ptr r *mut T, val own T)", "Unsafe: writes a value through a mutable raw pointer.", Some("ptr_write($1, $2)")),
        "exit" => ("fn exit(code r int)", "Terminates the process with exit code.", Some("exit($1)")),
        _ => {
            let sig = builtin_hover(name);
            return (
                if sig.is_empty() {
                    name.to_string()
                } else {
                    sig.to_string()
                },
                String::new(),
                None,
            );
        }
    };
    (sig.to_string(), doc.to_string(), snip)
}
