impl Point {
    fn origin() -> Point {
        Point { x: 0, y: 0 }
    }
    fn dx(&self, o: &Point) -> i32 {
        self.x - o.x
    }
}
