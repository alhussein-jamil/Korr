//! Module scopes, import resolution, path/ctor resolution, and IDE hover catalogs.

use std::collections::HashMap;

use crate::ast::*;
use crate::diag::Diag;

use super::facts::{F_ENUM, F_STRUCT, F_VARIANT};
use super::index::{ConstRef, EnumInfo, FuncInfo, Index, ModScope};
use super::ty::{apply, bind_subst, subst_map, union_lift, Ty};
use super::{Ck, Local, Need};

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

pub(super) fn scope_mut<'a>(root: &'a mut ModScope, prefix: &[String]) -> &'a mut ModScope {
    let mut cur = root;
    for name in prefix {
        cur = cur
            .children
            .entry(name.clone())
            .or_insert_with(ModScope::new);
    }
    cur
}

pub(super) fn scope_ref<'a>(root: &'a ModScope, prefix: &[String]) -> Option<&'a ModScope> {
    let mut cur = root;
    for name in prefix {
        cur = cur.children.get(name)?;
    }
    Some(cur)
}

/// Checks that every `use` import resolves and doesn't punch through module privacy.
pub(super) fn resolve_imports(
    scope: &ModScope,
    mod_path: &[String],
    index: &Index,
    errors: &mut Vec<Diag>,
) {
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

pub(super) enum Found {
    Fn(usize),
    Struct(usize),
    Enum(usize),
    Const(usize),
    Private(String),
}

/// Resolves a path from `mod_path`, walking up enclosing modules until found or out of scope.
pub(super) fn lookup_any(
    index: &Index,
    scope: &ModScope,
    mod_path: &[String],
    path: &[String],
) -> Option<Found> {
    lookup_any_inner(index, scope, mod_path, path, &mut Vec::new())
}

fn lookup_any_inner(
    index: &Index,
    scope: &ModScope,
    mod_path: &[String],
    path: &[String],
    visited: &mut Vec<(Vec<String>, Vec<String>)>,
) -> Option<Found> {
    if path.is_empty()
        || visited
            .iter()
            .any(|(module, target)| module == mod_path && target == path)
    {
        return None;
    }
    visited.push((mod_path.to_vec(), path.to_vec()));
    if path.len() == 1 {
        let name = &path[0];
        let here = scope_ref(scope, mod_path).unwrap_or(scope);
        for (alias, full, _) in &here.imports {
            if alias == name {
                return lookup_any_inner(index, scope, mod_path, full, visited);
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
            return lookup_any_inner(index, scope, &mod_path[..mod_path.len() - 1], path, visited);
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
        return lookup_any_inner(index, scope, &mod_path[..mod_path.len() - 1], path, visited);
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

pub(super) fn nearest(scopes: &[HashMap<String, Local>], name: &str) -> Option<String> {
    nearest_in(
        scopes.iter().flat_map(|s| s.keys().map(String::as_str)),
        name,
    )
}

// Only suggest a typo fix if there's an unambiguous winner within edit distance 2;
// guessing wrong is more annoying than saying nothing.
pub(super) fn nearest_in<'a>(
    candidates: impl IntoIterator<Item = &'a str>,
    name: &str,
) -> Option<String> {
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

impl Ck<'_> {
    /// Resolves a path expression: local variable, unit enum variant, function item, struct, or const.
    pub(super) fn check_path(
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
    pub(super) fn unit_variant(
        &mut self,
        name: &str,
        expected: Option<&Ty>,
        span: Span,
    ) -> Option<Ty> {
        if let Some(Ty::Named { path, args }) = expected {
            if let Some(en) = self.index.enums.iter().find(|e| &e.path == path) {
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

    pub(super) fn ctor_on_path(
        &mut self,
        path: &[String],
        name: &str,
        args: &[Expr],
        expected: Option<&Ty>,
        span: Span,
    ) -> Option<Ty> {
        let en = self.index.enums.iter().find(|e| e.path == path)?.clone();
        let var = en.variants.iter().find(|v| v.0 == name)?;
        let mut subst = HashMap::new();
        if let Some(Ty::Named {
            path: expected_path,
            args: expected_args,
        }) = expected
        {
            if (expected_path == path) && expected_args.len() == en.generics.len() {
                for (generic, ty) in en.generics.iter().zip(expected_args) {
                    if *ty != Ty::Infer {
                        subst.insert(generic.clone(), ty.clone());
                    }
                }
            }
        }
        if var.1.len() != args.len() {
            self.err(
                span,
                "E_TYPE",
                format!("{name} takes {} arguments", var.1.len()),
            );
        }
        for (field_ty, arg) in var.1.iter().zip(args.iter()) {
            let want = apply(field_ty, &subst);
            let got = self.check_expr(arg, Some(&want), Need::Own);
            bind_subst(field_ty, &got, &mut subst);
            self.unify(&apply(field_ty, &subst), &got, arg.span, name);
        }
        let type_args: Vec<Ty> = en
            .generics
            .iter()
            .map(|generic| subst.get(generic).cloned().unwrap_or(Ty::Infer))
            .collect();
        for (generic, ty) in en.generics.iter().zip(&type_args) {
            if *ty == Ty::Infer {
                self.err(
                    span,
                    "E_TYPE",
                    format!(
                        "cannot infer type parameter {generic} for {}",
                        en.path.last().unwrap()
                    ),
                );
            }
        }
        Some(Ty::Named {
            path: path.to_vec(),
            args: type_args,
        })
    }

    /// Checks enum variant constructors (`Some`, `Ok`, `Err`, or user enums) with optional `Enum::` prefix.
    pub(super) fn ctor(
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
                .find(|e| (&e.path == path) && e.variants.iter().any(|v| v.0 == name))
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
        let en = self.index.enums.iter().find(|e| e.path == path)?;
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

    pub(super) fn user_struct_or_enum_path(&self, path: &[String]) -> Option<Vec<String>> {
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
            .find(|p| *p == path)
            .cloned()
    }

    pub(super) fn nearest_method(&self, base: &Ty, name: &str) -> Option<String> {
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
}
