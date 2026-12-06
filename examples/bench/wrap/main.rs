fn main() {
    let parts: Vec<&str> = "hello world".split_whitespace().collect();
    let width = 5usize;
    let mut line = String::new();
    let mut out = String::new();
    for word in parts {
        if line.is_empty() { line.push_str(word); }
        else if line.len() + 1 + word.len() <= width { line.push(' '); line.push_str(word); }
        else {
            if !out.is_empty() { out.push('\n'); }
            out.push_str(&line);
            line = word.to_string();
        }
    }
    if !line.is_empty() {
        if !out.is_empty() { out.push('\n'); }
        out.push_str(&line);
    }
    println!("{out}");
}
