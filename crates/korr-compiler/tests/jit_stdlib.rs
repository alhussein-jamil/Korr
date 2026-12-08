use korr_compiler::jit_tests;

#[test]
fn jit_string_methods() {
    jit_tests(
        "\
@test
fn t()
  let s = \"héllo\"
  let same = \"héllo\"
  assert(s.len() == 5)
  assert(s == same)
  assert(s != \"hello\")
  assert(!s.is_empty())
  assert(\"\".is_empty())
  assert(\"\".len() == 0)
  assert(s.contains(\"él\"))
  assert(!s.contains(\"x\"))
  assert(s.contains(\"\"))
  assert(!\"\".contains(\"h\"))
  assert(\"\".contains(\"\"))
  assert(s.starts_with(\"hé\"))
  assert(!s.starts_with(\"lo\"))
  assert(s.ends_with(\"lo\"))
  assert(!s.ends_with(\"hé\"))
  let raw = \"  héllo  \"
  let trimmed = raw.trim()
  assert(trimmed == \"héllo\")
  assert(trimmed.len() == 5)
  assert(\"  \".trim() == \"\")
  assert(\"\u{00A0}héllo\u{00A0}\".trim() == \"héllo\")
  assert(\"héllo\".to_upper() == \"HÉLLO\")
  assert(\"HÉLLO\".to_lower() == \"héllo\")
  assert(\"é\".to_upper() == \"É\")
  assert(\"É\".to_lower() == \"é\")
  assert(\"ß\".to_upper() == \"SS\")
  assert(\"ß\".len() == 1)
  assert(\"ß\".to_upper().len() == 2)
  assert(\"İ\".to_lower() == \"i\u{0307}\")
  assert(\"  É  \".trim().to_lower() == \"é\")
",
    )
    .expect("string methods");
}

#[test]
fn jit_vec_methods() {
    jit_tests(
        "\
@test
fn t()
  let mut xs = Vec<int>::new()
  assert(xs.is_empty())
  assert(xs.len() == 0)
  xs.push(10)
  xs.push(20)
  xs.push(30)
  assert(!xs.is_empty())
  assert(xs.len() == 3)
  assert(xs[0] == 10)
  assert(xs[1] == 20)
  assert(xs[2] == 30)
  xs[1] = 25
  assert(xs[1] == 25)
  assert(xs[0] == 10)
  assert(xs[2] == 30)
  xs.get(1)
  xs.pop()
  assert(xs.len() == 2)
  assert(xs[0] == 10)
  assert(xs[1] == 25)
  xs.pop()
  assert(xs.len() == 1)
  assert(xs[0] == 10)
  assert(!xs.is_empty())
  xs.pop()
  assert(xs.is_empty())
  assert(xs.len() == 0)
  xs.pop()
  assert(xs.is_empty())
  assert(xs[0] == 0)
",
    )
    .expect("vec methods");
}

#[test]
fn jit_stdlib_still_falls_back() {
    let samples = [
        "\
@test
fn t()
  let s = \"ab\"
  let t = s.replace(\"a\", \"c\")
  assert(t == \"cb\")
",
        "\
@test
fn t()
  let mut s = HashSet<int>::new()
  s.insert(1)
  assert(s.contains(1))
",
        "\
@test
fn t()
  let j = json_parse(\"{}\")
  assert(true)
",
        "\
@test
fn t()
  let h = spawn(|| 1)
  assert(true)
",
        "\
@test
fn t()
  let pair = channel<int>()
  assert(true)
",
        "\
@test
fn t()
  let mut m = HashMap<String, String>::new()
  m.insert(\"a\", \"b\")
  assert(m.contains_key(\"a\"))
",
        "\
@test
fn t()
  let mut m = HashMap<int, float>::new()
  m.insert(1, 1.5)
  assert(m.len()==1)
",
    ];
    for src in samples {
        let err = jit_tests(src).unwrap_err();
        assert_eq!(err, "JIT_FALLBACK", "{src}\n{err}");
    }

    // String interpolation and Option match on HashMap::get now execute natively in JIT.
    jit_tests(
        "\
@test
fn t()
  let s = \"hi {1}\"
  assert(s == \"hi 1\")
  let mut m = HashMap<String, int>::new()
  m.insert(\"a\", 1)
  match m.get(\"a\")
    Some(n) => assert(n == 1)
    None => assert(false)
",
    )
    .expect("native interp and Option match");
}

#[test]
fn jit_hashmap_string_and_int_keys() {
    jit_tests(
        "\
@test
fn t()
  let mut m = HashMap<String, int>::new()
  assert(m.len() == 0)
  m.insert(\"a\", 1)
  m.insert(\"b\", 2)
  m.get(\"a\")
  m.get(\"missing\")
  assert(m.len() == 2)
  assert(m.contains_key(\"a\"))
  assert(!m.contains_key(\"c\"))
  m.insert(\"a\", 5)
  assert(m.contains_key(\"a\"))
  assert(m.len() == 2)
  m.remove(\"b\")
  assert(!m.contains_key(\"b\"))
  assert(m.len() == 1)
  let mut n = HashMap<int, int>::new()
  assert(n.len() == 0)
  n.insert(3, 9)
  n.insert(0, 4)
  n.get(3)
  n.get(1)
  assert(n.len() == 2)
  assert(n.contains_key(3))
  assert(n.contains_key(0))
  assert(!n.contains_key(1))
  n.remove(3)
  assert(!n.contains_key(3))
  assert(n.len() == 1)
  let mut wide = HashMap<long, long>::new()
  wide.insert(3 as long, 9 as long)
  wide.get(3 as long)
  wide.get(1 as long)
  assert(wide.len() == 1)
  assert(wide.contains_key(3 as long))
  assert(!wide.contains_key(1 as long))
  wide.remove(3 as long)
  assert(wide.len() == 0)
",
    )
    .expect("hashmap jit");
}
