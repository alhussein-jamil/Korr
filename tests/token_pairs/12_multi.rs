mod geom {
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }
    pub fn dist2(a: &Point, b: &Point) -> i32 {
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        dx * dx + dy * dy
    }
}
use geom::dist2;
#[test]
fn origin() {
    let p = Point { x: 0, y: 0 };
    assert_eq!(dist2(&p, &p), 0);
}
