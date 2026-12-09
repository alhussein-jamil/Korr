//! Lexer. Indent and dedent are tokens. Newlines inside `()` or `{}` are whitespace.

use crate::ast::Span;
use crate::diag::Diag;

// ============================================================================
//  TOKENS — every atom the parser can chew on, layout tokens included
// ============================================================================

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Ident(String),
    Int(i64),
    /// Magnitude 2^63. Valid only as the operand of unary `-`, where it is `i64::MIN`.
    IntMin,
    Float(f64),
    Str(String),
    /// String with interpolation holes. Hole text is raw source, not yet parsed.
    Template(Vec<TplPart>),
    AtTest,
    AtRepr,
    AtParallel,
    // Layout tokens synthesized from indentation changes — Python-style, no tabs allowed.
    Indent,
    Dedent,
    Newline,
    Eof,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Lt,
    Gt,
    Comma,
    Colon,
    Semi,
    Dot,
    DotDot,
    DotDotEq,
    LBracket,
    RBracket,
    Question,
    QuestionQuestion,
    Plus,
    PlusEq,
    Minus,
    MinusEq,
    Star,
    StarEq,
    Slash,
    SlashEq,
    Percent,
    PercentEq,
    Eq,
    EqEq,
    NotEq,
    LtEq,
    GtEq,
    Shl,
    Shr,
    Caret,
    AndAnd,
    OrOr,
    Pipe,
    PipeGt,
    Bang,
    FatArrow,
    ColonColon,
    KwFn,
    KwStruct,
    KwEnum,
    KwImpl,
    KwExtern,
    KwMod,
    KwUse,
    KwLet,
    KwMut,
    KwIf,
    KwElif,
    KwElse,
    KwWhile,
    KwLoop,
    KwFor,
    KwIn,
    KwBreak,
    KwContinue,
    KwMatch,
    KwReturn,
    KwAs,
    KwTrue,
    KwFalse,
    KwSelf,
    KwMove,
    KwPub,
    KwConst,
    KwDefer,
    KwTrait,
    KwUnsafe,
    KwSelect,
    KwDyn,
    KwStatic,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TplPart {
    Lit(String),
    Hole(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Tok {
    pub kind: Kind,
    pub line: u32,
    pub col: u32,
    pub width: u32,
}

// One indentation-bearing logical line. Physical lines inside `()`, `{}`, or `[]`
// get folded into the same `Logical` before we emit Indent/Dedent/Newline.
struct Logical {
    indent: usize,
    line: u32,
    toks: Vec<Tok>,
}

// ============================================================================
//  DRIVER & LAYOUT PASS — physical lines -> logical lines -> Indent/Dedent
// ============================================================================

pub(crate) fn lex(src: &str) -> Result<Vec<Tok>, Diag> {
    let normalized;
    let src = if src.contains('\r') {
        normalized = src.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        src
    };
    let b = src.as_bytes();
    let mut i = 0usize;
    let mut line = 1u32;
    // Bracket nesting depth: while > 0, newlines and leading spaces are just air.
    let mut depth = 0i32;
    let mut logicals: Vec<Logical> = Vec::new();
    let mut cur: Option<Logical> = None;

    while i < b.len() {
        if depth == 0 {
            let phys = line;
            let mut col = 1u32;
            let mut spaces = 0usize;
            while i < b.len() && b[i] == b' ' {
                spaces += 1;
                i += 1;
                col += 1;
            }
            // Hard stance on tabs: life is too short for mixed-width indentation bugs.
            if i < b.len() && b[i] == b'\t' {
                return Err(Diag {
                    code: "E_PARSE",
                    line,
                    col,
                    message: "tabs are not allowed".into(),
                    fix: None,
                    file: String::new(),
                });
            }
            if i >= b.len() {
                break;
            }
            // Blank lines and comment-only lines don't participate in indentation diffs.
            if b[i] == b'\n' {
                i += 1;
                line += 1;
                continue;
            }
            if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                if i < b.len() {
                    i += 1;
                    line += 1;
                }
                continue;
            }
            cur = Some(Logical {
                indent: spaces,
                line: phys,
                toks: Vec::new(),
            });
            scan_line(
                b,
                &mut i,
                &mut line,
                &mut col,
                &mut depth,
                cur.as_mut().unwrap(),
            )?;
            if depth == 0 {
                logicals.push(cur.take().unwrap());
            }
        } else {
            // Inside `()`, `{}`, or `[]`: keep feeding tokens into the active logical line.
            let mut col = 1u32;
            while i < b.len() && b[i] == b' ' {
                i += 1;
                col += 1;
            }
            if i < b.len() && b[i] == b'\n' {
                i += 1;
                line += 1;
                continue;
            }
            scan_line(
                b,
                &mut i,
                &mut line,
                &mut col,
                &mut depth,
                cur.as_mut().unwrap(),
            )?;
            if depth == 0 {
                logicals.push(cur.take().unwrap());
            }
        }
    }
    if depth != 0 {
        return Err(Diag {
            code: "E_PARSE",
            line,
            col: 1,
            message: "unclosed delimiter".into(),
            fix: None,
            file: String::new(),
        });
    }
    if let Some(last) = cur {
        logicals.push(last);
    }

    // Walk logical lines and turn indentation deltas into explicit Indent/Dedent tokens.
    let mut out = Vec::new();
    let mut stack = vec![0usize];
    for logical in logicals {
        let ind = logical.indent;
        if ind > *stack.last().unwrap() {
            stack.push(ind);
            out.push(Tok {
                kind: Kind::Indent,
                line: logical.line,
                col: (ind as u32) + 1,
                width: 0,
            });
        } else {
            while ind < *stack.last().unwrap() {
                stack.pop();
                out.push(Tok {
                    kind: Kind::Dedent,
                    line: logical.line,
                    col: (ind as u32) + 1,
                    width: 0,
                });
            }
            if ind != *stack.last().unwrap() {
                return Err(Diag {
                    code: "E_PARSE",
                    line: logical.line,
                    col: (ind as u32) + 1,
                    message: "inconsistent indent".into(),
                    fix: None,
                    file: String::new(),
                });
            }
        }
        let end_col = logical.toks.last().map(|t| t.col + t.width).unwrap_or(1);
        let end_line = logical.toks.last().map(|t| t.line).unwrap_or(logical.line);
        out.extend(logical.toks);
        out.push(Tok {
            kind: Kind::Newline,
            line: end_line,
            col: end_col,
            width: 0,
        });
    }
    // Flush any open blocks at EOF so the parser doesn't have to guess.
    while stack.len() > 1 {
        stack.pop();
        let line = out.last().map(|t| t.line).unwrap_or(1);
        out.push(Tok {
            kind: Kind::Dedent,
            line,
            col: 1,
            width: 0,
        });
    }
    let line = out.last().map(|t| t.line).unwrap_or(1);
    out.push(Tok {
        kind: Kind::Eof,
        line,
        col: 1,
        width: 0,
    });
    Ok(out)
}

// ============================================================================
//  TOKEN SCANNING — single-line loop and per-token dispatch
// ============================================================================

fn scan_line(
    b: &[u8],
    i: &mut usize,
    line: &mut u32,
    col: &mut u32,
    depth: &mut i32,
    cur: &mut Logical,
) -> Result<(), Diag> {
    while *i < b.len() && b[*i] != b'\n' {
        if b[*i] == b' ' {
            *i += 1;
            *col += 1;
            continue;
        }
        if b[*i] == b'/' && *i + 1 < b.len() && b[*i + 1] == b'/' {
            while *i < b.len() && b[*i] != b'\n' {
                *i += 1;
            }
            break;
        }
        let before = *col;
        let mut tok = lex_one(b, i, line, col, depth)?;
        tok.width = col.saturating_sub(before);
        cur.toks.push(tok);
    }
    if *i < b.len() && b[*i] == b'\n' {
        *i += 1;
        *line += 1;
        *col = 1;
    }
    Ok(())
}

// Longest-match muncher for a single non-whitespace token.
// Updates `depth` on `(`, `)`, `{`, `}`, `[`, `]` so the outer loop knows
// whether newlines are significant.
fn lex_one(
    b: &[u8],
    i: &mut usize,
    line: &mut u32,
    col: &mut u32,
    depth: &mut i32,
) -> Result<Tok, Diag> {
    let start_col = *col;
    let c = b[*i];
    if c == b'r' && *i + 1 < b.len() && b[*i + 1] == b'"' {
        return lex_raw_string(b, i, line, col, start_col);
    }
    if c == b'"' {
        let multiline = *i + 2 < b.len() && b[*i + 1] == b'"' && b[*i + 2] == b'"';
        return lex_string(b, i, line, col, start_col, multiline);
    }
    if c.is_ascii_digit() {
        let begin = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
            *col += 1;
        }
        // Only treat `.` as a decimal point if a digit follows — otherwise `1..10`
        // or `1.abs()` would get eaten as a broken float.
        if *i < b.len() && b[*i] == b'.' && *i + 1 < b.len() && b[*i + 1].is_ascii_digit() {
            *i += 1;
            *col += 1;
            while *i < b.len() && b[*i].is_ascii_digit() {
                *i += 1;
                *col += 1;
            }
            let text = std::str::from_utf8(&b[begin..*i]).unwrap();
            let v: f64 = text.parse().map_err(|_| Diag {
                code: "E_PARSE",
                line: *line,
                col: start_col,
                message: "bad float".into(),
                fix: None,
                file: String::new(),
            })?;
            return Ok(Tok {
                kind: Kind::Float(v),
                line: *line,
                col: start_col,
                width: 0,
            });
        }
        let text = std::str::from_utf8(&b[begin..*i]).unwrap();
        // Classic two's-complement corner case: `9223372036854775808` overflows `i64`,
        // so stash it as `IntMin` and let the parser bless `-IntMin` into `i64::MIN`.
        if text == "9223372036854775808" {
            return Ok(Tok {
                kind: Kind::IntMin,
                line: *line,
                col: start_col,
                width: 0,
            });
        }
        let v: i64 = text.parse().map_err(|_| Diag {
            code: "E_PARSE",
            line: *line,
            col: start_col,
            message: "bad integer".into(),
            fix: None,
            file: String::new(),
        })?;
        return Ok(Tok {
            kind: Kind::Int(v),
            line: *line,
            col: start_col,
            width: 0,
        });
    }
    if c == b'@' {
        *i += 1;
        *col += 1;
        let begin = *i;
        while *i < b.len() && (b[*i].is_ascii_alphanumeric() || b[*i] == b'_') {
            *i += 1;
            *col += 1;
        }
        let name = std::str::from_utf8(&b[begin..*i]).unwrap();
        let kind = match name {
            "test" => Kind::AtTest,
            "repr" => Kind::AtRepr,
            "parallel" => Kind::AtParallel,
            _ => {
                return Err(Diag {
                    code: "E_PARSE",
                    line: *line,
                    col: start_col,
                    message: "expected @test, @repr, or @parallel".into(),
                    fix: None,
                    file: String::new(),
                });
            }
        };
        return Ok(Tok {
            kind,
            line: *line,
            col: start_col,
            width: 0,
        });
    }
    if is_ident_start(c) {
        let begin = *i;
        *i += 1;
        *col += 1;
        while *i < b.len() && (b[*i].is_ascii_alphanumeric() || b[*i] == b'_') {
            *i += 1;
            *col += 1;
        }
        let name = std::str::from_utf8(&b[begin..*i]).unwrap().to_string();
        let kind = keyword(&name).unwrap_or(Kind::Ident(name));
        return Ok(Tok {
            kind,
            line: *line,
            col: start_col,
            width: 0,
        });
    }
    *i += 1;
    *col += 1;
    let kind = match c {
        b'(' => {
            *depth += 1;
            Kind::LParen
        }
        b')' => {
            *depth -= 1;
            Kind::RParen
        }
        b'{' => {
            *depth += 1;
            Kind::LBrace
        }
        b'}' => {
            *depth -= 1;
            Kind::RBrace
        }
        b',' => Kind::Comma,
        b'.' => {
            if *i < b.len() && b[*i] == b'.' {
                *i += 1;
                *col += 1;
                if *i < b.len() && b[*i] == b'=' {
                    *i += 1;
                    *col += 1;
                    Kind::DotDotEq
                } else {
                    Kind::DotDot
                }
            } else {
                Kind::Dot
            }
        }
        b'[' => {
            *depth += 1;
            Kind::LBracket
        }
        b']' => {
            *depth -= 1;
            Kind::RBracket
        }
        b'?' => {
            if *i < b.len() && b[*i] == b'?' {
                *i += 1;
                *col += 1;
                Kind::QuestionQuestion
            } else {
                Kind::Question
            }
        }
        b'+' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::PlusEq
            } else {
                Kind::Plus
            }
        }
        b'-' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::MinusEq
            } else {
                Kind::Minus
            }
        }
        b'*' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::StarEq
            } else {
                Kind::Star
            }
        }
        b'/' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::SlashEq
            } else {
                Kind::Slash
            }
        }
        b'%' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::PercentEq
            } else {
                Kind::Percent
            }
        }
        b';' => Kind::Semi,
        b'&' => {
            if *i < b.len() && b[*i] == b'&' {
                *i += 1;
                *col += 1;
                Kind::AndAnd
            } else {
                // Rust muscle memory strikes again — nudge the user gently.
                return Err(Diag {
                    code: "E_PARSE",
                    line: *line,
                    col: start_col,
                    message: "unexpected & (Korr uses r/w/own in signatures and plain names at call sites)".into(),
                    fix: Some("remove &".into()),
                    file: String::new(),
                });
            }
        }
        b'|' => {
            if *i < b.len() && b[*i] == b'|' {
                *i += 1;
                *col += 1;
                Kind::OrOr
            } else if *i < b.len() && b[*i] == b'>' {
                *i += 1;
                *col += 1;
                Kind::PipeGt
            } else {
                Kind::Pipe
            }
        }
        b'=' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::EqEq
            } else if *i < b.len() && b[*i] == b'>' {
                *i += 1;
                *col += 1;
                Kind::FatArrow
            } else {
                Kind::Eq
            }
        }
        b'^' => Kind::Caret,
        b'!' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::NotEq
            } else {
                Kind::Bang
            }
        }
        b'<' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::LtEq
            } else if *i < b.len() && b[*i] == b'<' {
                *i += 1;
                *col += 1;
                Kind::Shl
            } else {
                Kind::Lt
            }
        }
        b'>' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::GtEq
            } else if *i < b.len() && b[*i] == b'>' {
                *i += 1;
                *col += 1;
                Kind::Shr
            } else {
                Kind::Gt
            }
        }
        b':' => {
            if *i < b.len() && b[*i] == b':' {
                *i += 1;
                *col += 1;
                Kind::ColonColon
            } else {
                Kind::Colon
            }
        }
        _ => {
            let char_at_start = std::str::from_utf8(&b[*i - 1..])
                .ok()
                .and_then(|text| text.chars().next());
            if let Some(ch) = char_at_start {
                if !ch.is_ascii() {
                    *i = *i - 1 + ch.len_utf8();
                }
            }
            return Err(Diag {
                code: "E_PARSE",
                line: *line,
                col: start_col,
                message: format!(
                    "unexpected character {}",
                    char_at_start.unwrap_or(c as char)
                ),
                fix: None,
                file: String::new(),
            });
        }
    };
    Ok(Tok {
        kind,
        line: *line,
        col: start_col,
        width: 0,
    })
}

// ============================================================================
//  STRINGS & INTERPOLATION — literal strings, `{{`/`}}` escapes, and `{expr}`
// ============================================================================

// Tracks an open `{...}` interpolation hole inside a string literal.
// If the string ends before the hole closes, we rewind to `resume_i` and
// treat the `{` as a plain character (or fail cleanly on the real string end).
struct Hole {
    text: String,
    depth: u32,
    in_str: bool,
    resume_i: usize,
    resume_line: u32,
    resume_col: u32,
}

fn lex_raw_string(
    b: &[u8],
    i: &mut usize,
    line: &mut u32,
    col: &mut u32,
    start_col: u32,
) -> Result<Tok, Diag> {
    *i += 2;
    *col += 2;
    let mut buf = String::new();
    while *i < b.len() && b[*i] != b'\n' && b[*i] != b'"' {
        let Ok(rest) = std::str::from_utf8(&b[*i..]) else {
            return Err(Diag {
                code: "E_PARSE",
                line: *line,
                col: *col,
                message: "bad utf-8".into(),
                fix: None,
                file: String::new(),
            });
        };
        let Some(ch) = rest.chars().next() else {
            break;
        };
        buf.push(ch);
        *i += ch.len_utf8();
        *col += 1;
    }
    if *i >= b.len() || b[*i] != b'"' {
        return Err(Diag {
            code: "E_PARSE",
            line: *line,
            col: start_col,
            message: "unterminated string".into(),
            fix: None,
            file: String::new(),
        });
    }
    *i += 1;
    *col += 1;
    Ok(Tok {
        kind: Kind::Str(buf),
        line: *line,
        col: start_col,
        width: 0,
    })
}

fn lex_string(
    b: &[u8],
    i: &mut usize,
    line: &mut u32,
    col: &mut u32,
    start_col: u32,
    multiline: bool,
) -> Result<Tok, Diag> {
    let start_line = *line;
    if multiline {
        *i += 3;
        *col += 3;
        if *i + 1 < b.len() && b[*i] == b'\r' && b[*i + 1] == b'\n' {
            *i += 2;
            *line += 1;
            *col = 1;
        } else if *i < b.len() && b[*i] == b'\n' {
            *i += 1;
            *line += 1;
            *col = 1;
        }
    } else {
        *i += 1;
        *col += 1;
    }
    let mut parts: Vec<TplPart> = Vec::new();
    let mut buf = String::new();
    let mut hole: Option<Hole> = None;
    loop {
        if *i >= b.len() || (!multiline && b[*i] == b'\n') {
            if let Some(h) = hole.take() {
                buf.push('{');
                *i = h.resume_i;
                *line = h.resume_line;
                *col = h.resume_col;
                continue;
            }
            return Err(Diag {
                code: "E_PARSE",
                line: start_line,
                col: start_col,
                message: "unterminated string".into(),
                fix: None,
                file: String::new(),
            });
        }
        let at_close = *i + 2 < b.len() && b[*i] == b'"' && b[*i + 1] == b'"' && b[*i + 2] == b'"';
        if hole.is_none() {
            let close = if multiline { at_close } else { b[*i] == b'"' };
            if close {
                break;
            }
        } else if multiline && !hole.as_ref().unwrap().in_str && at_close {
            let h = hole.take().unwrap();
            buf.push('{');
            *i = h.resume_i;
            *line = h.resume_line;
            *col = h.resume_col;
            continue;
        }
        if multiline && b[*i] == b'\n' {
            if let Some(h) = hole.as_mut() {
                h.text.push('\n');
            } else {
                buf.push('\n');
            }
            *i += 1;
            *line += 1;
            *col = 1;
            continue;
        }
        if b[*i] == b'\\' {
            let esc_col = *col;
            *i += 1;
            *col += 1;
            if *i >= b.len() || (!multiline && b[*i] == b'\n') {
                if let Some(h) = hole.take() {
                    buf.push('{');
                    *i = h.resume_i;
                    *line = h.resume_line;
                    *col = h.resume_col;
                    continue;
                }
                return Err(Diag {
                    code: "E_PARSE",
                    line: start_line,
                    col: start_col,
                    message: "unterminated string".into(),
                    fix: None,
                    file: String::new(),
                });
            }
            let e = match b[*i] {
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'"' => '"',
                b'\\' => '\\',
                _ => {
                    return Err(Diag {
                        code: "E_PARSE",
                        line: *line,
                        col: esc_col,
                        message: "bad escape".into(),
                        fix: None,
                        file: String::new(),
                    });
                }
            };
            if let Some(h) = hole.as_mut() {
                h.text.push(e);
            } else {
                buf.push(e);
            }
            *i += 1;
            *col += 1;
            continue;
        }
        let rest = match std::str::from_utf8(&b[*i..]) {
            Ok(text) => text,
            Err(_) => {
                return Err(Diag {
                    code: "E_PARSE",
                    line: *line,
                    col: *col,
                    message: "bad utf-8".into(),
                    fix: None,
                    file: String::new(),
                });
            }
        };
        let Some(ch) = rest.chars().next() else {
            break;
        };
        if hole.is_some() {
            let closed = {
                let h = hole.as_mut().unwrap();
                if ch == '"' {
                    h.in_str = !h.in_str;
                    h.text.push(ch);
                    false
                } else if h.in_str {
                    h.text.push(ch);
                    false
                } else if ch == '{' {
                    h.depth += 1;
                    h.text.push(ch);
                    false
                } else if ch == '}' {
                    h.depth -= 1;
                    if h.depth == 0 {
                        true
                    } else {
                        h.text.push(ch);
                        false
                    }
                } else {
                    h.text.push(ch);
                    false
                }
            };
            if closed {
                let src = hole.take().unwrap().text;
                parts.push(TplPart::Hole(src));
            }
            *i += ch.len_utf8();
            *col += 1;
            continue;
        }
        // Escaped braces `{{` and `}}` flatten to a single literal brace.
        if ch == '{' && *i + 1 < b.len() && b[*i + 1] == b'{' {
            buf.push('{');
            *i += 2;
            *col += 2;
            continue;
        }
        if ch == '}' && *i + 1 < b.len() && b[*i + 1] == b'}' {
            buf.push('}');
            *i += 2;
            *col += 2;
            continue;
        }
        if ch == '{' {
            if !buf.is_empty() {
                parts.push(TplPart::Lit(std::mem::take(&mut buf)));
            }
            hole = Some(Hole {
                text: String::new(),
                depth: 1,
                in_str: false,
                resume_i: *i + 1,
                resume_line: *line,
                resume_col: *col + 1,
            });
            *i += 1;
            *col += 1;
            continue;
        }
        buf.push(ch);
        *i += ch.len_utf8();
        *col += 1;
    }
    let delim_len = if multiline { 3 } else { 1 };
    *i += delim_len;
    *col += delim_len as u32;
    if !buf.is_empty() {
        parts.push(TplPart::Lit(buf));
    }
    // Only emit `Template` if we actually saw a `{hole}`; plain strings stay `Str`.
    let kind = if parts.iter().any(|p| matches!(p, TplPart::Hole(_))) {
        Kind::Template(parts)
    } else {
        let s = parts
            .into_iter()
            .map(|p| match p {
                TplPart::Lit(s) => s,
                TplPart::Hole(_) => String::new(),
            })
            .collect::<String>();
        Kind::Str(s)
    };
    Ok(Tok {
        kind,
        line: start_line,
        col: start_col,
        width: 0,
    })
}

// ============================================================================
//  KEYWORDS & SPANS — identifier classification and token-to-span conversion
// ============================================================================

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

pub(crate) fn keyword(name: &str) -> Option<Kind> {
    Some(match name {
        "fn" => Kind::KwFn,
        "struct" => Kind::KwStruct,
        "enum" => Kind::KwEnum,
        "impl" => Kind::KwImpl,
        "extern" => Kind::KwExtern,
        "mod" => Kind::KwMod,
        "use" => Kind::KwUse,
        "let" => Kind::KwLet,
        "mut" => Kind::KwMut,
        "if" => Kind::KwIf,
        "elif" => Kind::KwElif,
        "else" => Kind::KwElse,
        "while" => Kind::KwWhile,
        "loop" => Kind::KwLoop,
        "for" => Kind::KwFor,
        "in" => Kind::KwIn,
        "break" => Kind::KwBreak,
        "continue" => Kind::KwContinue,
        "match" => Kind::KwMatch,
        "return" => Kind::KwReturn,
        "as" => Kind::KwAs,
        "true" => Kind::KwTrue,
        "false" => Kind::KwFalse,
        "self" => Kind::KwSelf,
        "move" => Kind::KwMove,
        "pub" => Kind::KwPub,
        "const" => Kind::KwConst,
        "defer" => Kind::KwDefer,
        "trait" => Kind::KwTrait,
        "unsafe" => Kind::KwUnsafe,
        "select" => Kind::KwSelect,
        "dyn" => Kind::KwDyn,
        "static" => Kind::KwStatic,
        _ => return None,
    })
}

pub(crate) fn span_of(t: &Tok) -> Span {
    Span {
        line: t.line,
        col: t.col,
    }
}
