use korr_compiler::jit_tests;

#[test]
fn jit_const_primitives_and_assert_eq() {
    let src = "\
const TOP_INT = 21
const TOP_DOUBLE = TOP_INT * 2
const TOP_LONG long = 5000000000
const TOP_UINT uint = 12
const TOP_ULONG ulong = 99
const TOP_FLOAT float = 3.5
const TOP_BOOL bool = true

mod cfg
  pub const PORT = 8080
  pub const SCALE float = 1.25

@test
fn t_consts_types()
  let expected_long long = 5000000000
  assert_eq(TOP_DOUBLE, 42)
  assert_eq(TOP_LONG, expected_long)
  assert_eq(TOP_UINT, 12 as uint)
  assert_eq(TOP_ULONG, 99 as ulong)
  assert_eq(TOP_FLOAT, 3.5)
  assert_eq(TOP_BOOL, true)

fn shadow_helper() int
  const TOP_INT = 999
  TOP_INT

@test
fn t_consts_shadow_1()
  const LOCAL_INT = 8
  assert_eq(shadow_helper(), 999)
  assert_eq(LOCAL_INT, 8)
  assert_eq(TOP_INT, 21)

@test
fn t_consts_shadow_2()
  const TOP_INT = 100
  assert_eq(TOP_INT, 100)

@test
fn t_consts_shadow_3()
  const LOCAL_BOOL = false
  assert_eq(LOCAL_BOOL, false)

@test
fn t_consts_mod()
  assert_eq(cfg::PORT, 8080)
  assert_eq(cfg::SCALE, 1.25)

@test
fn t_assert_eq_strings()
  assert_eq(\"korr\", \"korr\")
  let dyn_s = \"  Korr  \".trim().to_lower()
  assert_eq(dyn_s, \"korr\")
";
    assert!(jit_tests(src).is_ok(), "{}", jit_tests(src).unwrap_err());

    let fail_int = "\
@test
fn t_fail_int()
  assert_eq(1, 2)
";
    let err = jit_tests(fail_int).unwrap_err();
    assert!(err.contains("assert failed"), "{err}");

    let fail_float = "\
@test
fn t_fail_float()
  assert_eq(1.5, 2.5)
";
    let err = jit_tests(fail_float).unwrap_err();
    assert!(err.contains("assert failed"), "{err}");

    let fail_str = "\
@test
fn t_fail_str()
  assert_eq(\"abc\", \"xyz\")
";
    let err = jit_tests(fail_str).unwrap_err();
    assert!(err.contains("assert failed"), "{err}");
}

#[test]
fn jit_defer_lifo_normal_and_early_return() {
    let src = "\
fn push_val(log w Vec<int>, v r int) int
  log.push(v)
  v

fn early_return_helper(log w Vec<int>, early r bool) int
  defer push_val(log, 1)
  if true
    defer push_val(log, 2)
  defer push_val(log, 3)
  if early
    defer push_val(log, 4)
    return 77
  defer push_val(log, 5)
  99

fn try_helper(log w Vec<int>, fail r bool) Result<int, int>
  defer push_val(log, 10)
  if fail
    return Err(1)
  Ok(20)

fn try_caller(log w Vec<int>, fail r bool) Result<int, int>
  defer push_val(log, 30)
  let x = try_helper(log, fail)?
  defer push_val(log, 40)
  Ok(x)

@test
fn t_defer()
  let mut log1 = Vec<int>::new()
  let r1 = early_return_helper(log1, false)
  assert_eq(r1, 99)
  // Expected: inner(2), then LIFO outer(5, 3, 1)
  assert_eq(log1.len(), 4)
  assert_eq(log1[0], 2)
  assert_eq(log1[1], 5)
  assert_eq(log1[2], 3)
  assert_eq(log1[3], 1)

  let mut log2 = Vec<int>::new()
  let r2 = early_return_helper(log2, true)
  assert_eq(r2, 77)
  // Expected: inner(2), then early block(4), then LIFO outer(3, 1) — 5 never reached!
  assert_eq(log2.len(), 4)
  assert_eq(log2[0], 2)
  assert_eq(log2[1], 4)
  assert_eq(log2[2], 3)
  assert_eq(log2[3], 1)

  let mut log3 = Vec<int>::new()
  for i in 0..3
    defer push_val(log3, 100 + i)
    if i == 1
      continue
    if i == 2
      break
    push_val(log3, i)
  // i=0: push(0), defer(100); i=1: defer(101); i=2: defer(102) on break
  assert_eq(log3.len(), 4)
  assert_eq(log3[0], 0)
  assert_eq(log3[1], 100)
  assert_eq(log3[2], 101)
  assert_eq(log3[3], 102)

  let mut log4 = Vec<int>::new()
  let _ = try_caller(log4, true)
  // try_helper ran defer(10), then try_caller `?` ran defer(30)
  assert_eq(log4.len(), 2)
  assert_eq(log4[0], 10)
  assert_eq(log4[1], 30)
";
    assert!(jit_tests(src).is_ok(), "{}", jit_tests(src).unwrap_err());
}

#[test]
fn jit_fixed_size_arrays() {
    let src = "\
fn sum_arr(a r [int; 4]) int
  let mut total = 0
  for i in 0..a.len()
    total += a[i]
  total

fn bump_first(a w [int; 4], delta r int)
  a[0] += delta

fn make_zeros() [int; 4]
  [0; 4]

@test
fn t_arrays()
  let mut z [int; 4] = make_zeros()
  assert_eq(z.len(), 4)
  assert_eq(z[0], 0)
  assert_eq(z[3], 0)
  z[1] = 5
  z[2] = 6
  bump_first(z, 3)
  assert_eq(z[0], 3)
  assert_eq(sum_arr(z), 14)

  let mut xs [int; 4] = [10, 20, 30, 40]
  assert_eq(xs.len(), 4)
  assert_eq(xs[0], 10)
  assert_eq(xs[3], 40)
  xs[2] = 35
  assert_eq(xs[2], 35)
  assert_eq(sum_arr(xs), 105)

  // Value copy semantics on binding
  let mut copy [int; 4] = xs
  copy[0] = 999
  assert_eq(xs[0], 10)
  assert_eq(copy[0], 999)

  // Float, long, bool, and N > 8 repeat arrays
  let mut fs [float; 3] = [1.5, 2.5, 4.0]
  assert_eq(fs.len(), 3)
  fs[1] += 0.5
  assert_eq(fs[1], 3.0)

  let ls [long; 2] = [100 as long, 200 as long]
  assert_eq(ls.len(), 2)
  assert_eq(ls[1], 200 as long)

  let bs [bool; 2] = [true, false]
  assert_eq(bs.len(), 2)
  assert_eq(bs[0], true)
  assert_eq(bs[1], false)

  let big [int; 16] = [7; 16]
  assert_eq(big.len(), 16)
  assert_eq(big[0], 7)
  assert_eq(big[15], 7)
";
    assert!(jit_tests(src).is_ok(), "{}", jit_tests(src).unwrap_err());

    let oob_read = "\
@test
fn t_oob()
  let arr [int; 4] = [1, 2, 3, 4]
  let i = 4
  assert_eq(arr[i], 0)
";
    let err = jit_tests(oob_read).unwrap_err();
    assert!(err.contains("assert failed"), "{err}");
}

#[test]
fn jit_option_values_and_match() {
    let src = "\
fn find_int(flag r bool) Option<int>
  if flag
    return Some(42)
  None

fn find_str(flag r bool) Option<String>
  if flag
    return Some(\"korr\")
  None

fn find_float(flag r bool) Option<float>
  if flag
    return Some(2.5)
  None

fn find_bool(flag r bool) Option<bool>
  if flag
    return Some(true)
  None

fn find_vec(flag r bool) Option<Vec<int>>
  if flag
    return Some([10, 20, 30])
  None

fn describe_opt(o r Option<int>) int
  match o
    Some(0) => 999
    Some(x) if x > 10 =>
      let bonus = x + 5
      bonus
    Some(x) => x
    None => -1

@test
fn t_option_match()
  assert_eq(describe_opt(find_int(true)), 47)
  assert_eq(describe_opt(Some(0)), 999)
  assert_eq(describe_opt(Some(7)), 7)
  assert_eq(describe_opt(find_int(false)), -1)

  let s = match find_str(true)
    Some(v) => v
    None => \"empty\"
  assert_eq(s, \"korr\")
  assert_eq(find_str(false).unwrap_or(\"fallback\"), \"fallback\")
  assert(find_str(true).is_some())
  assert(find_str(false).is_none())

  let f = match find_float(true)
    Some(v) => v + 1.5
    None => 0.0
  assert_eq(f, 4.0)
  assert_eq(find_float(false).unwrap_or(9.5), 9.5)

  let b = match find_bool(true)
    Some(v) => v
    _ => false
  assert_eq(b, true)

  let vlen = match find_vec(true)
    Some(xs) => xs[0] + xs[2]
    None => 0
  assert_eq(vlen, 40)
  assert(find_vec(false).is_none())

  // Equality and collection Option returns (distinguish Some(0) from None)
  assert_eq(Some(5), Some(5))
  assert(Some(0) != None)
  let none_int Option<int> = None
  assert(none_int == None)

  let mut xs = [0, 7]
  match xs.get(0)
    Some(v) => assert_eq(v, 0)
    None => assert(false)
  match xs.get(9)
    Some(_) => assert(false)
    None => assert(true)
  match xs.pop()
    Some(v) => assert_eq(v, 7)
    None => assert(false)
  match xs.pop()
    Some(v) => assert_eq(v, 0)
    None => assert(false)
  match xs.pop()
    Some(_) => assert(false)
    None => assert(true)

  let mut m = HashMap<String, int>::new()
  m.insert(\"zero\", 0)
  match m.get(\"zero\")
    Some(v) => assert_eq(v, 0)
    None => assert(false)
  match m.get(\"missing\")
    Some(_) => assert(false)
    None => assert(true)
  assert_eq(m.remove(\"zero\").unwrap_or(-1), 0)
  assert(m.remove(\"zero\").is_none())
";
    assert_eq!(jit_tests(src), Ok(()));
}

#[test]
fn jit_result_values_match_and_try() {
    let src = "\
fn div_int(a r int, b r int) int!String
  if b == 0
    return Err(\"div by zero\")
  Ok(a / b)

fn half_float(x r float) float!String
  if x < 0.0
    return Err(\"neg\")
  Ok(x / 2.0)

fn make_pair_vec(ok r bool) Vec<int>!int
  if !ok
    return Err(500)
  Ok([3, 4])

fn chain_float(x r float) float!String
  let h = half_float(x)?
  Ok(h + 1.0)

fn chain_vec(ok r bool) int!int
  let xs = make_pair_vec(ok)?
  Ok(xs[0] + xs[1])

@test
fn t_result_match_and_try()
  let r1 = match div_int(20, 4)
    Ok(v) => v + 1
    Err(_) => -1
  assert_eq(r1, 6)

  let r2 = match div_int(10, 0)
    Ok(_) => \"ok\"
    Err(msg) => msg
  assert_eq(r2, \"div by zero\")

  assert(div_int(6, 2).is_ok())
  assert(div_int(6, 0).is_err())
  assert_eq(div_int(6, 0).unwrap_or(99), 99)

  let f1 = match chain_float(10.0)
    Ok(v) => v
    Err(_) => -1.0
  assert_eq(f1, 6.0)
  assert_eq(chain_float(-2.0).unwrap_or(-5.0), -5.0)

  let s1 = match chain_vec(true)
    Ok(total) => total
    Err(code) => code
  assert_eq(s1, 7)

  let s2 = match chain_vec(false)
    Ok(total) => total
    Err(code) => code
  assert_eq(s2, 500)

  let b_res bool!int = Ok(true)
  match b_res
    Ok(flag) => assert(flag)
    Err(_) => assert(false)

  assert_eq(div_int(8, 2), Ok(4))
  assert(div_int(8, 0) != Ok(0))
";
    assert_eq!(jit_tests(src), Ok(()));
}

#[test]
fn jit_for_in_vec_int_and_string() {
    let src = "\
fn sum_with_control(xs own Vec<int>) int
  let mut total = 0
  for x in xs
    if x == 20
      continue
    if x == 50
      break
    total += x
  total

fn join_filtered(words own Vec<String>) String
  let mut out = \"\"
  for w in words
    if w == \"skip\"
      continue
    if w == \"stop\"
      break
    if out == \"\"
      out = w
    else
      out = \"{out},{w}\"
  out

@test
fn t_for_in_vec()
  let mut nums = Vec<int>::new()
  nums.push(10)
  nums.push(20)
  nums.push(30)
  nums.push(50)
  nums.push(100)
  assert_eq(sum_with_control(nums), 40)

  let empty_ints Vec<int> = []
  assert_eq(sum_with_control(empty_ints), 0)

  let lit_ints = [1, 2, 3, 4]
  let mut prod = 1
  for n in lit_ints
    prod *= n
  assert_eq(prod, 24)

  let mut words = Vec<String>::new()
  words.push(\"alpha\")
  words.push(\"skip\")
  words.push(\"beta\")
  words.push(\"stop\")
  words.push(\"gamma\")
  assert_eq(join_filtered(words), \"alpha,beta\")

  let lit_words = [\"one\", \"two\"]
  assert_eq(join_filtered(lit_words), \"one,two\")

  let empty_words Vec<String> = []
  assert_eq(join_filtered(empty_words), \"\")

  // Nested for-in + defer LIFO per iteration
  let mut log = Vec<int>::new()
  for a in [1, 2]
    defer log.push(a * 100)
    for b in [10, 20]
      if b == 10
        continue
      log.push(a + b)
  assert_eq(log.len(), 4)
  assert_eq(log[0], 21)
  assert_eq(log[1], 100)
  assert_eq(log[2], 22)
  assert_eq(log[3], 200)
";
    assert_eq!(jit_tests(src), Ok(()));
}

#[test]
fn jit_string_interpolation() {
    let src = "\
fn greet(name r String, x r int, flag r bool) String
  \"hello {name}, n={x + 1}, ok={flag}\"

@test
fn t_interp()
  let name = \"korr\"
  let x = 41
  let flag = true
  assert_eq(greet(name, x, flag), \"hello korr, n=42, ok=true\")
  assert_eq(greet(\"jit\", -6, false), \"hello jit, n=-5, ok=false\")

  let pi float = 3.5
  let big long = 5000000000
  let u uint = 12
  let ul ulong = 99
  let msg = \"f={pi} l={big} u={u} ul={ul}\"
  assert_eq(msg, \"f=3.5 l=5000000000 u=12 ul=99\")

  let plain = \"no holes\"
  assert_eq(plain, \"no holes\")
  let only_hole = \"{x}\"
  assert_eq(only_hole, \"41\")
";
    assert_eq!(jit_tests(src), Ok(()));

    // User-struct Display interpolation still falls back cleanly to Tier 2.
    let struct_interp = "\
struct Point
  x int
  y int

@test
fn t_struct_interp()
  let p = Point{x: 1, y: 2}
  let s = \"{p}\"
  assert(s.len() > 0)
";
    assert_eq!(jit_tests(struct_interp).unwrap_err(), "JIT_FALLBACK");
}
