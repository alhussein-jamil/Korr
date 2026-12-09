//! Resource checks before recursive Rust token-group parsing.
use super::{ImportDiagnostic, Result};

// Strings, raw strings, character literals, lifetimes, and nested comments are
// distinguished so ordinary data cannot consume the syntax nesting budget.
pub(super) fn check_nesting(source: &str) -> Result<()> {
    let bytes = source.as_bytes();
    let mut at = 0;
    let mut depth = 0usize;
    while at < bytes.len() {
        if bytes[at..].starts_with(b"//") {
            at += 2;
            while at < bytes.len() && bytes[at] != b'\n' {
                at += 1;
            }
            continue;
        }
        if bytes[at..].starts_with(b"/*") {
            at += 2;
            let mut comments = 1usize;
            while at < bytes.len() && comments > 0 {
                if bytes[at..].starts_with(b"/*") {
                    comments += 1;
                    at += 2;
                } else if bytes[at..].starts_with(b"*/") {
                    comments -= 1;
                    at += 2;
                } else {
                    at += 1;
                }
            }
            continue;
        }
        if bytes[at] == b'r' {
            let hashes = at + 1;
            let mut quote = hashes;
            while quote < bytes.len() && bytes[quote] == b'#' {
                quote += 1;
            }
            if quote < bytes.len() && bytes[quote] == b'"' {
                at = quote + 1;
                while at < bytes.len() {
                    if bytes[at] == b'"' && bytes[at + 1..].starts_with(&bytes[hashes..quote]) {
                        at += 1 + quote - hashes;
                        break;
                    }
                    at += 1;
                }
                continue;
            }
        }
        if bytes[at] == b'"' {
            at += 1;
            while at < bytes.len() {
                if bytes[at] == b'\\' {
                    at = (at + 2).min(bytes.len());
                } else if bytes[at] == b'"' {
                    at += 1;
                    break;
                } else {
                    at += 1;
                }
            }
            continue;
        }
        if bytes[at] == b'\'' {
            let mut close = at + 1;
            if close < bytes.len() && bytes[close] == b'\\' {
                close += 1;
                if close < bytes.len() && bytes[close] == b'u' {
                    close += 1;
                    if close < bytes.len() && bytes[close] == b'{' {
                        while close < bytes.len() && bytes[close] != b'}' {
                            close += 1;
                        }
                        close = (close + 1).min(bytes.len());
                    }
                } else if close < bytes.len() && bytes[close] == b'x' {
                    close = (close + 3).min(bytes.len());
                } else {
                    close = (close + 1).min(bytes.len());
                }
            } else if let Some(ch) = source.get(close..).and_then(|text| text.chars().next()) {
                close += ch.len_utf8();
            }
            if close < bytes.len() && bytes[close] == b'\'' {
                at = close + 1;
                continue;
            }
        }
        match bytes[at] {
            b'(' | b'[' | b'{' => {
                depth += 1;
                if depth > 64 {
                    let prefix = &source[..at];
                    return Err(ImportDiagnostic {
                        line: prefix.bytes().filter(|byte| *byte == b'\n').count() + 1,
                        col: prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1,
                        code: "E_IMPORT",
                        message: "Rust delimiter nesting exceeds import limit".into(),
                    });
                }
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        at += 1;
    }
    Ok(())
}
