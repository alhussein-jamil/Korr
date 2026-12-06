fn main() {
    let t = "{\"a\":1,\"b\":20}";
    let mut n = 0i32;
    let mut cur = String::new();
    for c in t.chars() {
        if c.is_ascii_digit() { cur.push(c); }
        else if !cur.is_empty() { n += cur.parse::<i32>().unwrap(); cur.clear(); }
    }
    if !cur.is_empty() { n += cur.parse::<i32>().unwrap(); }
    println!("{n}");
}
