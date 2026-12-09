fn parse(valid: bool) -> Result<i32, String> {
    if valid {
        return Ok(7);
    }
    Err("invalid".to_string())
}

fn add(valid: bool) -> Result<i32, String> {
    let number = parse(valid)?;
    Ok(number + 1)
}

fn main() {
    assert_eq!(add(true), Ok(8));
    assert_eq!(add(false), Err("invalid".to_string()));
    println!("result propagation preserved");
}
