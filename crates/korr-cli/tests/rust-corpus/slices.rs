fn first(values: &[i32]) -> i32 {
    values[0]
}

fn increment(values: &mut Vec<i32>) {
    values.push(9);
}

fn main() {
    let mut values = vec![7];
    increment(&mut values);
    assert_eq!(first(&values), 7);
    println!("{}", values[1]);
    let repeated = vec![3; 2];
    assert_eq!(repeated[1], 3);
}
