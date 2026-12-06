fn main() {
    let mut rows = vec!["b 2".to_string(), "a 9".to_string(), "c 1".to_string()];
    rows.sort_by_key(|s| s.split_whitespace().nth(1).unwrap().parse::<i32>().unwrap());
    for row in &rows {
        println!("row {row}");
    }
}
