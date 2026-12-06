//! Recursive descent parser for the offside dialect.

use crate::ast::*;
use crate::diag::Diag;
use crate::lex::{lex, span_of, Kind, Tok};

struct P {
    toks: Vec<Tok>,
    i: usize,
    ids: u32,
    errors: Vec<Diag>,
}

pub struct Parsed {
    pub program: Program,
    pub errors: Vec<Diag>,
}

pub fn parse(src: &str) -> Parsed {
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
    };
    let items = p.parse_items();
    Parsed {
        program: Program { items },
        errors: p.errors,
    }
}

impl P {
    fn cur(&self) -> &Tok {
        &self.toks[self.i.min(self.toks.len() - 1)]
    }

    fn kind(&self) -> Kind {
        self.cur().kind.clone()
    }

    fn bump(&mut self) -> Tok {
        let t = self.cur().clone();
        if self.i + 1 < self.toks.len() {
            self.i += 1;
        }
        t
    }

    fn err_here(&mut self, message: &str) {
        if self.errors.is_empty() {
            let t = self.cur();
            self.errors.push(Diag {
                code: "E_PARSE",
                line: t.line,
                col: t.col,
                message: message.into(),
            });
        }
    }

    fn span(&self) -> Span {
        span_of(self.cur())
    }

    fn expr(&mut self, span: Span, kind: ExprKind) -> Expr {
        let id = self.ids;
        self.ids += 1;
        Expr { id, span, kind }
    }

    fn parse_items(&mut self) -> Vec<Item> {
        let mut items = Vec::new();
        while !matches!(self.kind(), Kind::Eof | Kind::Dedent) {
            if self.errors.is_empty() {
                items.push(self.parse_item());
            } else {
                break;
            }
        }
        items
    }

    fn parse_item(&mut self) -> Item {
        let mut test = false;
        if matches!(self.kind(), Kind::AtTest) {
            test = true;
            self.bump();
            if matches!(self.kind(), Kind::Newline) {
                self.bump();
            }
        }
        match self.kind() {
            Kind::KwFn => Item::Fn(self.parse_fn(test, true)),
            Kind::KwStruct => {
                self.reject_test(test);
                Item::Struct(self.parse_struct())
            }
            Kind::KwEnum => {
                self.reject_test(test);
                Item::Enum(self.parse_enum())
            }
            Kind::KwImpl => {
                self.reject_test(test);
                Item::Impl(self.parse_impl())
            }
            Kind::KwExtern => {
                self.reject_test(test);
                Item::Extern(self.parse_extern())
            }
            Kind::KwMod => {
                self.reject_test(test);
                Item::Mod(self.parse_mod())
            }
            Kind::KwUse => {
                self.reject_test(test);
                Item::Use(self.parse_use())
            }
            _ => {
                self.err_here("expected item");
                self.bump();
                Item::Use(UseItem {
                    path: Path {
                        span: self.span(),
                        segs: vec![],
                    },
                    span: self.span(),
                })
            }
        }
    }

    fn reject_test(&mut self, test: bool) {
        if test {
            self.err_here("expected function after @test");
        }
    }

    fn parse_fn(&mut self, test: bool, require_body: bool) -> FnItem {
        let span = self.span();
        self.bump();
        let name = match self.kind() {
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
        let generics = self.parse_generics();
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
        } else if require_body {
            self.err_here("expected indented body");
            None
        } else {
            None
        };
        FnItem {
            test,
            name,
            generics,
            params,
            ret,
            body,
            span,
        }
    }

    fn parse_param(&mut self) -> Param {
        let span = self.span();
        if matches!(self.kind(), Kind::KwSelf) {
            self.bump();
            let mode = self.parse_mode();
            return Param {
                name: "self".into(),
                mode,
                ty: None,
                is_self: true,
                span,
            };
        }
        let name = self.expect_ident("expected parameter name");
        let mode = self.parse_mode();
        let ty = if self.type_start() {
            Some(self.parse_type())
        } else {
            self.err_here("expected type");
            None
        };
        Param {
            name,
            mode,
            ty,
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
                    self.err_here("expected mode r, w, or own");
                    Mode::Own
                }
            }
            _ => {
                self.err_here("expected mode r, w, or own");
                Mode::Own
            }
        }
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

    fn type_start(&self) -> bool {
        matches!(self.kind(), Kind::Ident(_))
    }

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

    fn parse_path(&mut self, in_type: bool) -> Path {
        let span = self.span();
        let mut segs = vec![self.parse_seg(in_type)];
        while matches!(self.kind(), Kind::ColonColon) {
            self.bump();
            segs.push(self.parse_seg(in_type));
        }
        Path { span, segs }
    }

    fn parse_seg(&mut self, in_type: bool) -> Seg {
        let name = self.expect_ident("expected name");
        let tys = if !matches!(self.kind(), Kind::Lt) {
            vec![]
        } else if in_type {
            self.parse_type_args()
        } else {
            self.maybe_expr_args()
        };
        Seg { name, tys }
    }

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
        let mut tys = vec![self.parse_type()];
        while matches!(self.kind(), Kind::Comma) {
            self.bump();
            tys.push(self.parse_type());
        }
        if matches!(self.kind(), Kind::Gt) {
            self.bump();
        } else {
            self.err_here("expected >");
        }
        tys
    }

    fn parse_struct(&mut self) -> StructItem {
        let span = self.span();
        self.bump();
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
            name,
            generics,
            fields,
            span,
        }
    }

    fn parse_enum(&mut self) -> EnumItem {
        let span = self.span();
        self.bump();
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
            name,
            generics,
            variants,
            span,
        }
    }

    fn parse_impl(&mut self) -> ImplItem {
        let span = self.span();
        self.bump();
        let ty = self.parse_type();
        self.expect_nl();
        self.expect_indent();
        let mut fns = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            if matches!(self.kind(), Kind::KwFn) {
                fns.push(self.parse_fn(false, true));
            } else {
                self.err_here("expected fn");
                break;
            }
        }
        self.expect_dedent();
        ImplItem { ty, fns, span }
    }

    fn parse_extern(&mut self) -> ExternItem {
        let span = self.span();
        self.bump();
        let abi = match self.kind() {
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
        self.expect_nl();
        self.expect_indent();
        let mut fns = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            if matches!(self.kind(), Kind::KwFn) {
                fns.push(self.parse_fn(false, false));
            } else {
                self.err_here("expected fn");
                break;
            }
        }
        self.expect_dedent();
        ExternItem { abi, fns, span }
    }

    fn parse_mod(&mut self) -> ModItem {
        let span = self.span();
        self.bump();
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
        ModItem { name, items, span }
    }

    fn parse_use(&mut self) -> UseItem {
        let span = self.span();
        self.bump();
        let path = self.parse_path(false);
        self.expect_nl();
        UseItem { path, span }
    }

    fn parse_block(&mut self) -> Block {
        self.expect_indent();
        let mut stmts = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            stmts.push(self.parse_stmt());
        }
        self.expect_dedent();
        Block { stmts }
    }

    fn parse_stmt(&mut self) -> Stmt {
        let span = self.span();
        match self.kind() {
            Kind::KwLet => self.parse_let(span),
            Kind::KwReturn => {
                self.bump();
                let expr = self.parse_expr();
                self.expect_nl();
                Stmt {
                    span,
                    kind: StmtKind::Return(expr),
                }
            }
            Kind::KwWhile => self.parse_while(span),
            Kind::KwFor => self.parse_for(span),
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
            _ => {
                let expr = self.parse_expr();
                if matches!(self.kind(), Kind::Eq) && is_place(&expr) {
                    self.bump();
                    let rhs = self.parse_expr();
                    self.expect_nl();
                    Stmt {
                        span,
                        kind: StmtKind::Assign { place: expr, expr: rhs },
                    }
                } else {
                    self.skip_semi();
                    self.expect_nl();
                    Stmt {
                        span,
                        kind: StmtKind::Expr(expr),
                    }
                }
            }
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
        let name = self.expect_ident("expected name");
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
        if !matches!(self.kind(), Kind::Eq) {
            self.err_here("expected =");
        } else {
            self.bump();
        }
        let init = self.parse_expr();
        self.expect_nl();
        Stmt {
            span,
            kind: StmtKind::Let {
                mutable,
                name,
                mode,
                init,
            },
        }
    }

    fn lookahead_eq(&self) -> bool {
        self.toks
            .get(self.i + 1)
            .is_some_and(|t| matches!(t.kind, Kind::Eq))
    }

    fn parse_for(&mut self, span: Span) -> Stmt {
        self.bump();
        let name = self.expect_ident("expected name");
        if matches!(self.kind(), Kind::KwIn) {
            self.bump();
        } else {
            self.err_here("expected in");
        }
        let start = self.parse_expr();
        if matches!(self.kind(), Kind::DotDot) {
            self.bump();
        } else {
            self.err_here("expected ..");
        }
        let end = self.parse_expr();
        self.expect_nl();
        let body = self.parse_block();
        Stmt {
            span,
            kind: StmtKind::For {
                name,
                start,
                end,
                body,
            },
        }
    }

    fn parse_while(&mut self, span: Span) -> Stmt {
        self.bump();
        let cond = self.parse_expr();
        self.expect_nl();
        let body = self.parse_block();
        Stmt {
            span,
            kind: StmtKind::While { cond, body },
        }
    }

    fn parse_if(&mut self, span: Span) -> Stmt {
        self.bump();
        let cond = self.parse_expr();
        self.expect_nl();
        let then = self.parse_block();
        let els = if matches!(self.kind(), Kind::KwElse) {
            self.bump();
            self.expect_nl();
            if matches!(self.kind(), Kind::KwIf) {
                let s = self.span();
                Some(Else::If(Box::new(self.parse_if(s))))
            } else {
                Some(Else::Block(self.parse_block()))
            }
        } else {
            None
        };
        Stmt {
            span,
            kind: StmtKind::If { cond, then, els },
        }
    }

    fn parse_match(&mut self) -> Expr {
        let span = self.span();
        self.bump();
        let expr = self.parse_expr();
        self.expect_nl();
        self.expect_indent();
        let mut arms = Vec::new();
        while !matches!(self.kind(), Kind::Dedent | Kind::Eof) && self.errors.is_empty() {
            let aspan = self.span();
            let pat = self.parse_pat();
            if matches!(self.kind(), Kind::FatArrow) {
                self.bump();
            } else {
                self.err_here("expected =>");
            }
            let arm_expr = self.parse_expr();
            self.expect_nl();
            arms.push(Arm {
                pat,
                expr: arm_expr,
                span: aspan,
            });
        }
        self.expect_dedent();
        self.expr(
            span,
            ExprKind::Match {
                expr: Box::new(expr),
                arms,
            },
        )
    }

    fn parse_pat(&mut self) -> Pat {
        let span = self.span();
        match self.kind() {
            Kind::Ident(s) if s == "_" => {
                self.bump();
                Pat::Wild(span)
            }
            Kind::Int(_) | Kind::Float(_) | Kind::Str(_) | Kind::KwTrue | Kind::KwFalse => {
                Pat::Lit(self.parse_primary())
            }
            Kind::Ident(s) => {
                let name = s.clone();
                let upper = name.chars().next().is_some_and(|c| c.is_uppercase());
                self.bump();
                if matches!(self.kind(), Kind::LParen) {
                    self.bump();
                    let mut fields = Vec::new();
                    if !matches!(self.kind(), Kind::RParen) {
                        fields.push(self.parse_pat());
                        while matches!(self.kind(), Kind::Comma) {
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
                    Pat::Variant { name, fields, span }
                } else if upper {
                    Pat::Variant {
                        name,
                        fields: vec![],
                        span,
                    }
                } else {
                    Pat::Bind(name, span)
                }
            }
            _ => {
                self.err_here("expected pattern");
                self.bump();
                Pat::Wild(span)
            }
        }
    }

    fn parse_expr(&mut self) -> Expr {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Expr {
        let mut left = self.parse_and();
        while matches!(self.kind(), Kind::OrOr) {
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
        while matches!(self.kind(), Kind::AndAnd) {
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
        let mut left = self.parse_add();
        loop {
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
        if matches!(self.kind(), Kind::Minus | Kind::Bang) {
            let span = self.span();
            let op = if matches!(self.kind(), Kind::Minus) {
                UnOp::Neg
            } else {
                UnOp::Not
            };
            self.bump();
            let expr = self.parse_unary();
            self.expr(span, ExprKind::Unary { op, expr: Box::new(expr) })
        } else {
            self.parse_postfix()
        }
    }

    fn parse_postfix(&mut self) -> Expr {
        let mut expr = self.parse_primary();
        loop {
            match self.kind() {
                Kind::LParen => {
                    let span = expr.span;
                    self.bump();
                    let mut args = Vec::new();
                    if !matches!(self.kind(), Kind::RParen) {
                        args.push(self.parse_expr());
                        while matches!(self.kind(), Kind::Comma) {
                            self.bump();
                            if matches!(self.kind(), Kind::RParen) {
                                break;
                            }
                            args.push(self.parse_expr());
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
                        },
                    );
                }
                Kind::LBracket => {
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
                }
                Kind::Dot => {
                    let span = expr.span;
                    self.bump();
                    let name = self.expect_ident("expected field");
                    expr = self.expr(
                        span,
                        ExprKind::Field {
                            expr: Box::new(expr),
                            name,
                        },
                    );
                }
                Kind::KwAs => {
                    let span = expr.span;
                    self.bump();
                    let ty = self.parse_type();
                    expr = self.expr(span, ExprKind::Cast { expr: Box::new(expr), ty });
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

    fn parse_primary(&mut self) -> Expr {
        let span = self.span();
        match self.kind() {
            Kind::Int(n) => {
                let n = n;
                self.bump();
                self.expr(span, ExprKind::Int(n))
            }
            Kind::Float(n) => {
                let n = n;
                self.bump();
                self.expr(span, ExprKind::Float(n))
            }
            Kind::Str(s) => {
                let s = s.clone();
                self.bump();
                self.expr(span, ExprKind::Str(s))
            }
            Kind::KwTrue => {
                self.bump();
                self.expr(span, ExprKind::Bool(true))
            }
            Kind::KwFalse => {
                self.bump();
                self.expr(span, ExprKind::Bool(false))
            }
            Kind::LParen => {
                self.bump();
                let e = self.parse_expr();
                if matches!(self.kind(), Kind::RParen) {
                    self.bump();
                } else {
                    self.err_here("expected )");
                }
                e
            }
            Kind::Ident(_) | Kind::KwSelf => {
                let path = self.parse_path(false);
                if matches!(self.kind(), Kind::LBrace) {
                    self.bump();
                    let mut fields = Vec::new();
                    if !matches!(self.kind(), Kind::RBrace) {
                        loop {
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
                    self.expr(span, ExprKind::Struct { path, fields })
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

    fn expect_nl(&mut self) {
        self.skip_semi();
        if matches!(self.kind(), Kind::Newline) {
            self.bump();
        } else if !matches!(self.kind(), Kind::Dedent | Kind::Eof) {
            self.err_here("expected newline");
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

fn is_place(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Path(_) => true,
        ExprKind::Field { expr, .. } | ExprKind::Index { expr, .. } => is_place(expr),
        _ => false,
    }
}
