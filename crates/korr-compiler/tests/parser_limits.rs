//! Stack overflows abort the process, so stress probes run in child processes.
use std::process::Command;

#[test]
fn depth_budgets_reject_adversarial_ast_shapes_without_aborting() {
    for case in [
        "binary",
        "postfix",
        "calls",
        "modules",
        "elif",
        "parentheses",
        "interpolation",
    ] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "depth_budget_probe", "--nocapture"])
            .env("KORR_DEPTH_PROBE", case)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{case}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn depth_budget_probe() {
    let Ok(case) = std::env::var("KORR_DEPTH_PROBE") else {
        return;
    };
    let source = match case.as_str() {
        "binary" => format!("fn f() int\n  {}\n", vec!["1"; 20_000].join("+")),
        "postfix" => format!("fn f()\n  let x = a{}\n", ".x".repeat(20_000)),
        "calls" => format!("fn f()\n  let x = a{}\n", "()".repeat(20_000)),
        "modules" => {
            let mut source = String::new();
            for depth in 0..1500 {
                source.push_str(&format!("{}mod m\n", "  ".repeat(depth)));
            }
            source.push_str(&format!(
                "{}fn f()\n{}1\n",
                "  ".repeat(1500),
                "  ".repeat(1501)
            ));
            source
        }
        "elif" => format!(
            "fn f() int\n  if true\n    1\n{}  else\n    0\n",
            "  elif true\n    1\n".repeat(5000)
        ),
        "parentheses" => format!(
            "fn f() int\n  {}1{}\n",
            "(".repeat(20_000),
            ")".repeat(20_000)
        ),
        "interpolation" => format!("fn f() String\n  \"{{{}}}\"\n", vec!["1"; 20_000].join("+")),
        _ => panic!("unknown probe"),
    };
    let diagnostics = korr_compiler::diagnostics_json(&source);
    if case != "interpolation" {
        assert!(diagnostics.contains("E_PARSE"), "{case}: {diagnostics}");
        assert!(diagnostics.contains("deep"), "{case}: {diagnostics}");
    }
    let formatted = korr_compiler::format_source(&source);
    assert_eq!(korr_compiler::format_source(&formatted), formatted);
}

#[test]
fn unexpected_unicode_reports_whole_character_and_character_column() {
    let diagnostics = korr_compiler::diagnostics_json("fn f()\n  let x = \"café\" 🦀\n");
    assert!(
        diagnostics.contains("unexpected character 🦀"),
        "{diagnostics}"
    );
    assert!(diagnostics.contains("\"col\":18"), "{diagnostics}");
    assert!(korr_compiler::diagnostics_json("fn café()\n  1\n").contains("unexpected character é"));
}
