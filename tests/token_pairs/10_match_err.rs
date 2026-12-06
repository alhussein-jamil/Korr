fn sign(n: i32) -> Result<i32, String> {
    match n {
        0 => Err("zero".into()),
        _ => Ok(n),
    }
}
