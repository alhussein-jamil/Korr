//! Diagnostics JSON. Key order is fixed: code, line, col, message.

#[derive(Clone, Debug)]
pub struct Diag {
    pub code: &'static str,
    pub line: u32,
    pub col: u32,
    pub message: String,
}

pub fn to_json(errors: &[Diag]) -> String {
    let mut out = String::from("{\"errors\":[");
    for (i, e) in errors.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"code\":\"");
        out.push_str(e.code);
        out.push_str("\",\"line\":");
        out.push_str(&e.line.to_string());
        out.push_str(",\"col\":");
        out.push_str(&e.col.to_string());
        out.push_str(",\"message\":\"");
        for c in e.message.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                _ => out.push(c),
            }
        }
        out.push_str("\"}");
    }
    out.push_str("]}");
    out
}
