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
