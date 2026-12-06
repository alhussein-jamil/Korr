fn main() {
    let limit = 20i32;
    let mut mark = vec![0; limit as usize];
    let mut p = 2;
    while p * p < limit {
        if mark[p as usize] == 0 {
            let mut j = p * p;
            while j < limit { mark[j as usize] = 1; j += p; }
        }
        p += 1;
    }
    let mut out = String::new();
    for k in 2..limit {
        if mark[k as usize] == 0 {
            if !out.is_empty() { out.push(' '); }
            out.push_str(&k.to_string());
        }
    }
    println!("{out}");
}
