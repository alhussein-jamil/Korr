//! Lexer. Indent and dedent are tokens. Newlines inside `()` or `{}` are whitespace.

use crate::ast::Span;
use crate::diag::Diag;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    AtTest,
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
    LBracket,
    RBracket,
    Question,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    EqEq,
    NotEq,
    LtEq,
    GtEq,
    AndAnd,
    OrOr,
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
    KwElse,
    KwWhile,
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
}

#[derive(Clone, Debug)]
pub struct Tok {
    pub kind: Kind,
    pub line: u32,
    pub col: u32,
    pub start: u32,
    pub width: u32,
}

struct Logical {
    indent: usize,
    line: u32,
    toks: Vec<Tok>,
}

pub fn lex(src: &str) -> Result<Vec<Tok>, Diag> {
    let b = src.as_bytes();
    let mut i = 0usize;
    let mut line = 1u32;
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
            if i < b.len() && b[i] == b'\t' {
                return Err(Diag {
                    code: "E_PARSE",
                    line,
                    col,
                    message: "tabs are not allowed".into(),
                });
            }
            if i >= b.len() {
                break;
            }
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
            scan_line(b, &mut i, &mut line, &mut col, &mut depth, cur.as_mut().unwrap())?;
            if depth == 0 {
                logicals.push(cur.take().unwrap());
            }
        } else {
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
            scan_line(b, &mut i, &mut line, &mut col, &mut depth, cur.as_mut().unwrap())?;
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
        });
    }
    if let Some(last) = cur {
        logicals.push(last);
    }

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
                start: 0,
                width: 0,
            });
        } else {
            while ind < *stack.last().unwrap() {
                stack.pop();
                out.push(Tok {
                    kind: Kind::Dedent,
                    line: logical.line,
                    col: (ind as u32) + 1,
                    start: 0,
                    width: 0,
                });
            }
            if ind != *stack.last().unwrap() {
                return Err(Diag {
                    code: "E_PARSE",
                    line: logical.line,
                    col: (ind as u32) + 1,
                    message: "inconsistent indent".into(),
                });
            }
        }
        let end_col = logical
            .toks
            .last()
            .map(|t| t.col + t.width)
            .unwrap_or(1);
        let end_line = logical.toks.last().map(|t| t.line).unwrap_or(logical.line);
        out.extend(logical.toks);
        out.push(Tok {
            kind: Kind::Newline,
            line: end_line,
            col: end_col,
            start: 0,
            width: 0,
        });
    }
    while stack.len() > 1 {
        stack.pop();
        let line = out.last().map(|t| t.line).unwrap_or(1);
        out.push(Tok {
            kind: Kind::Dedent,
            line,
            col: 1,
            start: 0,
            width: 0,
        });
    }
    let line = out.last().map(|t| t.line).unwrap_or(1);
    out.push(Tok {
        kind: Kind::Eof,
        line,
        col: 1,
        start: 0,
        width: 0,
    });
    Ok(out)
}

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

fn lex_one(
    b: &[u8],
    i: &mut usize,
    line: &mut u32,
    col: &mut u32,
    depth: &mut i32,
) -> Result<Tok, Diag> {
    let start_col = *col;
    let start = *i as u32;
    let c = b[*i];
    if c == b'"' {
        *i += 1;
        *col += 1;
        let mut s = String::new();
        while *i < b.len() && b[*i] != b'"' && b[*i] != b'\n' {
            if b[*i] == b'\\' {
                *i += 1;
                *col += 1;
                if *i >= b.len() {
                    break;
                }
                let e = match b[*i] {
                    b'n' => '\n',
                    b'"' => '"',
                    b'\\' => '\\',
                    other => other as char,
                };
                s.push(e);
                *i += 1;
                *col += 1;
            } else {
                s.push(b[*i] as char);
                *i += 1;
                *col += 1;
            }
        }
        if *i >= b.len() || b[*i] != b'"' {
            return Err(Diag {
                code: "E_PARSE",
                line: *line,
                col: start_col,
                message: "unterminated string".into(),
            });
        }
        *i += 1;
        *col += 1;
        return Ok(Tok {
            kind: Kind::Str(s),
            line: *line,
            col: start_col,
            start,
            width: 0,
        });
    }
    if c.is_ascii_digit() {
        let begin = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
            *col += 1;
        }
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
            })?;
            return Ok(Tok {
                kind: Kind::Float(v),
                line: *line,
                col: start_col,
                start,
                width: 0,
            });
        }
        let text = std::str::from_utf8(&b[begin..*i]).unwrap();
        let v: i64 = text.parse().map_err(|_| Diag {
            code: "E_PARSE",
            line: *line,
            col: start_col,
            message: "bad integer".into(),
        })?;
        return Ok(Tok {
            kind: Kind::Int(v),
            line: *line,
            col: start_col,
            start,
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
        if name != "test" {
            return Err(Diag {
                code: "E_PARSE",
                line: *line,
                col: start_col,
                message: "expected @test".into(),
            });
        }
        return Ok(Tok {
            kind: Kind::AtTest,
            line: *line,
            col: start_col,
            start,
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
            start,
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
                Kind::DotDot
            } else {
                Kind::Dot
            }
        }
        b'[' => Kind::LBracket,
        b']' => Kind::RBracket,
        b'?' => Kind::Question,
        b'+' => Kind::Plus,
        b'-' => Kind::Minus,
        b'*' => Kind::Star,
        b'/' => Kind::Slash,
        b'%' => Kind::Percent,
        b';' => Kind::Semi,
        b'&' => {
            if *i < b.len() && b[*i] == b'&' {
                *i += 1;
                *col += 1;
                Kind::AndAnd
            } else {
                return Err(Diag {
                    code: "E_PARSE",
                    line: *line,
                    col: start_col,
                    message: "unexpected &".into(),
                });
            }
        }
        b'|' => {
            if *i < b.len() && b[*i] == b'|' {
                *i += 1;
                *col += 1;
                Kind::OrOr
            } else {
                return Err(Diag {
                    code: "E_PARSE",
                    line: *line,
                    col: start_col,
                    message: "unexpected |".into(),
                });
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
            } else {
                Kind::Lt
            }
        }
        b'>' => {
            if *i < b.len() && b[*i] == b'=' {
                *i += 1;
                *col += 1;
                Kind::GtEq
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
            return Err(Diag {
                code: "E_PARSE",
                line: *line,
                col: start_col,
                message: format!("unexpected character {}", c as char),
            });
        }
    };
    Ok(Tok {
        kind,
        line: *line,
        col: start_col,
        start,
        width: 0,
    })
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn keyword(name: &str) -> Option<Kind> {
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
        "else" => Kind::KwElse,
        "while" => Kind::KwWhile,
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
        _ => return None,
    })
}

pub fn span_of(t: &Tok) -> Span {
    Span {
        line: t.line,
        col: t.col,
        start: t.start,
    }
}
