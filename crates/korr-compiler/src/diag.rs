//! Diagnostics JSON. Key order is fixed: code, line, col, message[, fix].

// ============================================================================
//  DIAGNOSTIC RECORD — one compiler gripe with a source pin
// ============================================================================

#[derive(Clone, Debug)]
pub(crate) struct Diag {
    pub code: &'static str,
    pub line: u32,
    pub col: u32,
    pub message: String,
    // Optional machine-applicable or human-readable hint; omitted from JSON if None.
    pub fix: Option<String>,
    /// Empty for the entry file. Otherwise the module stem the diagnostic belongs to.
    pub file: String,
}

// ============================================================================
//  GENERATED RUST SOURCE MAPPING — walking back from rustc errors to Korr
// ============================================================================

// `emit` stamps `// korr:<line>:<col>` breadcrumbs into the generated Rust.
// When rustc complains about line N, walk backwards to the nearest breadcrumb
// so we can blame the right Korr line instead of an opaque generated offset.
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

// ============================================================================
//  JSON SERIALIZATION — hand-rolled to keep deps at zero
// ============================================================================

// Yes, we could pull in serde_json, or we can write 25 lines and keep compile
// times snappy. Key order is load-bearing for snapshot tests — don't shuffle.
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

// Diagnostic text may contain arbitrary user source, including control characters.
fn push_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c <= '\u{001f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn diagnostic_json_escapes_all_json_control_characters() {
        let text = "\"\\\n\r\t\u{0000}\u{0008}\u{001f}é";
        let diag = super::Diag {
            code: "E_TYPE",
            line: 1,
            col: 1,
            message: text.into(),
            fix: Some(text.into()),
            file: String::new(),
        };
        let escaped = "\\\"\\\\\\n\\r\\t\\u0000\\u0008\\u001fé";
        assert_eq!(
            super::to_json(&[diag]),
            format!("{{\"errors\":[{{\"code\":\"E_TYPE\",\"line\":1,\"col\":1,\"message\":\"{escaped}\",\"fix\":\"{escaped}\"}}]}}")
        );
    }
}
