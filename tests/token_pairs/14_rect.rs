struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
fn area(r: &Rect) -> i32 {
    r.w * r.h
}
fn move_by(r: &mut Rect, dx: i32, dy: i32) {
    r.x = r.x + dx;
    r.y = r.y + dy;
}
