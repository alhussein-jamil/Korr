struct Point {
    x: i32,
    y: i32,
}
fn manhattan(p: &Point) -> i32 {
    if p.x < 0 {
        0 - p.x
    } else {
        p.x + p.y
    }
}
