use std::fs;
use std::io::{self, Read};

const USAGE: &str = "usage: korr import-rust [--json] <path|->";

/// Writes converted source only after the entire input passes conversion.
pub fn run(args: impl Iterator<Item = String>) -> i32 {
    let mut path = None;
    let mut json = false;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return 0;
            }
            "--json" => json = true,
            _ if (arg.starts_with('-') && arg != "-") || path.is_some() => {
                eprintln!("{USAGE}");
                return 2;
            }
            _ => path = Some(arg),
        }
    }
    let Some(path) = path else {
        eprintln!("{USAGE}");
        return 2;
    };
    let source = if path == "-" {
        let mut source = String::new();
        io::stdin().read_to_string(&mut source).map(|_| source)
    } else {
        fs::read_to_string(&path)
    };
    let source = match source {
        Ok(source) => source,
        Err(error) => {
            report(json, &path, "E_IO", 0, 0, &error.to_string());
            return 1;
        }
    };
    match korr_compiler::import_rust(&source) {
        Ok(converted) => {
            print!("{converted}");
            0
        }
        Err(errors) => {
            for error in errors {
                report(
                    json,
                    &path,
                    error.code,
                    error.line,
                    error.col,
                    &error.message,
                );
            }
            1
        }
    }
}

fn report(json: bool, path: &str, code: &str, line: usize, col: usize, message: &str) {
    if json {
        let path = super::escape_json(path);
        let code = super::escape_json(code);
        let message = super::escape_json(message);
        eprintln!("{{\"file\":\"{path}\",\"code\":\"{code}\",\"line\":{line},\"col\":{col},\"message\":\"{message}\"}}");
    } else {
        eprintln!("{path}:{line}:{col}: {code}: {message}");
    }
}
