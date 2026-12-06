use korr_transpile::{build_dataset, smoke_registry};
use std::env;
use std::process::exit;

fn main() {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("smoke") => match smoke_registry(100) {
            Ok((n, k)) => {
                println!("smoke processed {n} kept {k}");
                exit(0);
            }
            Err(e) => {
                eprintln!("{e}");
                exit(1);
            }
        },
        Some("build") => {
            let dir = args.next().unwrap_or_else(|| "artifacts/dataset".into());
            if let Err(e) = build_dataset(std::path::Path::new(&dir)) {
                eprintln!("{e}");
                exit(1);
            }
            println!("wrote {dir}");
        }
        _ => {
            eprintln!("usage: korr-dataset smoke | korr-dataset build <dir>");
            exit(2);
        }
    }
}
