fn main() {
    let text = "ab 12 +";
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c == ' ' { i += 1; }
        else if c.is_ascii_digit() {
            while i < b.len() && (b[i] as char).is_ascii_digit() { i += 1; }
            out.push("number");
        } else if c.is_ascii_lowercase() {
            while i < b.len() && (b[i] as char).is_ascii_lowercase() { i += 1; }
            out.push("ident");
        } else { out.push("other"); i += 1; }
    }
    println!("{}", out.join(" "));
}
