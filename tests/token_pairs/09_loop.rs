fn sum_to(n: i32) -> i32 {
    let mut t: i32 = 0;
    let mut i: i32 = 1;
    while i <= n {
        t = t + i;
        i = i + 1;
    }
    t
}
