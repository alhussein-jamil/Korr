use std::collections::HashMap;
fn main() {
    let mut counts: HashMap<&str, i32> = HashMap::new();
    for w in "a b a".split_whitespace() { *counts.entry(w).or_insert(0) += 1; }
    let mut keys: Vec<_> = counts.keys().copied().collect();
    keys.sort();
    for k in keys { println!("{k} {}", counts[k]); }
}
