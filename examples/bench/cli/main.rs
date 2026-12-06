fn main() {
    let parts: Vec<&str> = "get --n 4".split_whitespace().collect();
    let mut i = 0;
    let mut found = "";
    while i < parts.len() {
        if parts[i] == "--n" && i + 1 < parts.len() { found = parts[i + 1]; break; }
        i += 1;
    }
    println!("{found}");
}
