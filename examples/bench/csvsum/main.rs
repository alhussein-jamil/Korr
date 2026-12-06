fn main() {
    let t = "alice,3\nbob,4\n";
    let mut n = 0i32;
    for row in t.lines() {
        if let Some(cell) = row.split(',').nth(1) { n += cell.parse::<i32>().unwrap_or(0); }
    }
    println!("{n}");
}
