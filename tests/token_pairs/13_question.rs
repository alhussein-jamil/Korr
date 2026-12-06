fn nest(n: &i32) -> Result<i32, String> {
    let v = parse_byte(n)?;
    Ok(v + 1)
}
