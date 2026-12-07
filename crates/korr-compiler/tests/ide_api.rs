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
