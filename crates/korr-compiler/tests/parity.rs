use korr_compiler::{jit_tests, jit_tests_only};

#[test]
fn jit_vec_index_out_of_bounds_fails_the_test() {
    let src = "\
@test
fn t_vec_index_out_of_bounds()
  let values = [42]
  assert_eq(values[1], 0)
";

    let err = jit_tests(src).expect_err("out-of-bounds Vec indexing must trap in Tier 1");
    assert!(err.contains("assert failed"), "{err}");
}

#[test]
fn jit_vec_negative_index_fails_the_test() {
    let src = "\
@test
fn t_vec_negative_index()
  let values = [42]
  assert_eq(values[-1], 0)
";

    let err = jit_tests(src).expect_err("negative Vec indexing must trap in Tier 1");
    assert!(err.contains("assert failed"), "{err}");
}

#[test]
fn jit_vec_index_assignment_out_of_bounds_fails_the_test() {
    let src = "\
@test
fn t_vec_index_assignment_out_of_bounds()
  let mut values = [42]
  values[1] = 0
";

    let err = jit_tests_only(src, Some("t_vec_index_assignment_out_of_bounds"))
        .expect_err("out-of-bounds Vec assignment must trap in Tier 1");
    assert!(err.contains("assert failed"), "{err}");
}
