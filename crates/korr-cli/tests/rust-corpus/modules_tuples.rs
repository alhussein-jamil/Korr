mod arithmetic {
    pub fn pair(number: i32) -> (i32, i32) {
        (number, number + 1)
    }
}

fn main() {
    let (left, right) = arithmetic::pair(8);
    assert_eq!(left + right, 17);
    println!("{}", left * right);
}
