use korr_compiler::{diagnostics_json, diagnostics_project, emit_rust, jit_tests};

fn fixtures() -> Vec<std::path::PathBuf> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut v: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "kr"))
        .collect();
    v.sort();
    v
}

#[test]
fn fixtures_parse() {
    for path in fixtures() {
        let src = std::fs::read_to_string(&path).unwrap();
        let json = diagnostics_json(&src);
        assert!(
            !json.contains("E_PARSE"),
            "{} parsed with {}",
            path.display(),
            json
        );
    }
}

#[test]
fn parse_error_json() {
    assert_eq!(
        diagnostics_json("fn\n"),
        r#"{"errors":[{"code":"E_PARSE","line":1,"col":3,"message":"expected name"}]}"#
    );
}

#[test]
fn type_error_json() {
    assert_eq!(
        diagnostics_json("fn f(a r int) int\n  a+true\n"),
        r#"{"errors":[{"code":"E_TYPE","line":2,"col":5,"message":"expected int, found bool"}]}"#
    );
}

#[test]
fn moved_json() {
    let src = "\
struct Box
  v String
fn eat(b own Box) Box
  let x = b
  let y = b
  x
";
    assert_eq!(
        diagnostics_json(src),
        r#"{"errors":[{"code":"E_MOVED","line":5,"col":11,"message":"use of moved value b"}]}"#
    );
}

#[test]
fn mode_json() {
    let src = "\
fn bad(xs w Vec<int>) Vec<int>
  xs
";
    assert_eq!(
        diagnostics_json(src),
        r#"{"errors":[{"code":"E_MODE","line":2,"col":3,"message":"cannot move out of w borrow xs"}]}"#
    );
}

#[test]
fn borrow_json() {
    let src = "\
fn both(a w Vec<int>, b r Vec<int>)
  a.push(b.len())
fn bad(xs w Vec<int>)
  both(xs, xs)
";
    assert_eq!(
        diagnostics_json(src),
        r#"{"errors":[{"code":"E_BORROW","line":4,"col":12,"message":"cannot borrow xs as r while borrowed as w"}]}"#
    );
}

#[test]
fn emit_add() {
    assert_eq!(
        emit_rust("fn add(a r int, b r int) int\n  a+b\n").unwrap(),
        "\
fn add(a: i32, b: i32) -> i32 {
    i32::wrapping_add(a, b)
}
"
    );
}

#[test]
fn emit_struct() {
    let src = "\
struct Point
  x int
  y int
fn manhattan(p r Point) int
  if p.x<0
    0-p.x
  else
    p.x+p.y
";
    assert_eq!(
        emit_rust(src).unwrap(),
        "\
#[derive(Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
fn manhattan(p: Point) -> i32 {
    if p.x < 0 {
        i32::wrapping_sub(0, p.x)
    } else {
        i32::wrapping_add(p.x, p.y)
    }
}
"
    );
}

#[test]
fn emit_rect() {
    let src = "\
struct Rect
  x int
  y int
  w int
  h int
fn area(r r Rect) int
  r.w*r.h
fn move_by(r w Rect, dx r int, dy r int)
  r.x=r.x+dx
  r.y=r.y+dy
";
    assert_eq!(
        emit_rust(src).unwrap(),
        "\
#[derive(Clone, Copy)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
fn area(r: Rect) -> i32 {
    i32::wrapping_mul(r.w, r.h)
}
fn move_by(r: &mut Rect, dx: i32, dy: i32) {
    r.x = i32::wrapping_add(r.x, dx);
    r.y = i32::wrapping_add(r.y, dy);
}
"
    );
}

#[test]
fn emit_enum() {
    let src = std::fs::read_to_string(
        fixtures()
            .into_iter()
            .find(|p| p.ends_with("03_enum.kr"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        emit_rust(&src).unwrap(),
        "\
#[derive(Clone, Copy)]
pub enum Opt<T> {
    None,
    Some(T),
}
fn unwrap_or(o: Opt<i32>, d: i32) -> i32 {
    match o {
        Opt::None => d,
        Opt::Some(v) => v,
    }
}
"
    );
}

#[test]
fn emit_result() {
    let src = "\
fn parse_byte(n r int) int!String
  if n<0
    return Err(\"neg\")
  if n>255
    return Err(\"big\")
  Ok(n)
";
    assert_eq!(
        emit_rust(src).unwrap(),
        "\
fn parse_byte(n: i32) -> Result<i32, String> {
    if n < 0 {
        return Err(String::from(\"neg\"));
    }
    if n > 255 {
        return Err(String::from(\"big\"));
    }
    Ok(n)
}
"
    );
}

#[test]
fn emit_loop() {
    let src = std::fs::read_to_string(
        fixtures()
            .into_iter()
            .find(|p| p.ends_with("09_loop.kr"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        emit_rust(&src).unwrap(),
        "\
fn sum_to(n: i32) -> i32 {
    let mut t = 0;
    let mut i = 1;
    while i <= n {
        t = i32::wrapping_add(t, i);
        i = i32::wrapping_add(i, 1);
    }
    t
}
"
    );
}

#[test]
fn emit_generic() {
    let src = std::fs::read_to_string(
        fixtures()
            .into_iter()
            .find(|p| p.ends_with("06_generic.kr"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        emit_rust(&src).unwrap(),
        "\
fn id<T>(x: T) -> T {
    x
}
fn both<T>(a: T, b: T) -> T {
    a
}
"
    );
}

#[test]
fn emit_vec() {
    let src = std::fs::read_to_string(
        fixtures()
            .into_iter()
            .find(|p| p.ends_with("18_vec.kr"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        emit_rust(&src).unwrap(),
        "\
fn push_one(xs: &mut Vec<i32>) {
    xs.push(1);
}
fn take(xs: Vec<i32>) -> i32 {
    (xs.len() as i32)
}
"
    );
}

#[test]
fn emit_extern() {
    let src = "\
extern \"C\"
  fn abs(x r int) int
fn mag(x r int) int
  abs(x)
";
    assert_eq!(
        emit_rust(src).unwrap(),
        "\
extern \"C\" {
    fn abs(x: i32) -> i32;
}
fn mag(x: i32) -> i32 {
    i32::wrapping_abs(x)
}
"
    );
}

#[test]
fn emit_mod() {
    let src = std::fs::read_to_string(
        fixtures()
            .into_iter()
            .find(|p| p.ends_with("11_modules.kr"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        emit_rust(&src).unwrap(),
        "\
mod math {
    pub fn double(n: i32) -> i32 {
        i32::wrapping_add(n, n)
    }
}
use crate::math::double;
"
    );
}

#[test]
fn emit_impl() {
    let src = "\
struct Point
  x int
  y int
impl Point
  fn origin() Point
    Point{x:0,y:0}
  fn dx(self r, o r Point) int
    self.x-o.x
";
    assert_eq!(
        emit_rust(src).unwrap(),
        "\
#[derive(Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
impl Point {
    fn origin() -> Point {
        Point { x: 0, y: 0 }
    }
    fn dx(&self, o: Point) -> i32 {
        i32::wrapping_sub(self.x, o.x)
    }
}
"
    );
}

#[test]
fn emit_longs() {
    let src = std::fs::read_to_string(
        fixtures()
            .into_iter()
            .find(|p| p.ends_with("08_longs.kr"))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        emit_rust(&src).unwrap(),
        "\
fn widen(a: i32, b: i64) -> i64 {
    i64::wrapping_add(a as i64, b)
}
fn mask(a: u32, b: u64) -> u64 {
    u64::wrapping_add(a as u64, b)
}
fn scale(a: f64, b: f64) -> f64 {
    a * b
}
"
    );
}

#[test]
fn emit_test_attr() {
    let src = "\
fn add(a r int, b r int) int
  a+b
@test
fn add_ok()
  assert(add(1,2)==3)
";
    assert_eq!(
        emit_rust(src).unwrap(),
        "\
fn add(a: i32, b: i32) -> i32 {
    i32::wrapping_add(a, b)
}
#[test]
fn add_ok() {
    assert!(add(1, 2) == 3);
}
"
    );
}

#[test]
fn project_modules() {
    let main = "\
mod geom
use geom::Point
use geom::dist2
fn main()
  let p = Point{x:3,y:4}
  print(dist2(p,p))
";
    let geom = "\
struct Point
  x int
  y int
fn dist2(a r Point, b r Point) int
  let dx = a.x-b.x
  let dy = a.y-b.y
  dx*dx+dy*dy
";
    assert_eq!(
        diagnostics_project(main, &[("geom", geom)]),
        r#"{"errors":[]}"#
    );
}

#[test]
fn jit_add() {
    jit_tests(
        "\
fn add(a r int, b r int) int
  a+b
@test
fn t()
  assert(add(2,3)==5)
",
    )
    .unwrap();
}

#[test]
fn jit_loop_struct_enum_result_generic_vec() {
    jit_tests(
        "\
struct Point
  x int
  y int
enum Opt<T>
  None
  Some(T)
fn id<T>(x own T) T
  x
fn sum_to(n r int) int
  let mut t = 0
  let mut i = 1
  while i<=n
    t=t+i
    i=i+1
  t
fn parse_byte(n r int) int!String
  if n<0
    return Err(\"neg\")
  if n>255
    return Err(\"big\")
  Ok(n)
fn nest(n r int) int!String
  let v = parse_byte(n)?
  Ok(v+1)
fn bump(p w Point)
  p.x=p.x+1
fn unwrap_or(o r Opt<int>, d r int) int
  match o
    None => d
    Some(v) => v
@test
fn t()
  assert(sum_to(5)==15)
  assert(id(4)==4)
  let mut p = Point{x:1,y:2}
  bump(p)
  assert(p.x==2)
  assert(unwrap_or(Some(3), 0)==3)
  assert(unwrap_or(None, 9)==9)
  match nest(2)
    Ok(v) => assert(v==3)
    Err(_) => assert(false)
  let mut xs = Vec<int>::new()
  xs.push(7)
  assert(xs.len()==1)
",
    )
    .unwrap();
}

#[test]
fn jit_abs() {
    jit_tests(
        "\
extern \"C\"
  fn abs(x r int) int
fn mag(x r int) int
  abs(x)
@test
fn t()
  assert(mag(0-3)==3)
",
    )
    .unwrap();
}

#[test]
fn jit_for_index_break() {
    jit_tests(
        "\
fn fill(n r int) int
  let mut xs = Vec<int>::new()
  for i in 0..n
    xs.push(i)
  xs[0] = 9
  xs[n - 1]
fn stopped() int
  let mut t = 0
  for i in 0..10
    if i == 4
      break
    t = t + 1
  t
@test
fn t()
  assert(fill(4)==3)
  assert(stopped()==4)
",
    )
    .unwrap();
}

#[test]
fn jit_assert_fails() {
    let err = jit_tests("@test\nfn t()\n  assert(1==0)\n").unwrap_err();
    assert!(err.contains("assert"), "{err}");
}
