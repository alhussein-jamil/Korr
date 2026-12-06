fn main() {
    let raw = "{\"n\":[4,6]}";
    let start = raw.find('[').unwrap() + 1;
    let end = raw.find(']').unwrap();
    let mut sum = 0i32;
    for part in raw[start..end].split(',') {
        sum += part.parse::<i32>().unwrap();
    }
    println!("{sum}");
}
