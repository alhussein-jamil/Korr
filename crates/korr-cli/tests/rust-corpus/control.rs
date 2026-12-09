fn main() {
    let mut total = 0;
    for value in 0..10 {
        if value % 2 == 0 {
            total += value;
        }
    }
    assert_eq!(total, 20);
}
