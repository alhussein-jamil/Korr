use korr_compiler::{format_source, IdeSession};

fn col_of(src: &str, line: u32, needle: &str) -> u32 {
    let text = src.lines().nth((line - 1) as usize).unwrap();
    text.find(needle).unwrap() as u32 + 1
}

#[test]
fn hover_definition_and_rename() {
    let src = "fn add(a r int, b r int) int\n  a+b\n\nfn use_it() int\n  add(1, 2)\n";
    let session = IdeSession::from_source(src);
    let name_col = col_of(src, 1, "add");
    let hover = session.hover(1, name_col).expect("hover");
    assert!(hover.contains("add"), "{hover}");
    assert!(hover.contains("int"), "{hover}");

    let call_line = 5;
    let call_col = col_of(src, call_line, "add");
    let def = session.definition(call_line, call_col).expect("def");
    assert_eq!(def.file, "");
    assert_eq!(def.line, 1);

    let refs = session.references(call_line, call_col);
    assert!(refs.len() >= 2, "{refs:?}");

    let edits = session.rename(call_line, call_col, "sum").expect("rename");
    assert!(edits.len() >= 2, "{edits:?}");
    assert!(session.rename(call_line, call_col, "1bad").is_none());
    for reserved in ["fn", "return", "self", "true", "unsafe", "match", "_"] {
        assert!(
            session.rename(call_line, call_col, reserved).is_none(),
            "rename must reject {reserved}"
        );
    }
}

#[test]
fn definition_crosses_files() {
    let entry = "mod store\n\nfn main() int\n  store::value()\n";
    let session = IdeSession::from_project(entry, &[("store", "fn value() int\n  1\n")]);
    let col = col_of(entry, 4, "value");
    let def = session.definition(4, col).expect("def");
    assert_eq!(def.file, "store");
    assert_eq!(def.line, 1);
}

#[test]
fn complete_fields_keywords_and_parse_error() {
    let src = "struct Point\n  x int\n\nfn get(p r Point) int\n  p.x\n";
    let session = IdeSession::from_source(src);
    let col = col_of(src, 5, "x");
    let items = session.complete(5, col);
    assert!(items.iter().any(|item| item.label == "x"), "{items:?}");

    let broken = IdeSession::from_source("fn\n");
    let words = broken.complete(1, 1);
    assert!(words.iter().any(|item| item.kind == "keyword"), "{words:?}");
}

#[test]
fn completion_matches_typed_prefix() {
    let src = "fn main()\n  pri\n";
    let session = IdeSession::from_source(src);
    let items = session.complete(2, 6);
    assert!(items.iter().any(|item| item.label == "print"), "{items:?}");
}

#[test]
fn symbols_folds_tokens_hints_and_lenses() {
    let src = "struct Point\n  x int\n\n@test\nfn checks()\n  let n = 1\n  assert(n==1)\n";
    let session = IdeSession::from_source(src);
    let symbols = session.symbols();
    assert!(symbols.iter().any(|s| s.name == "Point"), "{symbols:?}");
    assert!(symbols.iter().any(|s| s.name == "checks"), "{symbols:?}");
    assert!(!session.folds().is_empty());
    assert!(session.tokens().iter().any(|tok| tok.ty == 0));
    assert!(
        session
            .hints()
            .iter()
            .any(|hint| hint.label.contains("int")),
        "{:?}",
        session.hints()
    );
    let lenses = session.lenses();
    assert!(
        lenses.iter().any(|lens| lens.name == "checks"),
        "{lenses:?}"
    );

    let broken = IdeSession::from_source("fn kept() int\n  1\nfn\n");
    assert!(
        broken.symbols().iter().any(|s| s.name == "kept"),
        "{:?}",
        broken.symbols()
    );
}

#[test]
fn signature_and_format() {
    let src = "fn add(a r int, b r int) int\n  a+b\n\nfn use_it() int\n  add(1, 2)\n";
    let session = IdeSession::from_source(src);
    let col = col_of(src, 5, "1");
    let sig = session.signature(5, col).expect("sig");
    assert!(sig.label.contains("add"), "{sig:?}");
    assert_eq!(sig.params, vec!["a".to_string(), "b".to_string()]);

    assert_eq!(
        format_source("fn f() int  \n\n\n  1\n"),
        "fn f() int\n\n  1\n"
    );
}

#[test]
fn lint_unused_var_and_mut_respects_mutations_and_underscore() {
    let src = "\
struct Boxed
  val int

fn bump(b w Boxed)
  b.val += 1

fn check() int
  let _ignored = 1
  let unused = 2
  let mut unmut = 3
  let mut reassigned = 4
  reassigned = 5
  let mut vec_mut = [1]
  vec_mut.push(2)
  let mut boxed = Boxed{val: 0}
  bump(boxed)
  let mut arr = [1, 2]
  arr[0] = 9
  let mut field_mut = Boxed{val: 1}
  field_mut.val = 2
  unmut + reassigned + vec_mut.len() + boxed.val + arr[0] + field_mut.val
";
    let session = IdeSession::from_source(src);
    let lints = session.lint();
    let unused_vars: Vec<_> = lints.iter().filter(|d| d.code == "W_UNUSED_VAR").collect();
    assert_eq!(unused_vars.len(), 1, "{unused_vars:?}");
    assert!(unused_vars[0].message.contains("unused"));
    assert_eq!(unused_vars[0].fix.as_deref(), Some("_unused"));
    assert_eq!(unused_vars[0].fix_title.as_deref(), Some("Prefix with _"));

    let unused_muts: Vec<_> = lints.iter().filter(|d| d.code == "W_UNUSED_MUT").collect();
    assert_eq!(unused_muts.len(), 1, "{unused_muts:?}");
    assert!(unused_muts[0].message.contains("unmut"));
    assert_eq!(unused_muts[0].fix.as_deref(), Some(""));
    assert_eq!(unused_muts[0].fix_title.as_deref(), Some("Remove mut"));
}

#[test]
fn lint_unreachable_redundant_bool_and_unused_import() {
    let src = "\
mod helpers
  pub fn used() int
    1
  pub fn unused_imp() int
    2

use helpers::used
use helpers::unused_imp

fn logic(flag r bool) int
  if flag == true
    return used()
    let dead = 99
    println(\"{dead}\")
  if flag == false
    return 0
  loop
    break
    println(\"never\")
  1
";
    let session = IdeSession::from_source(src);
    let lints = session.lint();
    assert!(
        lints
            .iter()
            .any(|d| d.code == "W_UNUSED_IMPORT" && d.message.contains("unused_imp")),
        "{lints:?}"
    );
    assert!(
        !lints
            .iter()
            .any(|d| d.code == "W_UNUSED_IMPORT" && d.message.contains("`used`")),
        "{lints:?}"
    );
    let unreachable: Vec<_> = lints.iter().filter(|d| d.code == "W_UNREACHABLE").collect();
    assert_eq!(unreachable.len(), 2, "{unreachable:?}");

    let bools: Vec<_> = lints
        .iter()
        .filter(|d| d.code == "W_REDUNDANT_BOOL")
        .collect();
    assert_eq!(bools.len(), 2, "{bools:?}");
    assert_eq!(bools[0].fix.as_deref(), Some("flag"));
    assert_eq!(
        bools[0].fix_title.as_deref(),
        Some("Simplify boolean comparison")
    );
    assert_eq!(bools[1].fix.as_deref(), Some("!flag"));
}

#[test]
fn completion_dot_colon_builtins_and_sort_order() {
    // Dot completion on String, Vec, Json, HttpResponse (including incomplete `s.`)
    let s_src = "fn main()\n  let s = \"hi\"\n  s.\n";
    let s_items = IdeSession::from_source(s_src).complete(3, 5);
    for m in ["len", "split", "trim", "push_str", "is_digit", "parse_int"] {
        assert!(
            s_items.iter().any(|i| i.label == m),
            "missing String.{m}: {s_items:?}"
        );
    }
    let split = s_items.iter().find(|i| i.label == "split").unwrap();
    assert!(split.is_snippet);
    assert_eq!(split.insert_text.as_deref(), Some("split($1)"));
    assert!(!split.documentation.is_empty());

    let v_src = "fn main()\n  let mut v = [1, 2]\n  v.\n";
    let v_items = IdeSession::from_source(v_src).complete(3, 5);
    for m in [
        "push",
        "pop",
        "sort_by",
        "iter",
        "dedup",
        "retain",
        "chunk",
        "as_mut_ptr",
    ] {
        assert!(
            v_items.iter().any(|i| i.label == m),
            "missing Vec.{m}: {v_items:?}"
        );
    }

    let udp_items = IdeSession::from_source("fn inspect(s r UdpSocket)\n  s.\n").complete(2, 5);
    for m in ["local_addr", "send_to", "recv_from"] {
        let item = udp_items
            .iter()
            .find(|i| i.label == m)
            .unwrap_or_else(|| panic!("missing UdpSocket.{m}"));
        assert!(!item.documentation.is_empty());
    }
    let tcp_items = IdeSession::from_source("fn inspect(t r TcpStream)\n  t.\n").complete(2, 5);
    for m in ["set_read_timeout", "set_write_timeout"] {
        let item = tcp_items
            .iter()
            .find(|i| i.label == m)
            .unwrap_or_else(|| panic!("missing TcpStream.{m}"));
        assert!(!item.documentation.is_empty());
    }
    let map_items =
        IdeSession::from_source("fn inspect(m w HashMap<String, int>)\n  m.\n").complete(2, 5);
    let goi = map_items
        .iter()
        .find(|i| i.label == "get_or_insert")
        .expect("missing HashMap.get_or_insert");
    assert!(!goi.documentation.is_empty());
    let f_items = IdeSession::from_source("fn inspect(x r float)\n  x.\n").complete(2, 5);
    for m in ["sin", "cos", "tan", "log", "exp", "clamp"] {
        let item = f_items
            .iter()
            .find(|i| i.label == m)
            .unwrap_or_else(|| panic!("missing float.{m}"));
        assert!(!item.documentation.is_empty());
    }
    let i_items = IdeSession::from_source("fn inspect(n r int)\n  n.\n").complete(2, 5);
    let iclamp = i_items
        .iter()
        .find(|i| i.label == "clamp")
        .expect("missing int.clamp");
    assert!(!iclamp.documentation.is_empty());

    let b_items = IdeSession::from_source("fn main()\n  \n").complete(2, 3);
    for b in [
        "udp_bind",
        "walk_dir",
        "temp_dir",
        "is_dir",
        "is_file",
        "remove_dir_all",
        "stdin_read_all",
        "env_vars",
    ] {
        let item = b_items
            .iter()
            .find(|i| i.label == b)
            .unwrap_or_else(|| panic!("missing builtin {b}"));
        assert!(!item.documentation.is_empty());
    }

    let j_src = "fn main()\n  let j = Json::obj()\n  j.\n";
    let j_items = IdeSession::from_source(j_src).complete(3, 5);
    for m in ["get", "at", "as_str", "set", "push"] {
        assert!(
            j_items.iter().any(|i| i.label == m),
            "missing Json.{m}: {j_items:?}"
        );
    }

    let h_src = "fn inspect(r r HttpResponse)\n  r.\n";
    let h_items = IdeSession::from_source(h_src).complete(2, 5);
    for m in ["status", "body", "header"] {
        assert!(
            h_items.iter().any(|i| i.label == m),
            "missing HttpResponse.{m}: {h_items:?}"
        );
    }

    // `::` completion for Json::, Enum::, and mod::
    let json_colon = IdeSession::from_source("fn main()\n  Json::\n").complete(2, 9);
    for ctor in ["obj", "arr", "str", "int", "float", "bool", "null"] {
        assert!(
            json_colon.iter().any(|i| i.label == ctor),
            "missing Json::{ctor}"
        );
    }
    let jstr = json_colon.iter().find(|i| i.label == "str").unwrap();
    assert!(jstr.is_snippet);
    assert_eq!(jstr.insert_text.as_deref(), Some("str($1)"));

    let enum_src = "enum Shape\n  Circle(float)\n  Point\n\nfn main()\n  Shape::\n";
    let enum_items = IdeSession::from_source(enum_src).complete(6, 10);
    let circle = enum_items.iter().find(|i| i.label == "Circle").unwrap();
    assert!(circle.is_snippet);
    assert_eq!(circle.insert_text.as_deref(), Some("Circle($1)"));
    let point = enum_items.iter().find(|i| i.label == "Point").unwrap();
    assert!(!point.is_snippet);

    let mod_src = "\
mod store
  pub fn shown() int
    1
  fn hidden() int
    2

fn main()
  store::
";
    let mod_items = IdeSession::from_source(mod_src).complete(8, 10);
    assert!(
        mod_items.iter().any(|i| i.label == "shown"),
        "{mod_items:?}"
    );
    assert!(
        !mod_items.iter().any(|i| i.label == "hidden"),
        "{mod_items:?}"
    );

    // `sort_text` ordering: 0_ local < 2_ user fn < 3_ builtin < 4_ keyword
    let rank_src = "\
fn helper() int
  1

fn main(param_x r int)
  let local_x = param_x
  pr
";
    let ranked = IdeSession::from_source(rank_src).complete(6, 3);
    let pos_local = ranked.iter().position(|i| i.label == "local_x").unwrap();
    let pos_fn = ranked.iter().position(|i| i.label == "helper").unwrap();
    let pos_builtin = ranked.iter().position(|i| i.label == "println").unwrap();
    let pos_kw = ranked.iter().position(|i| i.label == "return").unwrap();
    assert!(pos_local < pos_fn && pos_fn < pos_builtin && pos_builtin < pos_kw);
    assert!(ranked[pos_local].sort_text.starts_with("0_"));
    assert!(ranked[pos_fn].sort_text.starts_with("2_"));
    assert!(ranked[pos_builtin].sort_text.starts_with("3_"));
    assert!(ranked[pos_kw].sort_text.starts_with("4_"));
    assert!(!ranked[pos_builtin].documentation.is_empty());
}
