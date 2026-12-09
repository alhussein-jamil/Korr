fn main() {
    let mut total = 0;
    let mut step = 0;
    while step < 8 {
        step += 1;
        if step % 2 == 0 {
            continue;
        }
        total += step;
    }
    loop {
        if total <= 10 {
            break;
        }
        total -= 1;
    }
    assert_eq!(total, 10);
    println!("{}", total);
}
