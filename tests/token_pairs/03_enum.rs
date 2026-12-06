enum Opt<T> {
    None,
    Some(T),
}
fn unwrap_or(o: &Opt<i32>, d: i32) -> i32 {
    match o {
        Opt::None => d,
        Opt::Some(v) => *v,
    }
}
