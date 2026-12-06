fn parse_byte(n: &i32) -> Result<i32, String> {
    if *n < 0 {
        return Err("neg".into());
    }
    if *n > 255 {
        return Err("big".into());
    }
    Ok(*n)
}
