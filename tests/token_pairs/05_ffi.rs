extern "C" {
    fn abs(x: i32) -> i32;
}
fn mag(x: i32) -> i32 {
    unsafe { abs(x) }
}
