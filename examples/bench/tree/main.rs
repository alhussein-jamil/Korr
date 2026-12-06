fn insert(vals: &mut Vec<i32>, left: &mut Vec<i32>, right: &mut Vec<i32>, node: i32, val: i32) -> i32 {
    if node < 0 {
        vals.push(val); left.push(-1); right.push(-1);
        return vals.len() as i32 - 1;
    }
    if val < vals[node as usize] {
        let child = left[node as usize];
        left[node as usize] = insert(vals, left, right, child, val);
    } else {
        let child = right[node as usize];
        right[node as usize] = insert(vals, left, right, child, val);
    }
    node
}
fn walk(vals: &[i32], left: &[i32], right: &[i32], node: i32) -> String {
    if node < 0 { return String::new(); }
    let a = walk(vals, left, right, left[node as usize]);
    let b = walk(vals, left, right, right[node as usize]);
    let mut out = a;
    if !out.is_empty() { out.push(' '); }
    out.push_str(&vals[node as usize].to_string());
    if !b.is_empty() { out.push(' '); out.push_str(&b); }
    out
}
fn main() {
    let mut vals = Vec::new();
    let mut left = Vec::new();
    let mut right = Vec::new();
    let root = insert(&mut vals, &mut left, &mut right, -1, 2);
    insert(&mut vals, &mut left, &mut right, root, 1);
    insert(&mut vals, &mut left, &mut right, root, 3);
    println!("{}", walk(&vals, &left, &right, root));
}
