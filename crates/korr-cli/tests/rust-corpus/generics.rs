fn identity<T>(value: T) -> T {
    value
}

fn main() {
    assert_eq!(identity(42), 42);
    assert_eq!(identity(true), true);
}
