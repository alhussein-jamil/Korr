//! Recursive descent parser for the offside dialect.

use crate::ast::*;
use crate::diag::Diag;
use crate::lex::{lex, span_of, Kind, Tok, TplPart};

// ============================================================================
//  PARSER STATE & ENTRY POINT — cursor, nesting guard, and lex handoff
// ============================================================================

// Hard ceiling on recursive nesting so pathological `((((...` input fails
// gracefully instead of blowing the Rust call stack.
const MAX_NEST: u32 = 64;
// Iterative operator/postfix parsing can still construct a recursively visited
// AST. Bound its depth before checker traversal and recursive destruction.
const MAX_EXPR_DEPTH: u16 = 256;

// Single-pass parser state. Errors are sticky: once `errors` is non-empty, most
// parse routines bail out with dummy AST nodes instead of cascading garbage.
struct P {
    toks: Vec<Tok>,
    i: usize,
    ids: u32,
    errors: Vec<Diag>,
    nest: u32,
    expr_depths: Vec<u16>,
    /// One `>` left over after a `>>` token closed an inner type argument list.
    pending_gt: bool,
}

pub(crate) struct Parsed {
    pub program: Program,
    pub errors: Vec<Diag>,
}

pub(crate) fn parse(src: &str) -> Parsed {
    let toks = match lex(src) {
        Ok(t) => t,
        Err(e) => {
            return Parsed {
                program: Program { items: vec![] },
                errors: vec![e],
            };
        }
    };
    let mut p = P {
        toks,
        i: 0,
        ids: 1,
        errors: vec![],
        nest: 0,
        expr_depths: vec![0],
        pending_gt: false,
    };
    let items = p.parse_items();
    Parsed {
        program: Program { items },
        errors: p.errors,
    }
}

// ============================================================================
//  TOKEN STREAM & ERROR RECOVERY — peeking, bumping, and >> splitting
// ============================================================================

impl P {
    // Clamps to the final token (always `Eof`) so callers never have to check bounds.
    fn cur(&self) -> &Tok {
        &self.toks[self.i.min(self.toks.len() - 1)]
    }

    fn kind(&self) -> Kind {
        if self.pending_gt {
            return Kind::Gt;
        }
        self.cur().kind.clone()
    }

    fn next_kind(&self) -> Kind {
        self.toks
            .get(self.i + 1)
            .map(|t| t.kind.clone())
            .unwrap_or(Kind::Eof)
    }

    fn bump(&mut self) -> Tok {
        // Consume the synthetic `>` left behind by `split_shr` before advancing `self.i`.
        if self.pending_gt {
            self.pending_gt = false;
            let t = self.cur();
            return Tok {
                kind: Kind::Gt,
                line: t.line,
                col: t.col,
                width: 0,
            };
        }
        let t = self.toks[self.i.min(self.toks.len() - 1)].clone();
        if self.i + 1 < self.toks.len() {
            self.i += 1;
        }
        t
    }

    // Nested generics like `Vec<Option<i32>>` lex as `Shr` (`>>`). Eat the whole
    // `Shr` token and leave one virtual `>` queued for the outer type list.
    fn split_shr(&mut self) {
        if self.i + 1 < self.toks.len() {
            self.i += 1;
        }
        self.pending_gt = true;
    }

    // First-error-wins: later noise from half-parsed constructs gets suppressed.
    fn err_here(&mut self, message: &str) {
        if self.errors.is_empty() {
            let t = self.cur();
            self.errors.push(Diag {
                code: "E_PARSE",
                line: t.line,
                col: t.col,
                message: message.into(),
                fix: None,
                file: String::new(),
            });
        }
    }

    fn push_nest(&mut self) -> bool {
        if !self.errors.is_empty() {
            return false;
        }
        if self.nest >= MAX_NEST {
            self.err_here("nesting too deep");
            return false;
        }
        self.nest += 1;
        true
    }

    fn pop_nest(&mut self) {
        self.nest = self.nest.saturating_sub(1);
    }

    fn dummy_type(&self) -> Type {
        let span = self.span();
        Type {
            span,
            kind: TypeKind::Path(Path { span, segs: vec![] }, vec![]),
        }
    }

    fn span(&self) -> Span {
        span_of(self.cur())
    }

    fn expr(&mut self, span: Span, mut kind: ExprKind) -> Expr {
        let depth_of = |expr: &Expr| self.expr_depths.get(expr.id as usize).copied().unwrap_or(0);
        let children = match &kind {
            ExprKind::Unary { expr, .. }
            | ExprKind::Try(expr)
            | ExprKind::Field { expr, .. }
            | ExprKind::Cast { expr, .. }
            | ExprKind::Closure { body: expr, .. }
            | ExprKind::Let { expr, .. } => depth_of(expr),
            ExprKind::Binary { left, right, .. }
            | ExprKind::Coalesce { left, right }
            | ExprKind::Index {
                expr: left,
                index: right,
            }
            | ExprKind::Range {
                start: left,
                end: right,
                ..
            }
            | ExprKind::Repeat {
                value: left,
                count: right,
            } => depth_of(left).max(depth_of(right)),
            ExprKind::Call { callee, args, .. } => args
                .iter()
                .map(depth_of)
                .max()
                .unwrap_or(0)
                .max(depth_of(callee)),
            ExprKind::Tuple(items) | ExprKind::List(items) => {
                items.iter().map(depth_of).max().unwrap_or(0)
            }
            ExprKind::Map(items) => items
                .iter()
                .map(|(key, value)| depth_of(key).max(depth_of(value)))
                .max()
                .unwrap_or(0),
            ExprKind::Struct { fields, base, .. } => fields
                .iter()
                .map(|(_, expr)| depth_of(expr))
                .chain(base.iter().map(|expr| depth_of(expr)))
                .max()
                .unwrap_or(0),
            ExprKind::Match { expr, arms } => arms
                .iter()
                .map(|arm| depth_of(&arm.expr).max(arm.guard.as_ref().map(depth_of).unwrap_or(0)))
                .max()
                .unwrap_or(0)
                .max(depth_of(expr)),
            ExprKind::ListComp {
                expr, iter, cond, ..
            } => depth_of(expr)
                .max(depth_of(iter))
                .max(cond.as_ref().map(|expr| depth_of(expr)).unwrap_or(0)),
            ExprKind::Interp(parts) => parts
                .iter()
                .filter_map(|part| match part {
                    InterpPart::Hole(expr) => Some(depth_of(expr)),
                    _ => None,
                })
                .max()
                .unwrap_or(0),
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bool(_)
            | ExprKind::Path(_)
            | ExprKind::If(_) => 0,
        };
        let mut depth = children + 1;
        if depth > MAX_EXPR_DEPTH {
            self.err_here("expression too deep");
            kind = ExprKind::Int(0);
            depth = 1;
        }
        let id = self.ids;
        self.ids += 1;
        self.expr_depths.resize(self.ids as usize, 0);
        self.expr_depths[id as usize] = depth;
        Expr { id, span, kind }
    }

    // ========================================================================
    //  TOP-LEVEL ITEMS — modules, imports, constants, and attribute soup
    // ========================================================================

    fn parse_items(&mut self) -> Vec<Item> {
        if !self.push_nest() {
            return Vec::new();
        }
        let mut items = Vec::new();
        while !matches!(self.kind(), Kind::Eof | Kind::Dedent) {
            if self.errors.is_empty() {
                items.push(self.parse_item());
            } else {
                break;
            }
        }
        self.pop_nest();
        items
    }

    fn parse_item(&mut self) -> Item {
        // Attributes (`@test`, `@repr(C)`) and `pub` can appear in either order
        // before the item keyword, so we check for attributes both before and after `pub`.
        let mut test = false;
        let mut repr_c = false;
        if matches!(self.kind(), Kind::AtTest) {
            test = true;
            self.bump();
            if matches!(self.kind(), Kind::Newline) {
                self.bump();
            }
        } else if matches!(self.kind(), Kind::AtRepr) {
            repr_c = self.parse_repr_c();
        }
        let is_pub = if matches!(self.kind(), Kind::KwPub) {
            self.bump();
            true
        } else {
            false
        };
        if !test && !repr_c && matches!(self.kind(), Kind::AtTest) {
            test = true;
            self.bump();
            if matches!(self.kind(), Kind::Newline) {
                self.bump();
            }
        } else if !test && !repr_c && matches!(self.kind(), Kind::AtRepr) {
            repr_c = self.parse_repr_c();
        }
        if matches!(self.kind(), Kind::AtParallel) {
            self.err_here("@parallel is only allowed on a for loop");
        }
        match self.kind() {
            Kind::KwFn => {
                self.reject_repr_c(repr_c);
                Item::Fn(self.parse_fn(is_pub, test, true, false))
            }
            Kind::KwStruct => {
                self.reject_test(test);
                Item::Struct(self.parse_struct(is_pub, repr_c))
            }
            Kind::KwEnum => {
                self.reject_test(test);
                self.reject_repr_c(repr_c);
                Item::Enum(self.parse_enum(is_pub))
            }
            Kind::KwTrait => {
                self.reject_test(test);
                self.reject_repr_c(repr_c);
                Item::Trait(self.parse_trait(is_pub))
            }
            Kind::KwConst => {
                self.reject_test(test);
                self.reject_repr_c(repr_c);
                Item::Const(self.parse_const_item(is_pub))
            }
            Kind::KwStatic => {
                self.reject_test(test);
                self.reject_repr_c(repr_c);
                Item::Static(self.parse_static_item(is_pub))
            }
            Kind::KwImpl => {
                self.reject_test(test);
                self.reject_repr_c(repr_c);
                self.reject_pub(is_pub);
                Item::Impl(self.parse_impl())
            }
            Kind::KwExtern => {
                self.reject_test(test);
                self.reject_repr_c(repr_c);
                self.reject_pub(is_pub);
                Item::Extern(self.parse_extern())
            }
            Kind::KwMod => {
                self.reject_test(test);
                self.reject_repr_c(repr_c);
                Item::Mod(self.parse_mod(is_pub))
            }
            Kind::KwUse => {
                self.reject_test(test);
                self.reject_repr_c(repr_c);
                self.reject_pub(is_pub);
                Item::Use(self.parse_use())
            }
            Kind::Ident(s) if s == "def" || s == "function" => {
                self.err_fix("Korr uses `fn` to declare functions", "replace with `fn`");
                self.bump();
                Item::Use(UseItem {
                    path: Path {
                        span: self.span(),
                        segs: vec![],
                    },
                })
            }
            Kind::Ident(s) if s == "class" => {
                self.err_fix(
                    "Korr uses `struct` instead of `class`",
                    "replace with `struct`",
                );
                self.bump();
                Item::Use(UseItem {
                    path: Path {
                        span: self.span(),
                        segs: vec![],
                    },
                })
            }
            Kind::Ident(s) if s == "var" => {
                self.err_fix(
                    "Korr uses `let` or `static` for bindings",
                    "replace with `let` inside functions or `const`/`static` at top level",
                );
                self.bump();
                Item::Use(UseItem {
                    path: Path {
                        span: self.span(),
                        segs: vec![],
                    },
                })
            }
            _ => {
                self.err_here("expected item");
                self.bump();
                Item::Use(UseItem {
                    path: Path {
                        span: self.span(),
                        segs: vec![],
                    },
                })
            }
        }
    }

    fn parse_repr_c(&mut self) -> bool {
        self.bump();
        if matches!(self.kind(), Kind::LParen) {
            self.bump();
        } else {
            self.err_here("expected (C)");
        }
        match self.kind() {
            Kind::Ident(s) if s == "C" => {
                self.bump();
            }
            _ => self.err_here("expected C in @repr(C)"),
        }
        if matches!(self.kind(), Kind::RParen) {
            self.bump();
        } else {
            self.err_here("expected )");
        }
        if matches!(self.kind(), Kind::Newline) {
            self.bump();
        }
        true
    }

    fn reject_test(&mut self, test: bool) {
        if test {
            self.err_here("expected function after @test");
        }
    }

    fn reject_repr_c(&mut self, repr_c: bool) {
        if repr_c {
            self.err_here("expected struct after @repr(C)");
        }
    }

    fn reject_pub(&mut self, is_pub: bool) {
        if is_pub {
            self.err_here("pub is only allowed on fn, struct, enum, trait, const, static, or mod");
        }
    }

    fn parse_const_parts(&mut self) -> (String, Span, Option<Type>, Expr) {
        self.bump();
        let name_span = self.span();
        let name = self.expect_ident("expected constant name");
        let ty = if matches!(self.kind(), Kind::Eq) {
            None
        } else {
            Some(self.parse_type())
        };
        if matches!(self.kind(), Kind::Eq) {
            self.bump();
        } else {
            self.err_here("expected =");
        }
        let expr = self.parse_expr();
        // Block-shaped expressions (`if`, `match`) already ate their trailing Dedent/Newline.
        if !matches!(expr.kind, ExprKind::If(_) | ExprKind::Match { .. }) {
            self.expect_nl();
        }
        (name, name_span, ty, expr)
    }

    fn parse_const_item(&mut self, is_pub: bool) -> ConstItem {
        let span = self.span();
        let (name, name_span, ty, expr) = self.parse_const_parts();
        ConstItem {
            is_pub,
            name,
            ty,
            expr,
            span,
            name_span,
        }
    }

    fn parse_static_item(&mut self, is_pub: bool) -> StaticItem {
        let span = self.span();
        let (name, name_span, ty, expr) = self.parse_const_parts();
        StaticItem {
            is_pub,
            name,
            ty,
            expr,
            span,
            name_span,
        }
    }

    // ========================================================================
    //  FUNCTIONS, PARAMS & GENERICS — signatures, modes, and bounds
    // ========================================================================

    fn parse_fn(
        &mut self,
        is_pub: bool,
        test: bool,
        require_body: bool,
        extern_item: bool,
    ) -> FnItem {
        let span = self.span();
        self.bump();
        let name_span = self.span();
        let mut name = match self.kind() {
            Kind::Ident(n) => {
                let n = n.clone();
                self.bump();
                n
            }
            _ => {
                self.err_here("expected name");
                String::new()
            }
        };
        // `extern "Rust"` blocks can bind qualified paths like `std::env::var` directly.
        if extern_item {
            while self.errors.is_empty() && matches!(self.kind(), Kind::ColonColon) {
                self.bump();
                name.push_str("::");
                name.push_str(&self.expect_ident("expected name"));
            }
        }
        let (generics, generic_bounds) = self.parse_generics_bounded();
        if !matches!(self.kind(), Kind::LParen) {
            self.err_here("expected (");
        } else {
            self.bump();
        }
        let mut params = Vec::new();
        if !matches!(self.kind(), Kind::RParen) {
            params.push(self.parse_param());
            while matches!(self.kind(), Kind::Comma) {
                self.bump();
                if matches!(self.kind(), Kind::RParen) {
                    break;
                }
                params.push(self.parse_param());
            }
        }
        if matches!(self.kind(), Kind::RParen) {
            self.bump();
        } else {
            self.err_here("expected )");
        }
        // Friendly nudge for Rust muscle memory (`fn foo() -> i32`).
        if matches!(self.kind(), Kind::Minus)
            && self
                .toks
                .get(self.i + 1)
                .is_some_and(|t| matches!(t.kind, Kind::Gt))
        {
            self.err_fix("Korr omits -> before return type", "omit ->");
            self.bump();
            self.bump();
        }
        let ret = if self.type_start() {
            Some(self.parse_type())
        } else {
            None
        };
        let body = if matches!(self.kind(), Kind::Newline) {
            self.bump();
            if matches!(self.kind(), Kind::Indent) {
                Some(self.parse_block())
            } else if require_body {
                self.err_here("expected indented body");
                None
            } else {
                None
            }
        } else if matches!(self.kind(), Kind::LBrace) {
            self.err_fix(
                "Korr uses 2-space indentation, not braces",
                "use 2-space indent, no braces",
            );
            None
        } else if require_body {
            self.err_here("expected indented body");
            None
        } else {
            None
        };
        FnItem {
            is_pub,
            test,
            name,
            generics,
            generic_bounds,
            params,
            ret,
            body,
            span,
            name_span,
        }
    }

    fn parse_param(&mut self) -> Param {
        if matches!(self.kind(), Kind::KwSelf) {
            let span = self.span();
            self.bump();
            let mode = self.parse_mode();
            return Param {
                name: "self".into(),
                mode,
                ty: None,
                default: None,
                is_self: true,
                span,
            };
        }
        let span = self.span();
        let name = self.expect_ident("expected parameter name");
        // By-value ownership is the default, matching Rust. Loans stay explicit.
        let mode = self.parse_mode();
        let ty = if self.type_start() {
            Some(self.parse_type())
        } else {
            self.err_here("expected type");
            None
        };
        let default = if matches!(self.kind(), Kind::Eq) {
            self.bump();
            Some(self.parse_expr())
        } else {
            None
        };
        Param {
            name,
            mode,
            ty,
            default,
            is_self: false,
            span,
        }
    }

    fn parse_mode(&mut self) -> Mode {
        match self.kind() {
            Kind::Ident(s) => {
                if let Some(m) = Mode::parse(&s) {
                    self.bump();
                    m
                } else {
                    Mode::Own
                }
            }
            _ => Mode::Own,
        }
    }

    fn parse_generics_bounded(&mut self) -> (Vec<String>, Vec<(String, Vec<String>)>) {
        let mut g = Vec::new();
        let mut bounds = Vec::new();
        if !matches!(self.kind(), Kind::Lt) {
            return (g, bounds);
        }
        self.bump();
        if let Kind::Ident(n) = self.kind() {
            self.bump();
            let bs = self.parse_bound_list();
            if !bs.is_empty() {
                bounds.push((n.clone(), bs));
            }
            g.push(n);
            while matches!(self.kind(), Kind::Comma) {
                self.bump();
                let name = self.expect_ident("expected type parameter");
                let bs = self.parse_bound_list();
                if !bs.is_empty() {
                    bounds.push((name.clone(), bs));
                }
                g.push(name);
            }
        }
        if matches!(self.kind(), Kind::Gt) {
            self.bump();
        } else {
            self.err_here("expected >");
        }
        (g, bounds)
    }

    fn parse_bound_list(&mut self) -> Vec<String> {
        let mut bs = Vec::new();
        if !matches!(self.kind(), Kind::Colon) {
            return bs;
        }
        self.bump();
        bs.push(self.expect_ident("expected trait bound"));
        while matches!(self.kind(), Kind::Plus) {
            self.bump();
            bs.push(self.expect_ident("expected trait bound"));
        }
        bs
    }

    fn parse_generics(&mut self) -> Vec<String> {
        let mut g = Vec::new();
        if !matches!(self.kind(), Kind::Lt) {
            return g;
        }
        self.bump();
        if let Kind::Ident(n) = self.kind() {
            g.push(n);
            self.bump();
        }
        while matches!(self.kind(), Kind::Comma) {
            self.bump();
            g.push(self.expect_ident("expected type parameter"));
        }
        if matches!(self.kind(), Kind::Gt) {
            self.bump();
        } else {
            self.err_here("expected >");
        }
        g
    }

    // ========================================================================
    //  TYPES & PATHS — arrays, unions, fn types, and turbofish lookahead
    // ========================================================================

    fn type_start(&self) -> bool {
        matches!(
            self.kind(),
            Kind::Ident(_) | Kind::KwFn | Kind::KwDyn | Kind::Star | Kind::LParen | Kind::LBracket
        )
    }

    // `T!E` binds looser than primary types, so `(A | B)!E` and `[T; 4]!E` work naturally.
    fn parse_type(&mut self) -> Type {
        let primary = self.parse_primary_type();
        if matches!(self.kind(), Kind::Bang) {
            self.bump();
            let err = self.parse_primary_type();
            Type {
                span: primary.span,
                kind: TypeKind::Bang(Box::new(primary), Box::new(err)),
            }
        } else {
            primary
        }
    }

    fn parse_primary_type(&mut self) -> Type {
        if !self.errors.is_empty() {
            return self.dummy_type();
        }
        if matches!(self.kind(), Kind::KwFn) {
            return self.parse_fn_type();
        }
        if matches!(self.kind(), Kind::KwDyn) {
            let span = self.span();
            self.bump();
            let name = self.expect_ident("expected trait name after dyn");
            return Type {
                span,
                kind: TypeKind::Dyn(name),
            };
        }
        if matches!(self.kind(), Kind::Star) {
            if !self.push_nest() {
                return self.dummy_type();
            }
            let span = self.span();
            self.bump();
            let mutable = if matches!(self.kind(), Kind::KwMut) {
                self.bump();
                true
            } else if matches!(self.kind(), Kind::KwConst) {
                self.bump();
                false
            } else {
                self.err_here("expected const or mut after *");
                false
            };
            let inner = self.parse_primary_type();
            self.pop_nest();
            return Type {
                span,
                kind: TypeKind::Ptr {
                    mutable,
                    inner: Box::new(inner),
                },
            };
        }
        if matches!(self.kind(), Kind::LBracket) {
            if !self.push_nest() {
                return self.dummy_type();
            }
            let span = self.span();
            self.bump();
            let elem = self.parse_type();
            if matches!(self.kind(), Kind::Semi) {
                self.bump();
            } else {
                self.err_here("expected ;");
            }
            let len = match self.kind() {
                Kind::Int(n) => {
                    self.bump();
                    if n < 0 {
                        self.err_here("array length must be non-negative");
                        0
                    } else {
                        n as usize
                    }
                }
                _ => {
                    self.err_here("expected integer array length");
                    0
                }
            };
            if matches!(self.kind(), Kind::RBracket) {
                self.bump();
            } else {
                self.err_here("expected ]");
            }
            self.pop_nest();
            return Type {
                span,
                kind: TypeKind::Array(Box::new(elem), len),
            };
        }
        if matches!(self.kind(), Kind::LParen) {
            if !self.push_nest() {
                return self.dummy_type();
            }
            let span = self.span();
            self.bump();
            let mut xs = vec![self.parse_type()];
            // `(A | B | C)` is an anonymous union; `(A, B)` is a tuple; `(A)` unwraps.
            if matches!(self.kind(), Kind::Pipe) {
                while matches!(self.kind(), Kind::Pipe) && self.errors.is_empty() {
                    self.bump();
                    xs.push(self.parse_type());
                }
                if matches!(self.kind(), Kind::RParen) {
                    self.bump();
                } else {
                    self.err_here("expected )");
                }
                self.pop_nest();
                return Type {
                    span,
                    kind: TypeKind::Union(xs),
                };
            }
            while matches!(self.kind(), Kind::Comma) && self.errors.is_empty() {
                self.bump();
                if matches!(self.kind(), Kind::RParen) {
                    break;
                }
                xs.push(self.parse_type());
            }
            if matches!(self.kind(), Kind::RParen) {
                self.bump();
            } else {
                self.err_here("expected )");
            }
            self.pop_nest();
            if xs.len() == 1 {
                return xs.remove(0);
            }
            return Type {
                span,
                kind: TypeKind::Tuple(xs),
            };
        }
        let mut path = self.parse_path(true);
        let span = path.span;
        let args = path
            .segs
            .last_mut()
            .map(|s| std::mem::take(&mut s.tys))
            .unwrap_or_default();
        Type {
            span,
            kind: TypeKind::Path(path, args),
        }
    }

    fn parse_fn_type(&mut self) -> Type {
        let span = self.span();
        self.bump();
        if !matches!(self.kind(), Kind::LParen) {
            self.err_here("expected (");
            return self.dummy_type();
        }
        if !self.push_nest() {
            return self.dummy_type();
        }
        self.bump();
        let mut params = Vec::new();
        if !matches!(self.kind(), Kind::RParen) && self.errors.is_empty() {
            params.push(self.parse_type());
            while matches!(self.kind(), Kind::Comma) && self.errors.is_empty() {
                self.bump();
                if matches!(self.kind(), Kind::RParen) {
                    break;
                }
                params.push(self.parse_type());
            }
        }
        if matches!(self.kind(), Kind::RParen) {
            self.bump();
        } else {
            self.err_here("expected )");
        }
        self.pop_nest();
        let ret = self.parse_type();
        Type {
            span,
            kind: TypeKind::Fn {
                params,
                ret: Box::new(ret),
            },
        }
    }

    fn parse_path(&mut self, in_type: bool) -> Path {
        let span = self.span();
        let mut segs = vec![self.parse_seg(in_type)];
        while matches!(self.kind(), Kind::ColonColon) {
            self.bump();
            if matches!(self.kind(), Kind::Lt) && segs.last().is_some_and(|s| s.tys.is_empty()) {
                let tys = self.parse_type_args();
                if let Some(last) = segs.last_mut() {
                    last.tys = tys;
                }
                continue;
            }
            segs.push(self.parse_seg(in_type));
        }
        Path { span, segs }
    }

    fn parse_seg(&mut self, in_type: bool) -> Seg {
        let span = self.span();
        let name = self.expect_ident("expected name");
        let tys = if !matches!(self.kind(), Kind::Lt) {
            vec![]
        } else if in_type {
            self.parse_type_args()
        } else {
            self.maybe_expr_args()
        };
        Seg { name, tys, span }
    }

    // Speculative parse for `foo<T>(...)` / `Foo<T> { ... }` in expression position.
    // Without `::`, `(`, or `{` after `>`, `<` was actually a less-than comparison, so rewind!
    fn maybe_expr_args(&mut self) -> Vec<Type> {
        let save = self.i;
        let nerr = self.errors.len();
        let tys = self.parse_type_args();
        let keep = self.errors.len() == nerr
            && matches!(self.kind(), Kind::ColonColon | Kind::LParen | Kind::LBrace);
        if keep {
            tys
        } else {
            self.i = save;
            self.errors.truncate(nerr);
            vec![]
        }
    }

    fn parse_type_args(&mut self) -> Vec<Type> {
        self.bump();
        if !self.push_nest() {
            return Vec::new();
        }
        let mut tys = vec![self.parse_type()];
        while matches!(self.kind(), Kind::Comma) && self.errors.is_empty() {
            self.bump();
            tys.push(self.parse_type());
        }
        if matches!(self.kind(), Kind::Gt) {
            self.bump();
        } else if matches!(self.kind(), Kind::Shr) {
            self.split_shr();
        } else {
            self.err_here("expected >");
        }
        self.pop_nest();
        tys
    }

    // ========================================================================
    //  NOMINAL TYPES, TRAITS & EXTERN — structs, enums, impls, and FFI blocks
    // ========================================================================

    fn parse_struct(&mut self, is_pub: bool, repr_c: bool) -> StructItem {
        let span = self.span();
        self.bump();
        let name_span = self.span();
        let name = self.expect_ident("expected name");
        let generics = self.parse_generics();
        self.expect_nl();
        self.expect_indent();
        let mut fields = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            let fspan = self.span();
            let fname = self.expect_ident("expected field");
            let ty = self.parse_type();
            self.expect_nl();
            fields.push(Field {
                name: fname,
                ty,
                span: fspan,
            });
        }
        self.expect_dedent();
        StructItem {
            is_pub,
            repr_c,
            name,
            generics,
            fields,
            span,
            name_span,
        }
    }

    fn parse_enum(&mut self, is_pub: bool) -> EnumItem {
        let span = self.span();
        self.bump();
        let name_span = self.span();
        let name = self.expect_ident("expected name");
        let generics = self.parse_generics();
        self.expect_nl();
        self.expect_indent();
        let mut variants = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            let vspan = self.span();
            let vname = self.expect_ident("expected variant");
            let mut fields = Vec::new();
            if matches!(self.kind(), Kind::LParen) {
                self.bump();
                if !matches!(self.kind(), Kind::RParen) {
                    fields.push(self.parse_type());
                    while matches!(self.kind(), Kind::Comma) {
                        self.bump();
                        if matches!(self.kind(), Kind::RParen) {
                            break;
                        }
                        fields.push(self.parse_type());
                    }
                }
                if matches!(self.kind(), Kind::RParen) {
                    self.bump();
                } else {
                    self.err_here("expected )");
                }
            }
            self.expect_nl();
            variants.push(Variant {
                name: vname,
                fields,
                span: vspan,
            });
        }
        self.expect_dedent();
        EnumItem {
            is_pub,
            name,
            generics,
            variants,
            span,
            name_span,
        }
    }

    fn parse_trait(&mut self, is_pub: bool) -> TraitItem {
        let span = self.span();
        self.bump();
        let name_span = self.span();
        let name = self.expect_ident("expected trait name");
        self.expect_nl();
        self.expect_indent();
        let mut fns = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            if matches!(self.kind(), Kind::KwFn) {
                let f = self.parse_fn(false, false, false, false);
                if f.body.is_some() {
                    self.err_here("trait methods cannot have a body");
                }
                fns.push(f);
            } else {
                self.expect_fn_or_hint();
                break;
            }
        }
        self.expect_dedent();
        TraitItem {
            is_pub,
            name,
            fns,
            span,
            name_span,
        }
    }

    fn parse_impl(&mut self) -> ImplItem {
        self.bump();
        let first = self.parse_type();
        let (trait_name, ty) = if matches!(self.kind(), Kind::KwFor) {
            let tname = match &first.kind {
                TypeKind::Path(p, args) if args.is_empty() && p.segs.len() == 1 => {
                    p.segs[0].name.clone()
                }
                _ => {
                    self.err_here("expected trait name");
                    String::new()
                }
            };
            self.bump();
            (Some(tname), self.parse_type())
        } else {
            (None, first)
        };
        self.expect_nl();
        self.expect_indent();
        let mut fns = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            let is_pub = if matches!(self.kind(), Kind::KwPub) {
                self.bump();
                true
            } else {
                false
            };
            if matches!(self.kind(), Kind::KwFn) {
                fns.push(self.parse_fn(is_pub, false, true, false));
            } else {
                self.expect_fn_or_hint();
                break;
            }
        }
        self.expect_dedent();
        ImplItem {
            trait_name,
            ty,
            fns,
        }
    }

    fn parse_extern(&mut self) -> ExternItem {
        self.bump();
        let mut abi = match self.kind() {
            Kind::Str(s) => {
                let s = s.clone();
                self.bump();
                s
            }
            _ => {
                self.err_here("expected abi string");
                "C".into()
            }
        };
        // `Rust\n{prefix}` stashes an optional crate prefix; `C` stays `C`.
        if abi == "Rust" {
            if let Kind::Str(prefix) = self.kind() {
                let prefix = prefix.clone();
                self.bump();
                if !prefix.is_empty() {
                    abi = format!("Rust\n{prefix}");
                }
            }
        }
        self.expect_nl();
        self.expect_indent();
        let mut fns = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            if matches!(self.kind(), Kind::KwFn) {
                fns.push(self.parse_fn(false, false, false, true));
            } else {
                self.expect_fn_or_hint();
                break;
            }
        }
        self.expect_dedent();
        ExternItem { abi, fns }
    }

    fn parse_mod(&mut self, is_pub: bool) -> ModItem {
        let span = self.span();
        self.bump();
        let name_span = self.span();
        let name = self.expect_ident("expected module name");
        let items = if matches!(self.kind(), Kind::Newline) {
            self.bump();
            if matches!(self.kind(), Kind::Indent) {
                self.bump();
                let items = self.parse_items();
                self.expect_dedent();
                Some(items)
            } else {
                None
            }
        } else {
            None
        };
        ModItem {
            is_pub,
            name,
            items,
            span,
            name_span,
            origin: String::new(),
        }
    }

    fn parse_use(&mut self) -> UseItem {
        self.bump();
        let path = self.parse_path(false);
        self.expect_nl();
        UseItem { path }
    }

    // ========================================================================
    //  STATEMENTS & CONTROL FLOW — offside blocks, bindings, loops, and select
    // ========================================================================

    fn parse_block(&mut self) -> Block {
        if !self.push_nest() {
            return Block { stmts: vec![] };
        }
        self.expect_indent();
        let mut stmts = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            stmts.push(self.parse_stmt());
        }
        self.expect_dedent();
        self.pop_nest();
        Block { stmts }
    }

    fn parse_stmt(&mut self) -> Stmt {
        let span = self.span();
        match self.kind() {
            Kind::KwLet => self.parse_let(span),
            Kind::KwConst => {
                let (name, name_span, ty, expr) = self.parse_const_parts();
                Stmt {
                    span,
                    kind: StmtKind::Const {
                        name,
                        ty,
                        expr,
                        name_span,
                    },
                }
            }
            Kind::KwDefer => {
                self.bump();
                let expr = self.parse_expr();
                if !matches!(expr.kind, ExprKind::If(_) | ExprKind::Match { .. }) {
                    self.expect_nl();
                }
                Stmt {
                    span,
                    kind: StmtKind::Defer(expr),
                }
            }
            Kind::KwReturn => {
                self.bump();
                let expr = self.parse_expr();
                if !matches!(expr.kind, ExprKind::If(_) | ExprKind::Match { .. }) {
                    self.expect_nl();
                }
                Stmt {
                    span,
                    kind: StmtKind::Return(expr),
                }
            }
            Kind::KwWhile => self.parse_while(span),
            Kind::KwSelect => self.parse_select(span),
            Kind::KwLoop => {
                self.bump();
                self.expect_nl();
                let body = self.parse_block();
                Stmt {
                    span,
                    kind: StmtKind::Loop { body },
                }
            }
            Kind::KwUnsafe => {
                self.bump();
                self.expect_nl();
                let body = self.parse_block();
                Stmt {
                    span,
                    kind: StmtKind::Unsafe { body },
                }
            }
            Kind::KwFor => self.parse_for(span, None),
            Kind::AtParallel => self.parse_parallel_for(span),
            Kind::KwBreak => {
                self.bump();
                self.expect_nl();
                Stmt {
                    span,
                    kind: StmtKind::Break,
                }
            }
            Kind::KwContinue => {
                self.bump();
                self.expect_nl();
                Stmt {
                    span,
                    kind: StmtKind::Continue,
                }
            }
            Kind::KwIf => self.parse_if(span),
            Kind::KwMatch => {
                let expr = self.parse_match();
                Stmt {
                    span,
                    kind: StmtKind::Expr(expr),
                }
            }
            Kind::Semi => {
                self.bump();
                self.parse_stmt()
            }
            Kind::Ident(s)
                if s == "var" && matches!(self.next_kind(), Kind::Ident(_) | Kind::KwMut) =>
            {
                self.err_fix(
                    "Korr uses `let` or `let mut` instead of `var`",
                    "replace with `let` or `let mut`",
                );
                self.bump();
                Stmt {
                    span,
                    kind: StmtKind::Break,
                }
            }
            Kind::Ident(s)
                if (s == "def" || s == "function")
                    && matches!(self.next_kind(), Kind::Ident(_)) =>
            {
                self.err_fix("Korr uses `fn` to declare functions", "replace with `fn`");
                self.bump();
                Stmt {
                    span,
                    kind: StmtKind::Break,
                }
            }
            Kind::Ident(s) if s == "class" && matches!(self.next_kind(), Kind::Ident(_)) => {
                self.err_fix(
                    "Korr uses `struct` instead of `class`",
                    "replace with `struct`",
                );
                self.bump();
                Stmt {
                    span,
                    kind: StmtKind::Break,
                }
            }
            _ => {
                let expr = self.parse_expr();
                // Only valid lvalues (`x`, `a.b`, `v[i]`) can steal a trailing `=` / `+=` etc.
                if let Some(op) = self.assign_op() {
                    if is_place(&expr) {
                        self.bump();
                        let rhs = self.parse_expr();
                        if !matches!(rhs.kind, ExprKind::If(_) | ExprKind::Match { .. }) {
                            self.expect_nl();
                        }
                        return Stmt {
                            span,
                            kind: StmtKind::Assign {
                                place: expr,
                                op,
                                expr: rhs,
                            },
                        };
                    }
                }
                self.skip_semi();
                if !matches!(expr.kind, ExprKind::If(_) | ExprKind::Match { .. }) {
                    self.expect_nl();
                }
                Stmt {
                    span,
                    kind: StmtKind::Expr(expr),
                }
            }
        }
    }

    fn assign_op(&self) -> Option<AssignOp> {
        match self.kind() {
            Kind::Eq => Some(AssignOp::Eq),
            Kind::PlusEq => Some(AssignOp::Add),
            Kind::MinusEq => Some(AssignOp::Sub),
            Kind::StarEq => Some(AssignOp::Mul),
            Kind::SlashEq => Some(AssignOp::Div),
            Kind::PercentEq => Some(AssignOp::Rem),
            _ => None,
        }
    }

    fn parse_let(&mut self, span: Span) -> Stmt {
        self.bump();
        let mutable = if matches!(self.kind(), Kind::KwMut) {
            self.bump();
            true
        } else {
            false
        };
        let (pat, mode, ty) = if matches!(self.kind(), Kind::LParen)
            || (matches!(self.kind(), Kind::Ident(_))
                && matches!(self.next_kind(), Kind::LBrace | Kind::ColonColon))
        {
            (self.parse_pat(), None, None)
        } else {
            let nspan = self.span();
            let name = self.expect_ident("expected name");
            // Disambiguate `let x r = ...` (explicit mode) from `let x = ...` via 1-token lookahead.
            let mode = if let Kind::Ident(s) = self.kind() {
                if Mode::parse(&s).is_some() && self.lookahead_eq() {
                    let m = Mode::parse(&s).unwrap();
                    self.bump();
                    Some(m)
                } else {
                    None
                }
            } else {
                None
            };
            let ty = if mode.is_none() && !matches!(self.kind(), Kind::Eq) && self.type_start() {
                Some(self.parse_type())
            } else {
                None
            };
            (Pat::Bind(name, nspan), mode, ty)
        };
        if matches!(self.kind(), Kind::Colon) {
            self.err_fix(
                "Korr writes types without ':' (e.g. `let x int = 1`)",
                "remove ':' before the type",
            );
        }
        if !matches!(self.kind(), Kind::Eq) {
            self.err_here("expected =");
        } else {
            self.bump();
        }
        let init = self.parse_expr();
        if !matches!(init.kind, ExprKind::If(_) | ExprKind::Match { .. }) {
            self.expect_nl();
        }
        Stmt {
            span,
            kind: StmtKind::Let {
                mutable,
                pat,
                mode,
                ty,
                init,
            },
        }
    }

    fn lookahead_eq(&self) -> bool {
        self.toks
            .get(self.i + 1)
            .is_some_and(|t| matches!(t.kind, Kind::Eq))
    }

    fn parse_parallel_for(&mut self, span: Span) -> Stmt {
        self.bump();
        let threads = if matches!(self.kind(), Kind::LParen) {
            self.bump();
            let e = self.parse_expr();
            if matches!(self.kind(), Kind::RParen) {
                self.bump();
            } else {
                self.err_here("expected )");
            }
            Some(e)
        } else {
            None
        };
        if matches!(self.kind(), Kind::Newline) {
            self.bump();
        }
        if matches!(self.kind(), Kind::KwFor) {
            let fspan = self.span();
            self.parse_for(fspan, Some(threads))
        } else {
            self.err_here("expected for loop after @parallel");
            Stmt {
                span,
                kind: StmtKind::Break,
            }
        }
    }

    fn parse_for(&mut self, span: Span, parallel: Option<Option<Expr>>) -> Stmt {
        self.bump();
        let pat = self.parse_pat();
        if matches!(self.kind(), Kind::KwIn) {
            self.bump();
        } else {
            self.err_here("expected in");
        }
        let iter = self.parse_expr();
        self.expect_nl();
        let body = self.parse_block();
        // Fast-path `for i in a..b` into a dedicated `For` node; everything else is `ForIn`.
        if let (
            Pat::Bind(name, at),
            ExprKind::Range {
                start,
                end,
                inclusive,
            },
        ) = (&pat, &iter.kind)
        {
            Stmt {
                span,
                kind: StmtKind::For {
                    name: name.clone(),
                    at: *at,
                    start: (**start).clone(),
                    end: (**end).clone(),
                    inclusive: *inclusive,
                    parallel,
                    body,
                },
            }
        } else {
            if parallel.is_some() {
                self.err_here("@parallel requires a range loop (for i in a..b)");
            }
            Stmt {
                span,
                kind: StmtKind::ForIn { pat, iter, body },
            }
        }
    }

    fn parse_cond(&mut self) -> Expr {
        if !matches!(self.kind(), Kind::KwLet) {
            return self.parse_expr();
        }
        let span = self.span();
        self.bump();
        let pat = self.parse_pat();
        if matches!(self.kind(), Kind::Eq) {
            self.bump();
        } else {
            self.err_here("expected =");
        }
        let expr = self.parse_expr();
        self.expr(
            span,
            ExprKind::Let {
                pat: Box::new(pat),
                expr: Box::new(expr),
            },
        )
    }

    fn parse_while(&mut self, span: Span) -> Stmt {
        self.bump();
        let cond = self.parse_cond();
        self.expect_nl();
        let body = self.parse_block();
        Stmt {
            span,
            kind: StmtKind::While { cond, body },
        }
    }

    fn parse_if(&mut self, span: Span) -> Stmt {
        self.bump();
        let cond = self.parse_cond();
        self.expect_nl();
        let then = self.parse_block();
        let els = self.parse_if_else();
        Stmt {
            span,
            kind: StmtKind::If { cond, then, els },
        }
    }

    fn parse_if_else(&mut self) -> Option<Else> {
        if !matches!(self.kind(), Kind::KwElse | Kind::KwElif) || !self.push_nest() {
            return None;
        }
        let result = if matches!(self.kind(), Kind::KwElse) {
            self.bump();
            self.expect_nl();
            if matches!(self.kind(), Kind::KwIf) {
                let s = self.span();
                Some(Else::If(Box::new(self.parse_if(s))))
            } else {
                Some(Else::Block(self.parse_block()))
            }
        } else if matches!(self.kind(), Kind::KwElif) {
            Some(Else::If(Box::new(self.parse_elif())))
        } else {
            None
        };
        self.pop_nest();
        result
    }

    fn parse_elif(&mut self) -> Stmt {
        let span = self.span();
        self.bump();
        let cond = self.parse_cond();
        self.expect_nl();
        let then = self.parse_block();
        let els = self.parse_if_else();
        Stmt {
            span,
            kind: StmtKind::If { cond, then, els },
        }
    }

    // Channel multiplexing: `val = ch.recv() => ...` or `timeout(ms) => ...`.
    fn parse_select(&mut self, span: Span) -> Stmt {
        if !self.push_nest() {
            return Stmt {
                span,
                kind: StmtKind::Select { arms: vec![] },
            };
        }
        self.bump();
        self.expect_nl();
        self.expect_indent();
        let mut arms = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            let aspan = self.span();
            let kind = if matches!(self.kind(), Kind::Ident(s) if s == "timeout")
                && matches!(self.next_kind(), Kind::LParen)
            {
                self.bump();
                self.bump();
                let ms = self.parse_expr();
                if matches!(self.kind(), Kind::RParen) {
                    self.bump();
                } else {
                    self.err_here("expected )");
                }
                SelectArmKind::Timeout(ms)
            } else {
                let at = self.span();
                let ident = self.expect_ident("expected channel binding or timeout");
                if matches!(self.kind(), Kind::Eq) {
                    self.bump();
                } else {
                    self.err_here("expected =");
                }
                let recv_expr = self.parse_expr();
                let channel = match recv_expr.kind {
                    ExprKind::Call { callee, args, .. }
                        if args.is_empty()
                            && matches!(&callee.kind, ExprKind::Field { name, .. } if name == "recv") =>
                    {
                        match callee.kind {
                            ExprKind::Field { expr, .. } => *expr,
                            _ => unreachable!(),
                        }
                    }
                    _ => {
                        self.err_here("expected <channel>.recv()");
                        recv_expr
                    }
                };
                SelectArmKind::Recv { ident, at, channel }
            };
            if matches!(self.kind(), Kind::FatArrow) {
                self.bump();
            } else {
                self.err_here("expected =>");
            }
            let body = self.parse_select_body();
            arms.push(SelectArm {
                span: aspan,
                kind,
                body,
            });
        }
        self.expect_dedent();
        self.pop_nest();
        Stmt {
            span,
            kind: StmtKind::Select { arms },
        }
    }

    fn parse_select_body(&mut self) -> Block {
        if matches!(self.kind(), Kind::Newline) && matches!(self.next_kind(), Kind::Indent) {
            self.bump();
            self.parse_block()
        } else {
            let st = self.parse_stmt();
            Block { stmts: vec![st] }
        }
    }

    // ========================================================================
    //  MATCH & PATTERNS — arms, guards, and variant destructuring
    // ========================================================================

    fn parse_match(&mut self) -> Expr {
        let span = self.span();
        if !self.push_nest() {
            return self.expr(span, ExprKind::Int(0));
        }
        self.bump();
        let expr = self.parse_expr();
        self.expect_nl();
        self.expect_indent();
        let mut arms = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            let aspan = self.span();
            let pat = self.parse_pat();
            let guard = if matches!(self.kind(), Kind::KwIf) {
                self.bump();
                Some(self.parse_expr())
            } else {
                None
            };
            if matches!(self.kind(), Kind::FatArrow) {
                self.bump();
            } else {
                self.err_here("expected =>");
            }
            if matches!(self.kind(), Kind::Newline) && matches!(self.next_kind(), Kind::Indent) {
                self.bump();
                let block = self.parse_block();
                arms.push(Arm {
                    pat,
                    expr: self.expr(aspan, ExprKind::Int(0)),
                    span: aspan,
                    guard,
                    block: Some(block),
                });
            } else {
                let arm_expr = self.parse_expr();
                if !matches!(arm_expr.kind, ExprKind::If(_) | ExprKind::Match { .. }) {
                    self.expect_nl();
                }
                arms.push(Arm {
                    pat,
                    expr: arm_expr,
                    span: aspan,
                    guard,
                    block: None,
                });
            }
        }
        self.expect_dedent();
        self.pop_nest();
        self.expr(
            span,
            ExprKind::Match {
                expr: Box::new(expr),
                arms,
            },
        )
    }

    fn parse_pat(&mut self) -> Pat {
        let first = self.parse_single_pat();
        if matches!(self.kind(), Kind::Pipe) {
            let mut pats = vec![first];
            while matches!(self.kind(), Kind::Pipe) && self.errors.is_empty() {
                self.bump();
                pats.push(self.parse_single_pat());
            }
            Pat::Or(pats)
        } else {
            first
        }
    }

    fn parse_pat_int(&mut self) -> Option<i64> {
        if matches!(self.kind(), Kind::Minus) {
            match self.next_kind() {
                Kind::Int(n) => {
                    self.bump();
                    self.bump();
                    Some(-n)
                }
                Kind::IntMin => {
                    self.bump();
                    self.bump();
                    Some(i64::MIN)
                }
                _ => None,
            }
        } else if let Kind::Int(n) = self.kind() {
            self.bump();
            Some(n)
        } else {
            None
        }
    }

    fn parse_single_pat(&mut self) -> Pat {
        let span = self.span();
        match self.kind() {
            Kind::LParen => {
                if !self.push_nest() {
                    return Pat::Wild;
                }
                self.bump();
                let mut xs = vec![self.parse_pat()];
                while matches!(self.kind(), Kind::Comma) && self.errors.is_empty() {
                    self.bump();
                    if matches!(self.kind(), Kind::RParen) {
                        break;
                    }
                    xs.push(self.parse_pat());
                }
                if xs.len() < 2 {
                    self.err_here("expected ,");
                }
                if matches!(self.kind(), Kind::RParen) {
                    self.bump();
                } else {
                    self.err_here("expected )");
                }
                self.pop_nest();
                Pat::Tuple(xs, span)
            }
            Kind::Ident(s) if s == "_" => {
                self.bump();
                Pat::Wild
            }
            Kind::Int(_) if !matches!(self.next_kind(), Kind::DotDot | Kind::DotDotEq) => {
                Pat::Lit(self.parse_primary())
            }
            Kind::Int(_) | Kind::Minus
                if matches!(self.kind(), Kind::Int(_))
                    || matches!(self.next_kind(), Kind::Int(_) | Kind::IntMin) =>
            {
                let start = self.parse_pat_int().unwrap_or(0);
                if matches!(self.kind(), Kind::DotDot | Kind::DotDotEq) {
                    let inclusive = matches!(self.kind(), Kind::DotDotEq);
                    self.bump();
                    let end = match self.parse_pat_int() {
                        Some(n) => n,
                        None => {
                            self.err_here("expected integer in range pattern");
                            0
                        }
                    };
                    Pat::Range {
                        start,
                        end,
                        inclusive,
                    }
                } else {
                    Pat::Lit(self.expr(span, ExprKind::Int(start)))
                }
            }
            Kind::Float(_) | Kind::Str(_) | Kind::KwTrue | Kind::KwFalse => {
                Pat::Lit(self.parse_primary())
            }
            Kind::Ident(s) => {
                let name = s.clone();
                let nspan = self.span();
                self.bump();
                let mut segs = vec![name];
                while matches!(self.kind(), Kind::ColonColon) && self.errors.is_empty() {
                    self.bump();
                    segs.push(self.expect_ident("expected variant or struct name"));
                }
                if matches!(self.kind(), Kind::LBrace) {
                    if !self.push_nest() {
                        return Pat::Wild;
                    }
                    self.bump();
                    let mut fields = Vec::new();
                    let mut rest = false;
                    while !matches!(self.kind(), Kind::RBrace | Kind::Eof) && self.errors.is_empty()
                    {
                        if matches!(self.kind(), Kind::DotDot) {
                            self.bump();
                            rest = true;
                            if matches!(self.kind(), Kind::Comma) {
                                self.bump();
                            }
                            break;
                        }
                        let fname = self.expect_ident("expected field");
                        let sub = if matches!(self.kind(), Kind::Colon) {
                            self.bump();
                            Some(self.parse_pat())
                        } else {
                            None
                        };
                        fields.push((fname, sub));
                        if matches!(self.kind(), Kind::Comma) {
                            self.bump();
                            if matches!(self.kind(), Kind::RBrace) {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                    if matches!(self.kind(), Kind::RBrace) {
                        self.bump();
                    } else {
                        self.err_here("expected }");
                    }
                    self.pop_nest();
                    Pat::Struct {
                        path: segs,
                        fields,
                        rest,
                    }
                } else if matches!(self.kind(), Kind::LParen) {
                    if !self.push_nest() {
                        return Pat::Wild;
                    }
                    self.bump();
                    let mut fields = Vec::new();
                    if !matches!(self.kind(), Kind::RParen) && self.errors.is_empty() {
                        fields.push(self.parse_pat());
                        while matches!(self.kind(), Kind::Comma) && self.errors.is_empty() {
                            self.bump();
                            if matches!(self.kind(), Kind::RParen) {
                                break;
                            }
                            fields.push(self.parse_pat());
                        }
                    }
                    if matches!(self.kind(), Kind::RParen) {
                        self.bump();
                    } else {
                        self.err_here("expected )");
                    }
                    self.pop_nest();
                    let vname = segs.pop().unwrap_or_default();
                    Pat::Variant {
                        name: vname,
                        fields,
                        span,
                    }
                } else if segs.len() >= 2
                    || segs[0].chars().next().is_some_and(|c| c.is_uppercase())
                {
                    // Capitalized bare idents (`None`, `Red`) or `Color::Red` are unit variants.
                    let vname = segs.pop().unwrap_or_default();
                    Pat::Variant {
                        name: vname,
                        fields: vec![],
                        span,
                    }
                } else {
                    Pat::Bind(segs.pop().unwrap_or_default(), nspan)
                }
            }
            _ => {
                self.err_here("expected pattern");
                self.bump();
                Pat::Wild
            }
        }
    }

    // ========================================================================
    //  EXPRESSIONS & PRECEDENCE CLIMB — ranges down to postfix and primaries
    // ========================================================================
    // Precedence (lowest → highest):
    //   range (`..`/`..=`) → `|>` / `??` → `||` → `&&` → cmp → `^` → shift → add → mul → unary → postfix → primary

    fn parse_expr(&mut self) -> Expr {
        if !self.errors.is_empty() {
            return self.expr(self.span(), ExprKind::Int(0));
        }
        let start = self.parse_coalesce();
        if matches!(self.kind(), Kind::DotDot | Kind::DotDotEq) {
            let inclusive = matches!(self.kind(), Kind::DotDotEq);
            let span = start.span;
            self.bump();
            let end = self.parse_coalesce();
            self.expr(
                span,
                ExprKind::Range {
                    start: Box::new(start),
                    end: Box::new(end),
                    inclusive,
                },
            )
        } else {
            start
        }
    }

    fn parse_coalesce(&mut self) -> Expr {
        let mut left = self.parse_or();
        while self.errors.is_empty() {
            match self.kind() {
                Kind::QuestionQuestion => {
                    let span = left.span;
                    self.bump();
                    let right = self.parse_or();
                    left = self.expr(
                        span,
                        ExprKind::Coalesce {
                            left: Box::new(left),
                            right: Box::new(right),
                        },
                    );
                }
                Kind::PipeGt => {
                    self.bump();
                    let right = self.parse_or();
                    left = self.desugar_pipe(left, right);
                }
                _ => break,
            }
        }
        left
    }

    fn desugar_pipe(&mut self, lhs: Expr, rhs: Expr) -> Expr {
        if let ExprKind::Try(inner) = rhs.kind {
            let piped = self.desugar_pipe_inner(lhs, *inner);
            return Expr {
                id: rhs.id,
                span: rhs.span,
                kind: ExprKind::Try(Box::new(piped)),
            };
        }
        self.desugar_pipe_inner(lhs, rhs)
    }

    fn desugar_pipe_inner(&mut self, lhs: Expr, mut rhs: Expr) -> Expr {
        match &mut rhs.kind {
            ExprKind::Call {
                args, arg_names, ..
            } => {
                args.insert(0, lhs);
                arg_names.insert(0, None);
                rhs
            }
            _ => {
                let span = rhs.span;
                self.expr(
                    span,
                    ExprKind::Call {
                        callee: Box::new(rhs),
                        args: vec![lhs],
                        arg_names: vec![None],
                    },
                )
            }
        }
    }

    fn parse_or(&mut self) -> Expr {
        let mut left = self.parse_and();
        while self.errors.is_empty() && matches!(self.kind(), Kind::OrOr) {
            let span = left.span;
            self.bump();
            let right = self.parse_and();
            left = self.expr(
                span,
                ExprKind::Binary {
                    op: BinOp::Or,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            );
        }
        left
    }

    fn parse_and(&mut self) -> Expr {
        let mut left = self.parse_cmp();
        while self.errors.is_empty() && matches!(self.kind(), Kind::AndAnd) {
            let span = left.span;
            self.bump();
            let right = self.parse_cmp();
            left = self.expr(
                span,
                ExprKind::Binary {
                    op: BinOp::And,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            );
        }
        left
    }

    fn parse_cmp(&mut self) -> Expr {
        let mut left = self.parse_bitxor();
        loop {
            if !self.errors.is_empty() {
                break;
            }
            let op = match self.kind() {
                Kind::EqEq => BinOp::Eq,
                Kind::NotEq => BinOp::Ne,
                Kind::Lt => BinOp::Lt,
                Kind::Gt => BinOp::Gt,
                Kind::LtEq => BinOp::Le,
                Kind::GtEq => BinOp::Ge,
                _ => break,
            };
            let span = left.span;
            self.bump();
            let right = self.parse_bitxor();
            left = self.expr(
                span,
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            );
        }
        left
    }

    fn parse_bitxor(&mut self) -> Expr {
        let mut left = self.parse_shift();
        while self.errors.is_empty() && matches!(self.kind(), Kind::Caret) {
            let span = left.span;
            self.bump();
            let right = self.parse_shift();
            left = self.expr(
                span,
                ExprKind::Binary {
                    op: BinOp::BitXor,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            );
        }
        left
    }

    fn parse_shift(&mut self) -> Expr {
        let mut left = self.parse_add();
        loop {
            if !self.errors.is_empty() {
                break;
            }
            let op = match self.kind() {
                Kind::Shl => BinOp::Shl,
                Kind::Shr => BinOp::Shr,
                _ => break,
            };
            let span = left.span;
            self.bump();
            let right = self.parse_add();
            left = self.expr(
                span,
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            );
        }
        left
    }

    fn parse_add(&mut self) -> Expr {
        let mut left = self.parse_mul();
        loop {
            if !self.errors.is_empty() {
                break;
            }
            let op = match self.kind() {
                Kind::Plus => BinOp::Add,
                Kind::Minus => BinOp::Sub,
                _ => break,
            };
            let span = left.span;
            self.bump();
            let right = self.parse_mul();
            left = self.expr(
                span,
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            );
        }
        left
    }

    fn parse_mul(&mut self) -> Expr {
        let mut left = self.parse_unary();
        loop {
            if !self.errors.is_empty() {
                break;
            }
            let op = match self.kind() {
                Kind::Star => BinOp::Mul,
                Kind::Slash => BinOp::Div,
                Kind::Percent => BinOp::Rem,
                _ => break,
            };
            let span = left.span;
            self.bump();
            let right = self.parse_unary();
            left = self.expr(
                span,
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            );
        }
        left
    }

    fn parse_unary(&mut self) -> Expr {
        if !self.errors.is_empty() {
            return self.expr(self.span(), ExprKind::Int(0));
        }
        if matches!(self.kind(), Kind::Minus | Kind::Bang) {
            if !self.push_nest() {
                self.bump();
                return self.expr(self.span(), ExprKind::Int(0));
            }
            let span = self.span();
            // `-9223372036854775808` overflows `i64` as a positive literal, so the lexer emits
            // `Kind::IntMin` and we fold the `-` + `IntMin` pair directly into `i64::MIN`.
            if matches!(self.kind(), Kind::Minus) && matches!(self.next_kind(), Kind::IntMin) {
                self.bump();
                self.bump();
                self.pop_nest();
                return self.expr(span, ExprKind::Int(i64::MIN));
            }
            let op = if matches!(self.kind(), Kind::Minus) {
                UnOp::Neg
            } else {
                UnOp::Not
            };
            self.bump();
            let expr = self.parse_unary();
            self.pop_nest();
            if op == UnOp::Neg {
                if let ExprKind::Int(n) = &expr.kind {
                    if let Some(v) = n.checked_neg() {
                        return self.expr(span, ExprKind::Int(v));
                    }
                    self.err_here("bad integer");
                }
            }
            self.expr(
                span,
                ExprKind::Unary {
                    op,
                    expr: Box::new(expr),
                },
            )
        } else {
            self.parse_postfix()
        }
    }

    fn parse_postfix(&mut self) -> Expr {
        let mut expr = self.parse_primary();
        loop {
            if !self.errors.is_empty() {
                break;
            }
            match self.kind() {
                Kind::LParen => {
                    if !self.push_nest() {
                        break;
                    }
                    let span = expr.span;
                    self.bump();
                    let mut args = Vec::new();
                    let mut arg_names = Vec::new();
                    if !matches!(self.kind(), Kind::RParen) {
                        let (name, val) = self.parse_call_arg();
                        arg_names.push(name);
                        args.push(val);
                        while matches!(self.kind(), Kind::Comma) {
                            self.bump();
                            if matches!(self.kind(), Kind::RParen) {
                                break;
                            }
                            let (name, val) = self.parse_call_arg();
                            arg_names.push(name);
                            args.push(val);
                        }
                    }
                    if matches!(self.kind(), Kind::RParen) {
                        self.bump();
                    } else {
                        self.err_here("expected )");
                    }
                    expr = self.expr(
                        span,
                        ExprKind::Call {
                            callee: Box::new(expr),
                            args,
                            arg_names,
                        },
                    );
                    self.pop_nest();
                }
                Kind::LBracket => {
                    if !self.push_nest() {
                        break;
                    }
                    let span = expr.span;
                    self.bump();
                    let index = self.parse_expr();
                    if matches!(self.kind(), Kind::RBracket) {
                        self.bump();
                    } else {
                        self.err_here("expected ]");
                    }
                    expr = self.expr(
                        span,
                        ExprKind::Index {
                            expr: Box::new(expr),
                            index: Box::new(index),
                        },
                    );
                    self.pop_nest();
                }
                Kind::Dot => {
                    let span = expr.span;
                    self.bump();
                    let at = self.span();
                    let name = self.expect_ident("expected field");
                    expr = self.expr(
                        span,
                        ExprKind::Field {
                            expr: Box::new(expr),
                            name,
                            at,
                        },
                    );
                }
                Kind::KwAs => {
                    let span = expr.span;
                    self.bump();
                    let ty = self.parse_type();
                    expr = self.expr(
                        span,
                        ExprKind::Cast {
                            expr: Box::new(expr),
                            ty,
                        },
                    );
                }
                Kind::Question => {
                    let span = expr.span;
                    self.bump();
                    expr = self.expr(span, ExprKind::Try(Box::new(expr)));
                }
                _ => break,
            }
        }
        expr
    }

    fn parse_call_arg(&mut self) -> (Option<String>, Expr) {
        if let Kind::Ident(name) = self.kind() {
            if matches!(self.next_kind(), Kind::Colon) {
                self.bump();
                self.bump();
                return (Some(name), self.parse_expr());
            }
        }
        (None, self.parse_expr())
    }

    fn parse_primary(&mut self) -> Expr {
        if !self.errors.is_empty() {
            return self.expr(self.span(), ExprKind::Int(0));
        }
        let span = self.span();
        match self.kind() {
            Kind::Int(n) => {
                self.bump();
                self.expr(span, ExprKind::Int(n))
            }
            Kind::IntMin => {
                // Un-negated `9223372036854775808` has no `i64` home.
                self.err_here("bad integer");
                self.bump();
                self.expr(span, ExprKind::Int(0))
            }
            Kind::Float(n) => {
                self.bump();
                self.expr(span, ExprKind::Float(n))
            }
            Kind::Str(s) => {
                let s = s.clone();
                self.bump();
                self.expr(span, ExprKind::Str(s))
            }
            Kind::Template(parts) => {
                self.bump();
                let interp = self.interp_parts(parts);
                self.expr(span, ExprKind::Interp(interp))
            }
            Kind::KwTrue => {
                self.bump();
                self.expr(span, ExprKind::Bool(true))
            }
            Kind::KwFalse => {
                self.bump();
                self.expr(span, ExprKind::Bool(false))
            }
            Kind::LBracket => {
                if !self.push_nest() {
                    return self.expr(span, ExprKind::List(vec![]));
                }
                self.bump();
                let mut items = Vec::new();
                let mut repeated = None;
                let mut comp = None;
                while !matches!(self.kind(), Kind::RBracket | Kind::Eof) && self.errors.is_empty() {
                    items.push(self.parse_expr());
                    if items.len() == 1 && matches!(self.kind(), Kind::KwFor) {
                        self.bump();
                        let pat = self.parse_pat();
                        if matches!(self.kind(), Kind::KwIn) {
                            self.bump();
                        } else {
                            self.err_here("expected in");
                        }
                        let iter = self.parse_expr();
                        let cond = if matches!(self.kind(), Kind::KwIf) {
                            self.bump();
                            Some(Box::new(self.parse_expr()))
                        } else {
                            None
                        };
                        if matches!(self.kind(), Kind::RBracket) {
                            self.bump();
                        } else {
                            self.err_here("expected ]");
                        }
                        let expr = items.pop().unwrap();
                        comp = Some(self.expr(
                            span,
                            ExprKind::ListComp {
                                expr: Box::new(expr),
                                pat: Box::new(pat),
                                iter: Box::new(iter),
                                cond,
                            },
                        ));
                        break;
                    }
                    if items.len() == 1 && matches!(self.kind(), Kind::Semi) {
                        self.bump();
                        let count = self.parse_expr();
                        if matches!(self.kind(), Kind::RBracket) {
                            self.bump();
                        } else {
                            self.err_here("expected ]");
                        }
                        let value = items.pop().unwrap();
                        repeated = Some(self.expr(
                            span,
                            ExprKind::Repeat {
                                value: Box::new(value),
                                count: Box::new(count),
                            },
                        ));
                        break;
                    }
                    if matches!(self.kind(), Kind::Comma) {
                        self.bump();
                    } else {
                        break;
                    }
                }
                let result = if let Some(done) = repeated.or(comp) {
                    done
                } else {
                    if matches!(self.kind(), Kind::RBracket) {
                        self.bump();
                    } else {
                        self.err_here("expected ]");
                    }
                    self.expr(span, ExprKind::List(items))
                };
                self.pop_nest();
                result
            }
            Kind::LParen => {
                if !self.push_nest() {
                    return self.expr(span, ExprKind::Int(0));
                }
                self.bump();
                let e = self.parse_expr();
                let result = if matches!(self.kind(), Kind::Comma) {
                    self.bump();
                    let mut xs = vec![e, self.parse_expr()];
                    while matches!(self.kind(), Kind::Comma) && self.errors.is_empty() {
                        self.bump();
                        if matches!(self.kind(), Kind::RParen) {
                            break;
                        }
                        xs.push(self.parse_expr());
                    }
                    if matches!(self.kind(), Kind::RParen) {
                        self.bump();
                    } else {
                        self.err_here("expected )");
                    }
                    self.expr(span, ExprKind::Tuple(xs))
                } else {
                    if matches!(self.kind(), Kind::RParen) {
                        self.bump();
                    } else {
                        self.err_here("expected )");
                    }
                    e
                };
                self.pop_nest();
                result
            }
            Kind::LBrace => self.parse_map_lit(span),
            Kind::Pipe | Kind::OrOr | Kind::KwMove => self.parse_closure(span),
            Kind::KwMatch => self.parse_match(),
            Kind::KwIf => {
                let s = self.parse_if(span);
                self.expr(span, ExprKind::If(Box::new(s)))
            }
            Kind::Ident(_) | Kind::KwSelf => {
                let path = self.parse_path(false);
                // `Foo { x: 1 }` vs bare path; empty `{}` in expression position is a map literal.
                if matches!(self.kind(), Kind::LBrace) {
                    if !self.push_nest() {
                        return self.expr(span, ExprKind::Int(0));
                    }
                    self.bump();
                    let mut fields = Vec::new();
                    let mut base = None;
                    if !matches!(self.kind(), Kind::RBrace) {
                        loop {
                            if matches!(self.kind(), Kind::DotDot) {
                                self.bump();
                                base = Some(Box::new(self.parse_expr()));
                                if matches!(self.kind(), Kind::Comma) {
                                    self.bump();
                                }
                                break;
                            }
                            let name = self.expect_ident("expected field");
                            if matches!(self.kind(), Kind::Colon) {
                                self.bump();
                            } else {
                                self.err_here("expected :");
                            }
                            let value = self.parse_expr();
                            fields.push((name, value));
                            if matches!(self.kind(), Kind::Comma) {
                                self.bump();
                                if matches!(self.kind(), Kind::RBrace) {
                                    break;
                                }
                                continue;
                            }
                            break;
                        }
                    }
                    if matches!(self.kind(), Kind::RBrace) {
                        self.bump();
                    } else {
                        self.err_here("expected }");
                    }
                    let built = self.expr(span, ExprKind::Struct { path, fields, base });
                    self.pop_nest();
                    built
                } else {
                    self.expr(span, ExprKind::Path(path))
                }
            }
            _ => {
                self.err_here("expected expression");
                self.bump();
                self.expr(span, ExprKind::Int(0))
            }
        }
    }

    fn parse_map_lit(&mut self, span: Span) -> Expr {
        if !self.push_nest() {
            return self.expr(span, ExprKind::Int(0));
        }
        self.bump();
        let mut entries = Vec::new();
        if !matches!(self.kind(), Kind::RBrace) {
            loop {
                if !self.errors.is_empty() {
                    break;
                }
                let key = self.parse_expr();
                if matches!(self.kind(), Kind::Colon) {
                    self.bump();
                } else {
                    self.err_here("expected :");
                }
                let value = self.parse_expr();
                entries.push((key, value));
                if matches!(self.kind(), Kind::Comma) {
                    self.bump();
                    if matches!(self.kind(), Kind::RBrace) {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        if matches!(self.kind(), Kind::RBrace) {
            self.bump();
        } else {
            self.err_here("expected }");
        }
        self.pop_nest();
        self.expr(span, ExprKind::Map(entries))
    }

    fn parse_closure(&mut self, span: Span) -> Expr {
        if !self.push_nest() {
            return self.expr(span, ExprKind::Int(0));
        }
        let movable = if matches!(self.kind(), Kind::KwMove) {
            self.bump();
            true
        } else {
            false
        };
        let mut params = Vec::new();
        if matches!(self.kind(), Kind::OrOr) {
            self.bump();
        } else {
            if matches!(self.kind(), Kind::Pipe) {
                self.bump();
            } else {
                self.err_here("expected |");
            }
            while !matches!(self.kind(), Kind::Pipe | Kind::Eof) && self.errors.is_empty() {
                let pspan = self.span();
                let name = self.expect_ident("expected parameter");
                let ty = if self.type_start() {
                    Some(self.parse_type())
                } else {
                    None
                };
                params.push((name, ty, pspan));
                if matches!(self.kind(), Kind::Comma) {
                    self.bump();
                } else {
                    break;
                }
            }
            if matches!(self.kind(), Kind::Pipe) {
                self.bump();
            } else {
                self.err_here("expected |");
            }
        }
        let body = self.parse_expr();
        self.pop_nest();
        self.expr(
            span,
            ExprKind::Closure {
                movable,
                params,
                body: Box::new(body),
            },
        )
    }

    // ========================================================================
    //  LEXER / PARSER UTILITIES — indent expectations, diagnostics, and hole parsing
    // ========================================================================

    fn expect_ident(&mut self, msg: &str) -> String {
        self.expect_name(msg)
    }

    fn expect_name(&mut self, msg: &str) -> String {
        match self.kind() {
            Kind::Ident(n) => {
                let n = n.clone();
                self.bump();
                n
            }
            Kind::KwSelf => {
                self.bump();
                "self".into()
            }
            _ => {
                self.err_here(msg);
                String::new()
            }
        }
    }

    fn interp_parts(&mut self, parts: Vec<TplPart>) -> Vec<InterpPart> {
        let mut out = Vec::new();
        for part in parts {
            match part {
                TplPart::Lit(s) => out.push(InterpPart::Lit(s)),
                TplPart::Hole(src) => match parse_hole(&src, &mut self.ids, self.nest) {
                    Some((expr, depth)) => {
                        self.expr_depths.resize(self.ids as usize, 0);
                        self.expr_depths[expr.id as usize] = depth;
                        out.push(InterpPart::Hole(expr));
                    }
                    None => out.push(InterpPart::Lit(format!("{{{src}}}"))),
                },
            }
        }
        out
    }

    fn err_fix(&mut self, msg: &str, fix: &str) {
        let s = self.span();
        if self.errors.is_empty() {
            self.errors.push(Diag {
                code: "E_PARSE",
                line: s.line,
                col: s.col,
                message: msg.to_string(),
                fix: Some(fix.to_string()),
                file: String::new(),
            });
        }
    }

    fn expect_fn_or_hint(&mut self) {
        if matches!(self.kind(), Kind::Ident(ref s) if s == "def" || s == "function") {
            self.err_fix("Korr uses `fn` to declare functions", "replace with `fn`");
        } else {
            self.err_here("expected fn");
        }
    }

    fn expect_nl(&mut self) {
        self.skip_semi();
        if matches!(self.kind(), Kind::Newline) {
            self.bump();
        } else if matches!(self.kind(), Kind::LBrace) {
            self.err_fix(
                "Korr uses 2-space indentation, not braces",
                "use 2-space indent, no braces",
            );
        } else if !matches!(self.kind(), Kind::Dedent | Kind::Eof) {
            let tok = tok_display(&self.kind());
            self.err_here(&format!("unexpected '{tok}', expected newline"));
        }
    }

    fn skip_semi(&mut self) {
        while matches!(self.kind(), Kind::Semi) {
            self.bump();
        }
    }

    fn expect_indent(&mut self) {
        if matches!(self.kind(), Kind::Indent) {
            self.bump();
        } else {
            self.err_here("expected indented block");
        }
    }

    fn expect_dedent(&mut self) {
        if matches!(self.kind(), Kind::Dedent) {
            self.bump();
        } else if !matches!(self.kind(), Kind::Eof) {
            self.err_here("expected dedent");
        }
    }
}

fn tok_display(kind: &Kind) -> String {
    match kind {
        Kind::Ident(s) => s.clone(),
        Kind::Int(n) => n.to_string(),
        Kind::IntMin => "-9223372036854775808".into(),
        Kind::Float(f) => f.to_string(),
        Kind::Str(_) => "string".into(),
        Kind::Template(_) => "string".into(),
        Kind::AtTest => "@test".into(),
        Kind::AtRepr => "@repr".into(),
        Kind::AtParallel => "@parallel".into(),
        Kind::Indent => "indent".into(),
        Kind::Dedent => "dedent".into(),
        Kind::Newline => "newline".into(),
        Kind::Eof => "end of file".into(),
        Kind::LParen => "(".into(),
        Kind::RParen => ")".into(),
        Kind::LBrace => "{".into(),
        Kind::RBrace => "}".into(),
        Kind::Lt => "<".into(),
        Kind::Gt => ">".into(),
        Kind::Comma => ",".into(),
        Kind::Colon => ":".into(),
        Kind::Semi => ";".into(),
        Kind::Dot => ".".into(),
        Kind::DotDot => "..".into(),
        Kind::DotDotEq => "..=".into(),
        Kind::LBracket => "[".into(),
        Kind::RBracket => "]".into(),
        Kind::Question => "?".into(),
        Kind::QuestionQuestion => "??".into(),
        Kind::Plus => "+".into(),
        Kind::PlusEq => "+=".into(),
        Kind::Minus => "-".into(),
        Kind::MinusEq => "-=".into(),
        Kind::Star => "*".into(),
        Kind::StarEq => "*=".into(),
        Kind::Slash => "/".into(),
        Kind::SlashEq => "/=".into(),
        Kind::Percent => "%".into(),
        Kind::PercentEq => "%=".into(),
        Kind::Eq => "=".into(),
        Kind::EqEq => "==".into(),
        Kind::NotEq => "!=".into(),
        Kind::LtEq => "<=".into(),
        Kind::GtEq => ">=".into(),
        Kind::Shl => "<<".into(),
        Kind::Shr => ">>".into(),
        Kind::Caret => "^".into(),
        Kind::AndAnd => "&&".into(),
        Kind::OrOr => "||".into(),
        Kind::Pipe => "|".into(),
        Kind::PipeGt => "|>".into(),
        Kind::Bang => "!".into(),
        Kind::FatArrow => "=>".into(),
        Kind::ColonColon => "::".into(),
        Kind::KwFn => "fn".into(),
        Kind::KwStruct => "struct".into(),
        Kind::KwEnum => "enum".into(),
        Kind::KwImpl => "impl".into(),
        Kind::KwExtern => "extern".into(),
        Kind::KwMod => "mod".into(),
        Kind::KwUse => "use".into(),
        Kind::KwLet => "let".into(),
        Kind::KwMut => "mut".into(),
        Kind::KwIf => "if".into(),
        Kind::KwElif => "elif".into(),
        Kind::KwElse => "else".into(),
        Kind::KwWhile => "while".into(),
        Kind::KwLoop => "loop".into(),
        Kind::KwFor => "for".into(),
        Kind::KwIn => "in".into(),
        Kind::KwBreak => "break".into(),
        Kind::KwContinue => "continue".into(),
        Kind::KwMatch => "match".into(),
        Kind::KwReturn => "return".into(),
        Kind::KwAs => "as".into(),
        Kind::KwTrue => "true".into(),
        Kind::KwFalse => "false".into(),
        Kind::KwSelf => "self".into(),
        Kind::KwMove => "move".into(),
        Kind::KwPub => "pub".into(),
        Kind::KwConst => "const".into(),
        Kind::KwDefer => "defer".into(),
        Kind::KwTrait => "trait".into(),
        Kind::KwUnsafe => "unsafe".into(),
        Kind::KwSelect => "select".into(),
        Kind::KwDyn => "dyn".into(),
        Kind::KwStatic => "static".into(),
    }
}

// ============================================================================
//  STRING INTERPOLATION & AST ID RENUMBERING — hole parsing and monotonic IDs
// ============================================================================

// Re-lexes and parses `{expr}` inside a template string, then renumbers its
// fresh AST IDs into the caller's ID sequence so typechecker maps don't collide.
fn parse_hole(src: &str, ids: &mut u32, nest: u32) -> Option<(Expr, u16)> {
    if nest >= MAX_NEST {
        return None;
    }
    let src = src.trim();
    if src.is_empty() {
        return None;
    }
    let toks = lex(src).ok()?;
    let mut p = P {
        toks,
        i: 0,
        ids: 1,
        errors: vec![],
        nest: nest + 1,
        expr_depths: vec![0],
        pending_gt: false,
    };
    let mut expr = p.parse_expr();
    if matches!(p.kind(), Kind::Newline) {
        p.bump();
    }
    if !p.errors.is_empty() || !matches!(p.kind(), Kind::Eof) {
        return None;
    }
    let depth = p.expr_depths[expr.id as usize];
    renumber_expr(&mut expr, ids);
    Some((expr, depth))
}

fn renumber_expr(e: &mut Expr, ids: &mut u32) {
    e.id = *ids;
    *ids += 1;
    match &mut e.kind {
        ExprKind::Unary { expr, .. }
        | ExprKind::Try(expr)
        | ExprKind::Field { expr, .. }
        | ExprKind::Cast { expr, .. } => renumber_expr(expr, ids),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            expr: left,
            index: right,
        } => {
            renumber_expr(left, ids);
            renumber_expr(right, ids);
        }
        ExprKind::Call { callee, args, .. } => {
            renumber_expr(callee, ids);
            for a in args {
                renumber_expr(a, ids);
            }
        }
        ExprKind::Struct { fields, base, .. } => {
            for (_, v) in fields {
                renumber_expr(v, ids);
            }
            if let Some(b) = base.as_mut() {
                renumber_expr(b, ids);
            }
        }
        ExprKind::Match { expr, arms } => {
            renumber_expr(expr, ids);
            for arm in arms {
                renumber_pat(&mut arm.pat, ids);
                if let Some(g) = arm.guard.as_mut() {
                    renumber_expr(g, ids);
                }
                renumber_expr(&mut arm.expr, ids);
                if let Some(b) = arm.block.as_mut() {
                    renumber_block(b, ids);
                }
            }
        }
        ExprKind::Closure { body, .. } => renumber_expr(body, ids),
        ExprKind::Tuple(xs) => {
            for x in xs {
                renumber_expr(x, ids);
            }
        }
        ExprKind::Map(entries) => {
            for (k, v) in entries {
                renumber_expr(k, ids);
                renumber_expr(v, ids);
            }
        }
        ExprKind::Coalesce { left, right } => {
            renumber_expr(left, ids);
            renumber_expr(right, ids);
        }
        ExprKind::List(items) => {
            for it in items {
                renumber_expr(it, ids);
            }
        }
        ExprKind::ListComp {
            expr,
            pat,
            iter,
            cond,
        } => {
            renumber_expr(expr, ids);
            renumber_pat(pat, ids);
            renumber_expr(iter, ids);
            if let Some(c) = cond.as_mut() {
                renumber_expr(c, ids);
            }
        }
        ExprKind::Repeat { value, count }
        | ExprKind::Range {
            start: value,
            end: count,
            ..
        } => {
            renumber_expr(value, ids);
            renumber_expr(count, ids);
        }
        ExprKind::Let { pat, expr } => {
            renumber_pat(pat, ids);
            renumber_expr(expr, ids);
        }
        ExprKind::If(s) => renumber_stmt(s, ids),
        ExprKind::Interp(parts) => {
            for p in parts {
                if let InterpPart::Hole(h) = p {
                    renumber_expr(h, ids);
                }
            }
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::Path(_) => {}
    }
}

// Called after module expansion splices external files into the AST so every
// expression across the whole program has a unique, deterministic ID.
pub(crate) fn renumber_items(items: &mut [Item]) {
    let mut ids = 1u32;
    renumber_item_list(items, &mut ids);
}

fn renumber_item_list(items: &mut [Item], ids: &mut u32) {
    for item in items {
        match item {
            Item::Fn(f) => renumber_fn(f, ids),
            Item::Const(c) => renumber_expr(&mut c.expr, ids),
            Item::Static(s) => renumber_expr(&mut s.expr, ids),
            Item::Impl(im) => {
                for f in &mut im.fns {
                    renumber_fn(f, ids);
                }
            }
            Item::Extern(ex) => {
                for f in &mut ex.fns {
                    renumber_fn(f, ids);
                }
            }
            Item::Mod(m) => {
                if let Some(nested) = m.items.as_mut() {
                    renumber_item_list(nested, ids);
                }
            }
            Item::Trait(tr) => {
                for f in &mut tr.fns {
                    renumber_fn(f, ids);
                }
            }
            Item::Struct(_) | Item::Enum(_) | Item::Use(_) => {}
        }
    }
}

fn renumber_fn(f: &mut FnItem, ids: &mut u32) {
    for p in &mut f.params {
        if let Some(def) = p.default.as_mut() {
            renumber_expr(def, ids);
        }
    }
    if let Some(body) = f.body.as_mut() {
        renumber_block(body, ids);
    }
}

fn renumber_block(b: &mut Block, ids: &mut u32) {
    for s in &mut b.stmts {
        renumber_stmt(s, ids);
    }
}

fn renumber_stmt(s: &mut Stmt, ids: &mut u32) {
    match &mut s.kind {
        StmtKind::Let { pat, init, .. } => {
            renumber_pat(pat, ids);
            renumber_expr(init, ids);
        }
        StmtKind::Const { expr, .. } | StmtKind::Defer(expr) => renumber_expr(expr, ids),
        StmtKind::Return(e) | StmtKind::Expr(e) => renumber_expr(e, ids),
        StmtKind::While { cond, body } => {
            renumber_expr(cond, ids);
            renumber_block(body, ids);
        }
        StmtKind::Loop { body } | StmtKind::Unsafe { body } => renumber_block(body, ids),
        StmtKind::For {
            start,
            end,
            parallel,
            body,
            ..
        } => {
            renumber_expr(start, ids);
            renumber_expr(end, ids);
            if let Some(Some(t)) = parallel {
                renumber_expr(t, ids);
            }
            renumber_block(body, ids);
        }
        StmtKind::ForIn { pat, iter, body } => {
            renumber_pat(pat, ids);
            renumber_expr(iter, ids);
            renumber_block(body, ids);
        }
        StmtKind::If { cond, then, els } => {
            renumber_expr(cond, ids);
            renumber_block(then, ids);
            if let Some(Else::Block(b)) = els {
                renumber_block(b, ids);
            } else if let Some(Else::If(inner)) = els {
                renumber_stmt(inner, ids);
            }
        }
        StmtKind::Assign { place, expr, .. } => {
            renumber_expr(place, ids);
            renumber_expr(expr, ids);
        }
        StmtKind::Select { arms } => {
            for arm in arms {
                match &mut arm.kind {
                    SelectArmKind::Recv { channel, .. } => renumber_expr(channel, ids),
                    SelectArmKind::Timeout(ms) => renumber_expr(ms, ids),
                }
                renumber_block(&mut arm.body, ids);
            }
        }
        StmtKind::Break | StmtKind::Continue => {}
    }
}

fn renumber_pat(pat: &mut Pat, ids: &mut u32) {
    match pat {
        Pat::Wild | Pat::Bind(_, _) | Pat::Range { .. } => {}
        Pat::Lit(e) => renumber_expr(e, ids),
        Pat::Variant { fields, .. } => {
            for f in fields {
                renumber_pat(f, ids);
            }
        }
        Pat::Tuple(xs, _) | Pat::Or(xs) => {
            for p in xs {
                renumber_pat(p, ids);
            }
        }
        Pat::Struct { fields, .. } => {
            for (_, sub) in fields {
                if let Some(p) = sub.as_mut() {
                    renumber_pat(p, ids);
                }
            }
        }
    }
}

fn is_place(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Path(_) => true,
        ExprKind::Field { expr, .. } | ExprKind::Index { expr, .. } => is_place(expr),
        _ => false,
    }
}
