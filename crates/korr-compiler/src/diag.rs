//! Diagnostics JSON. Key order is fixed: code, line, col, message[, fix].

#[derive(Clone, Debug)]
pub(crate) struct Diag {
    pub code: &'static str,
    pub line: u32,
    pub col: u32,
    pub message: String,
    pub fix: Option<String>,
    /// Empty for the entry file. Otherwise the module stem the diagnostic belongs to.
    pub file: String,
}

pub fn span_before(rs: &str, line: u32) -> Option<(u32, u32)> {
    let lines: Vec<&str> = rs.lines().collect();
    let start = (line as usize).min(lines.len());
    for raw in lines[..start].iter().rev() {
        let text = raw.trim();
        if let Some(rest) = text.strip_prefix("// korr:") {
            let mut parts = rest.split(':');
            let l = parts.next()?.parse().ok()?;
            let c = parts.next()?.parse().ok()?;
            return Some((l, c));
        }
    }
    None
}

pub(crate) fn to_json(errors: &[Diag]) -> String {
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
        push_escaped(&mut out, &e.message);
        out.push('"');
        if let Some(fix) = &e.fix {
            out.push_str(",\"fix\":\"");
            push_escaped(&mut out, fix);
            out.push('"');
        }
        out.push('}');
    }
    out.push_str("]}");
    out
}

fn push_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
}
