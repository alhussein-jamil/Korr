fn main() {
    let mut keys: Vec<String> = Vec::new();
    let mut vals: Vec<i32> = Vec::new();
    let mut put = |keys: &mut Vec<String>, vals: &mut Vec<i32>, key: &str, val: i32| {
        if let Some(at) = keys.iter().position(|k| k == key) { keys.remove(at); vals.remove(at); }
        keys.push(key.to_string());
        vals.push(val);
        if keys.len() > 2 { keys.remove(0); vals.remove(0); }
    };
    let mut get = |keys: &mut Vec<String>, vals: &mut Vec<i32>, key: &str| -> i32 {
        let Some(at) = keys.iter().position(|k| k == key) else { return 0 };
        let (k, v) = (keys.remove(at), vals.remove(at));
        keys.push(k); vals.push(v); 1
    };
    put(&mut keys, &mut vals, "a", 1);
    put(&mut keys, &mut vals, "b", 2);
    let hit = get(&mut keys, &mut vals, "a");
    put(&mut keys, &mut vals, "c", 3);
    let miss = get(&mut keys, &mut vals, "b");
    println!("{hit} {miss}");
}
