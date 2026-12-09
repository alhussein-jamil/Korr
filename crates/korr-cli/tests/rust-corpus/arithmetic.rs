fn square(x: i32) -> i32 {
    x * x
}

fn main() {
    assert_eq!(square(-7), 49);
    assert_eq!(square(0), 0);
}
