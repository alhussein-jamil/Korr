use korr_compiler::{diagnostics_json, emit_rust, import_rust};

fn convert(source: &str) -> String {
    let output = import_rust(source).unwrap_or_else(|errors| panic!("{errors:#?}\n{source}"));
    assert_eq!(diagnostics_json(&output), r#"{"errors":[]}"#);
    emit_rust(&output).unwrap();
    output
}

#[test]
fn exact_numeric_widths_and_generic_ownership() {
    let output = convert("fn a(x:i32)->i32{x} fn b(x:i64)->i64{x} fn c(x:u8)->u8{x} fn d(x:u32)->u32{x} fn e(x:u64)->u64{x} fn f(x:f64)->f64{x} fn identity<T>(x:T)->T{x}");
    for ty in ["int", "long", "byte", "uint", "ulong", "float", "T"] {
        assert!(output.contains(&format!("x {ty})")), "{output}");
    }
}

#[test]
fn structs_enums_impls_and_nested_modules() {
    let output = convert("struct Point{x:i32,y:i32} impl Point{fn sum(&self)->i32{self.x+self.y}} enum Kind{Empty,Value(i32)} mod nested{pub fn answer()->i32{42}} fn main(){let p=Point{x:1,y:2};assert_eq!(p.sum(),3);}");
    assert!(output.contains("self r"));
    assert!(output.contains("mod nested\n  pub fn answer() int"));
    assert!(output.contains("Value(int)"));
}

#[test]
fn structured_control_flow_and_discarded_semicolon_expressions() {
    let output = convert("fn value()->i32{7} fn main(){let mut n=0;for i in 0..10{if i%2==0{n+=i;}}while n>0{n-=1;}loop{break;}value();assert_eq!(n,0);}");
    assert!(output.contains("let _ = value()"));
    assert!(output.contains("let mut n = 0"));
    assert!(output.contains("for i in 0..10"));
}

#[test]
fn reference_parameters_and_call_loans() {
    let output = convert("fn read(x:&i32)->i32{*x} fn update(x:&mut i32){*x+=1;} fn main(){let mut n=1;update(&mut n);assert_eq!(read(&n),2);}");
    assert!(output.contains("x r int"));
    assert!(output.contains("x w int"));
    assert!(output.contains("update(n)"));
}

#[test]
fn checked_errors_are_atomic() {
    let errors = import_rust("fn f()->i32{missing}").unwrap_err();
    assert_eq!(errors[0].code, "E_IMPORT_CHECK");
    assert!(errors[0].message.contains("converted Korr"));
    let errors = import_rust("\n\nfn f()->i32{missing}").unwrap_err();
    assert_eq!(errors[0].line, 3);
}

#[test]
fn unsupported_constructs_fail_closed_with_source_coordinates() {
    let cases = [
        "fn f(x:usize){}",
        "fn f(x:f32){}",
        "fn f(x:char){}",
        "fn f<'a>(x:&'a i32){}",
        "fn f(x:&String){}",
        "struct S{x:&'static str}",
        "#[cfg(any())] fn f(){}",
        "#[derive(Clone)] struct S{x:i32}",
        "async fn f(){}",
        "unsafe fn f(){}",
        "fn f(){println!(\"{name}\");}",
        "fn f(){let x=[1,2];}",
        "fn f(){let x=&1;}",
        "fn f(){let x=1<<2;}",
        "fn f(mut x:i32){}",
        "fn f(){let x=loop{break 3;};}",
        "pub(crate) fn f(){}",
        "fn f<T>() where T: Clone {}",
        "fn f(){let x=1;let y=if true{x}else{0};}",
        "fn f(){#[allow(unused)] let x=1;}",
        "type Alias=i32;",
        "fn print(number:i32){}",
        "fn f(){let println=|number:i32|number;println(1);}",
    ];
    for source in cases {
        let errors = import_rust(source).expect_err(source);
        assert!(!errors.is_empty(), "{source}");
        assert!(
            errors.iter().all(|error| error.line >= 1 && error.col >= 1),
            "{source}"
        );
    }
    let errors = import_rust("\n\nfn f(x: usize) {}\n").unwrap_err();
    assert_eq!(errors[0].line, 3);
    assert_eq!(errors[0].code, "E_IMPORT");
}

#[test]
fn invalid_rust_and_multiple_unsupported_items_report_errors() {
    assert!(import_rust("fn (").unwrap_err()[0]
        .message
        .contains("invalid Rust"));
    let errors = import_rust("type X=i32; type Y=i32;").unwrap_err();
    assert_eq!(errors.len(), 2);
}

#[test]
fn unit_empty_bodies_tests_and_print_macros() {
    let output = convert("fn empty(){} #[test] fn check(){assert!(true);assert_eq!(1,1);} fn main(){println!(\"hello\");println!(\"{}\",42);}");
    assert!(output.contains("fn empty()\n  let _ = 0"));
    assert!(output.contains("@test\nfn check()"));
    assert!(output.contains("println(42)"));
}

#[test]
fn result_types_question_mark_and_owned_string_literals() {
    let output = convert("fn parse()->Result<i32,String>{Ok(7)} fn add()->Result<i32,String>{let x=parse()?;Ok(x+1)} fn fail()->Result<i32,String>{Err(\"bad\".to_string())}");
    assert!(output.contains("fn add() int!String"));
    assert!(output.contains("parse()?"));
}

#[test]
fn operators_preserve_source_grouping_without_added_parentheses() {
    let output = convert("fn plain(x:i32,y:i32)->i32{x*y+2} fn grouped(x:i32,y:i32)->i32{x-(y-2)} fn neg(x:i32)->i32{-(x+2)}");
    assert!(output.contains("x * y + 2"), "{output}");
    assert!(output.contains("x - (y - 2)"), "{output}");
    assert!(output.contains("-(x + 2)"), "{output}");
}

#[test]
fn imported_native_programs_preserve_output_and_exit_status() {
    use std::{fs, process::Command};
    let root = std::env::temp_dir().join(format!("korr-import-native-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let cases = [
        "fn parse()->Result<i32,String>{Ok(7)} fn add()->Result<i32,String>{let x=parse()?;Ok(x+1)} fn main(){assert_eq!(add(),Ok(8));println!(\"ok\");}",
        "enum Kind{Empty,Value(i32)} fn score(k:Kind)->i32{match k{Kind::Empty=>0,Kind::Value(x)=>x-(6-2)}} fn main(){println!(\"{}\",score(Kind::Value(9)));assert_eq!(score(Kind::Empty),0);}",
        "fn number(x:i32)->i32{if x>0{return x;}0} fn main(){let mut n=3;while n>0{n-=1;}println!(\"{}\",number(n));}",
        "fn width(x:i64)->i64{x+1} fn main(){println!(\"{}\",width(41i64));println!(\"café\");}",
        "fn read(x:&i32)->i32{*x} fn update(x:&mut i32){*x+=1;} fn main(){let mut n=1;update(&mut n);println!(\"{}\",read(&n));}",
    ];
    for (index, original) in cases.iter().enumerate() {
        let korr = convert(original);
        let generated = emit_rust(&korr).unwrap();
        let mut results = Vec::new();
        for (stage, source) in [("original", original.to_string()), ("converted", generated)] {
            let src = root.join(format!("{stage}_{index}.rs"));
            let bin = root.join(format!("{stage}_{index}{}", std::env::consts::EXE_SUFFIX));
            fs::write(&src, source).unwrap();
            let compile = Command::new("rustc")
                .args(["--edition=2021", "-C", "overflow-checks=off"])
                .arg(&src)
                .arg("-o")
                .arg(&bin)
                .output()
                .unwrap();
            assert!(
                compile.status.success(),
                "{stage}: {}\n{korr}",
                String::from_utf8_lossy(&compile.stderr)
            );
            results.push(Command::new(bin).output().unwrap());
        }
        assert_eq!(
            results[0].status.code(),
            results[1].status.code(),
            "{original}"
        );
        assert_eq!(results[0].stdout, results[1].stdout, "{original}");
        assert_eq!(results[0].stderr, results[1].stderr, "{original}");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn vector_macros_map_to_vectors_including_repeat_and_empty() {
    let output = convert("fn main(){let first=vec![1,2,];let second=vec![3;2];let empty:Vec<i32>=vec![];assert_eq!(first[0]+second[1],4);assert!(empty.is_empty());}");
    assert!(output.contains("[1, 2]"));
    assert!(output.contains("[3; 2]"));
    assert!(output.contains("Vec<int> = []"));
}

#[test]
fn value_parameters_and_receivers_use_default_ownership() {
    let output = convert("struct Value{number:i32} impl Value{fn consume(self)->i32{self.number}} fn take(number:i32)->i32{number}");
    assert!(output.contains("fn consume(self) int"));
    assert!(output.contains("fn take(number int) int"));
    assert!(!output.contains(" own "));
}

#[test]
fn reference_iterator_and_platform_length_method_contracts_fail_closed() {
    for source in [
        "fn length(text:&str)->i32{text.len() as i32}",
        "fn first_value(values:&[i32])->bool{values.get(0).is_some()}",
        "fn first_value(values:&[i32])->bool{values.first().is_some()}",
        "fn text(value:&str){for line in value.lines(){println!(\"{}\",line);}}",
        "fn text(value:&str){let trimmed=value.trim();println!(\"{}\",trimmed);}",
    ] {
        let errors = import_rust(source).expect_err(source);
        assert_eq!(errors[0].code, "E_IMPORT");
        assert!(errors[0].message.contains("semantic review"));
    }
}
