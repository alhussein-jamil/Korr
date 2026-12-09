struct Point {
    x: i32,
    y: i32,
}

impl Point {
    fn sum(&self) -> i32 {
        self.x + self.y
    }
}

fn main() {
    let point = Point { x: 7, y: 9 };
    assert_eq!(point.sum(), 16);
}
