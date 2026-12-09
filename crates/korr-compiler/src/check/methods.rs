//! Standard-library and user-defined method resolution.

use crate::ast::*;

use super::expr::const_int;
use super::index::{ty_impl_key, FuncInfo, ParamInfo};
use super::ty::{apply, named1, Ty};
use super::{Ck, Need};

impl Ck<'_> {
    // ============================================================================
    //  STDLIB & USER METHODS — built-in type methods, trait/inherent dispatch
    // ============================================================================

    fn iter_method(
        &mut self,
        elem: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "map" | "filter" | "sum" | "count" | "collect" | "any" | "all" | "enumerate"
            | "zip" | "fold" | "rev" => {
                self.reborrow(recv, Need::R);
            }
            _ => return None,
        }
        let ty = match name {
            "map" => {
                let ret = if self.expect_args(args, 1, span, name) {
                    let hint = Ty::Closure {
                        params: vec![elem.clone()],
                        ret: None,
                    };
                    match self.check_expr(&args[0], Some(&hint), Need::Own) {
                        Ty::Closure { ret: Some(t), .. } => *t,
                        _ => Ty::Unit,
                    }
                } else {
                    Ty::Unit
                };
                Ty::Iter(Box::new(ret))
            }
            "filter" | "any" | "all" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = Ty::Closure {
                        params: vec![elem.clone()],
                        ret: Some(Box::new(Ty::Bool)),
                    };
                    let got = self.check_expr(&args[0], Some(&hint), Need::Own);
                    if let Ty::Closure { ret: Some(t), .. } = &got {
                        self.unify(&Ty::Bool, t, args[0].span, name);
                    }
                }
                if name == "filter" {
                    Ty::Iter(Box::new(elem.clone()))
                } else {
                    Ty::Bool
                }
            }
            "sum" => {
                self.expect_args(args, 0, span, name);
                if !elem.numeric() {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("sum needs a number, found {}", elem.korr()),
                    );
                }
                elem.clone()
            }
            "count" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "collect" => {
                self.expect_args(args, 0, span, name);
                Ty::Vec(Box::new(elem.clone()))
            }
            "enumerate" => {
                self.expect_args(args, 0, span, name);
                Ty::Iter(Box::new(Ty::Tuple(vec![Ty::Int, elem.clone()])))
            }
            "zip" => {
                let other = if self.expect_args(args, 1, span, name) {
                    match self.check_expr(&args[0], None, Need::R) {
                        Ty::Iter(t) => *t,
                        Ty::Vec(t) => *t,
                        other => {
                            self.err(
                                args[0].span,
                                "E_TYPE",
                                format!("zip needs an iterator, found {}", other.korr()),
                            );
                            Ty::Unit
                        }
                    }
                } else {
                    Ty::Unit
                };
                Ty::Iter(Box::new(Ty::Tuple(vec![elem.clone(), other])))
            }
            "fold" => {
                if self.expect_args(args, 2, span, name) {
                    let init = self.check_expr(&args[0], None, Need::Own);
                    let hint = Ty::Closure {
                        params: vec![init.clone(), elem.clone()],
                        ret: None,
                    };
                    match self.check_expr(&args[1], Some(&hint), Need::Own) {
                        Ty::Closure { ret: Some(t), .. } => {
                            self.unify(&init, &t, args[1].span, name);
                            init
                        }
                        _ => init,
                    }
                } else {
                    Ty::Unit
                }
            }
            "rev" => {
                self.expect_args(args, 0, span, name);
                Ty::Iter(Box::new(elem.clone()))
            }
            _ => Ty::Unit,
        };
        Some(ty)
    }

    /// Routes method calls on built-in types (`Vec`, `String`, `HashMap`, `Option`, `Tcp*`, etc.).
    fn std_method(
        &mut self,
        base: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        if let Ty::Iter(elem) = base {
            return self.iter_method(elem, recv, name, args, span);
        }
        if let Ty::Vec(inner) = base {
            return self.vec_method(inner, recv, name, args, span);
        }
        if let Ty::Array(elem, _) = base {
            match name {
                "len" => {
                    self.reborrow(recv, Need::R);
                    self.expect_args(args, 0, span, name);
                    return Some(Ty::Int);
                }
                "as_ptr" => {
                    self.reborrow(recv, Need::R);
                    self.expect_args(args, 0, span, name);
                    return Some(Ty::Ptr {
                        mutable: false,
                        inner: Box::new((**elem).clone()),
                    });
                }
                "as_mut_ptr" => {
                    self.reborrow(recv, Need::W);
                    self.expect_args(args, 0, span, name);
                    return Some(Ty::Ptr {
                        mutable: true,
                        inner: Box::new((**elem).clone()),
                    });
                }
                _ => return None,
            }
        }
        if base == &Ty::String {
            return self.string_method(recv, name, args, span);
        }
        if base.numeric() {
            return self.num_method(base, recv, name, args, span);
        }
        if base == &Ty::Json {
            return self.json_method(recv, name, args, span);
        }
        if let Ty::Named { path, args: targs } = base {
            if path.len() == 1
                && path.last().map(String::as_str) == Some("HashMap")
                && targs.len() == 2
            {
                return self.map_method(&targs[0], &targs[1], recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("HashSet")
                && targs.len() == 1
            {
                return self.set_method(&targs[0], recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("Option")
                && targs.len() == 1
            {
                return self.option_method(&targs[0], recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("Handle")
                && targs.len() == 1
            {
                return self.handle_method(&targs[0], recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("Sender")
                && targs.len() == 1
            {
                return self.sender_method(&targs[0], recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("Receiver")
                && targs.len() == 1
            {
                return self.receiver_method(&targs[0], recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("TcpListener")
                && targs.is_empty()
            {
                return self.tcp_listener_method(recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("TcpStream")
                && targs.is_empty()
            {
                return self.tcp_stream_method(recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("UdpSocket")
                && targs.is_empty()
            {
                return self.udp_socket_method(recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("HttpResponse")
                && targs.is_empty()
            {
                return self.http_response_method(recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("HttpRequest")
                && targs.is_empty()
            {
                return self.http_request_method(recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("Child")
                && targs.is_empty()
            {
                return self.child_method(recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("Mutex")
                && targs.len() == 1
            {
                return self.mutex_method(&targs[0], recv, name, args, span);
            }
            if path.len() == 1
                && path.last().map(String::as_str) == Some("AtomicInt")
                && targs.is_empty()
            {
                return self.atomic_int_method(recv, name, args, span);
            }
        }
        if let Ty::Result(ok, err) = base {
            return self.result_method(ok, err, recv, name, args, span);
        }
        None
    }

    pub(super) fn expect_args(&mut self, args: &[Expr], n: usize, span: Span, name: &str) -> bool {
        if args.len() == n {
            return true;
        }
        self.err(span, "E_TYPE", format!("{name} takes {n} arguments"));
        false
    }

    fn vec_method(
        &mut self,
        inner: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        // Mutating methods (`push`, `insert`, etc.) check args first, then roll back temporary
        // read loans and take a `Need::W` loan on the receiver so `v.push(v.len())` works.
        let write = matches!(
            name,
            "push"
                | "insert"
                | "remove"
                | "pop"
                | "sort"
                | "sort_by"
                | "reverse"
                | "extend"
                | "clear"
                | "dedup"
                | "retain"
                | "as_mut_ptr"
        );
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "push" | "pop" | "len" | "is_empty" | "get" | "insert" | "remove" | "contains"
            | "sort" | "sort_by" | "reverse" | "extend" | "iter" | "join" | "first" | "last"
            | "clear" | "slice" | "dedup" | "retain" | "chunk" | "as_ptr" | "as_mut_ptr" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let ty = match name {
            "push" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *inner == Ty::Infer {
                        None
                    } else {
                        Some(inner)
                    };
                    let got = self.check_expr(&args[0], hint, Need::Own);
                    if *inner == Ty::Infer && got != Ty::Infer {
                        self.refine_local(recv, Ty::Vec(Box::new(got)));
                    } else if let Ty::Dyn(tr) = inner {
                        self.coerce_dyn(&args[0], &got, tr, args[0].span, Need::Own);
                    } else {
                        self.unify(inner, &got, args[0].span, name);
                    }
                }
                Ty::Unit
            }
            "pop" => {
                self.expect_args(args, 0, span, name);
                self.option_of(inner.clone())
            }
            "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "is_empty" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "join" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                if inner != &Ty::String {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("join needs Vec<String>, found Vec<{}>", inner.korr()),
                    );
                }
                Ty::String
            }
            "get" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                    if !self.index.is_copy(inner) && inner != &Ty::String {
                        self.err(
                            span,
                            "E_TYPE",
                            format!("get needs a copy element, found {}", inner.korr()),
                        );
                    }
                }
                self.option_of(inner.clone())
            }
            "insert" => {
                if self.expect_args(args, 2, span, name) {
                    let ix = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    let hint = if *inner == Ty::Infer {
                        None
                    } else {
                        Some(inner)
                    };
                    let got = self.check_expr(&args[1], hint, Need::Own);
                    self.unify(&Ty::Int, &ix, args[0].span, name);
                    if *inner == Ty::Infer && got != Ty::Infer {
                        self.refine_local(recv, Ty::Vec(Box::new(got)));
                    } else {
                        self.unify(inner, &got, args[1].span, name);
                    }
                }
                Ty::Unit
            }
            "remove" => {
                if self.expect_args(args, 1, span, name) {
                    let ix = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &ix, args[0].span, name);
                }
                inner.clone()
            }
            "contains" => {
                if self.expect_args(args, 1, span, name) {
                    if !matches!(
                        inner,
                        Ty::Int
                            | Ty::Long
                            | Ty::Uint
                            | Ty::Ulong
                            | Ty::Float
                            | Ty::Bool
                            | Ty::String
                    ) {
                        self.err(
                            span,
                            "E_TYPE",
                            format!("contains needs a primitive element, found {}", inner.korr()),
                        );
                    }
                    let got = self.check_expr(&args[0], Some(inner), Need::R);
                    self.unify(inner, &got, args[0].span, name);
                }
                Ty::Bool
            }
            "sort_by" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = Ty::Fn {
                        params: vec![inner.clone(), inner.clone()],
                        ret: Box::new(Ty::Int),
                    };
                    let got = self.check_expr(&args[0], Some(&hint), Need::Own);
                    self.unify(&hint, &got, args[0].span, name);
                }
                Ty::Unit
            }
            "sort" | "reverse" => {
                self.expect_args(args, 0, span, name);
                if !matches!(inner, Ty::Int | Ty::String) {
                    self.err(
                        span,
                        "E_TYPE",
                        format!(
                            "{name} needs int or String elements, found {}",
                            inner.korr()
                        ),
                    );
                }
                Ty::Unit
            }
            "iter" => {
                self.expect_args(args, 0, span, name);
                return Some(Ty::Iter(Box::new(inner.clone())));
            }
            "extend" => {
                if self.expect_args(args, 1, span, name) {
                    let want = Ty::Vec(Box::new(inner.clone()));
                    let got = self.check_expr(&args[0], Some(&want), Need::Own);
                    self.unify(&want, &got, args[0].span, name);
                }
                Ty::Unit
            }
            "first" | "last" => {
                self.expect_args(args, 0, span, name);
                if !self.index.is_copy(inner) && inner != &Ty::String {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("{name} needs a copy element, found {}", inner.korr()),
                    );
                }
                self.option_of(inner.clone())
            }
            "clear" => {
                self.expect_args(args, 0, span, name);
                Ty::Unit
            }
            "dedup" => {
                self.expect_args(args, 0, span, name);
                if *inner != Ty::Infer
                    && !matches!(
                        inner,
                        Ty::Int
                            | Ty::Long
                            | Ty::Uint
                            | Ty::Ulong
                            | Ty::Float
                            | Ty::Bool
                            | Ty::Byte
                            | Ty::String
                    )
                {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("dedup needs a primitive element, found {}", inner.korr()),
                    );
                }
                Ty::Unit
            }
            "retain" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = Ty::Fn {
                        params: vec![inner.clone()],
                        ret: Box::new(Ty::Bool),
                    };
                    let got = self.check_expr(&args[0], Some(&hint), Need::Own);
                    self.unify(&hint, &got, args[0].span, name);
                }
                Ty::Unit
            }
            "chunk" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Ty::Vec(Box::new(Ty::Vec(Box::new(inner.clone()))))
            }
            "slice" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    let b = self.check_expr(&args[1], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &a, args[0].span, name);
                    self.unify(&Ty::Int, &b, args[1].span, name);
                }
                Ty::Vec(Box::new(inner.clone()))
            }
            "as_ptr" => {
                self.expect_args(args, 0, span, name);
                Ty::Ptr {
                    mutable: false,
                    inner: Box::new(inner.clone()),
                }
            }
            "as_mut_ptr" => {
                self.expect_args(args, 0, span, name);
                Ty::Ptr {
                    mutable: true,
                    inner: Box::new(inner.clone()),
                }
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn string_method(&mut self, recv: &Expr, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        let write = name == "push_str";
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "len" | "is_empty" | "is_digit" | "is_alpha" | "trim" | "split" | "contains"
            | "starts_with" | "ends_with" | "replace" | "to_upper" | "to_lower" | "chars"
            | "parse_int" | "parse_float" | "push_str" | "lines" | "slice" | "index_of"
            | "repeat" | "bytes" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let one_str = |this: &mut Self| {
            if this.expect_args(args, 1, span, name) {
                let got = this.check_expr(&args[0], Some(&Ty::String), Need::R);
                this.unify(&Ty::String, &got, args[0].span, name);
            }
        };
        let ty = match name {
            "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "is_empty" | "is_digit" | "is_alpha" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "trim" | "to_upper" | "to_lower" => {
                self.expect_args(args, 0, span, name);
                Ty::String
            }
            "contains" | "starts_with" | "ends_with" => {
                one_str(self);
                Ty::Bool
            }
            "push_str" => {
                one_str(self);
                Ty::Unit
            }
            "split" | "lines" | "chars" => {
                if name != "lines" && name != "chars" {
                    one_str(self);
                } else {
                    self.expect_args(args, 0, span, name);
                }
                Ty::Vec(Box::new(Ty::String))
            }
            "replace" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::String
            }
            "parse_int" => {
                self.expect_args(args, 0, span, name);
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "parse_float" => {
                self.expect_args(args, 0, span, name);
                Ty::Result(Box::new(Ty::Float), Box::new(Ty::String))
            }
            "slice" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    let b = self.check_expr(&args[1], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &a, args[0].span, name);
                    self.unify(&Ty::Int, &b, args[1].span, name);
                }
                Ty::String
            }
            "index_of" => {
                one_str(self);
                self.option_of(Ty::Int)
            }
            "repeat" => {
                if self.expect_args(args, 1, span, name) {
                    let n = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &n, args[0].span, name);
                }
                Ty::String
            }
            "bytes" => {
                self.expect_args(args, 0, span, name);
                Ty::Vec(Box::new(Ty::Byte))
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn num_method(
        &mut self,
        base: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "abs" | "min" | "max" | "pow" | "sqrt" | "floor" | "ceil" | "round" | "sin" | "cos"
            | "tan" | "log" | "exp" | "clamp" => self.reborrow(recv, Need::R),
            _ => return None,
        }
        let ty = match name {
            "abs" => {
                self.expect_args(args, 0, span, name);
                if !matches!(base, Ty::Int | Ty::Long | Ty::Float) {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("abs needs a signed number, found {}", base.korr()),
                    );
                }
                base.clone()
            }
            "min" | "max" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(base), Need::Read);
                    self.unify(base, &got, args[0].span, name);
                }
                base.clone()
            }
            "pow" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                    if matches!(base, Ty::Int | Ty::Long | Ty::Uint | Ty::Ulong) {
                        if let Some(n) = const_int(&args[0]) {
                            if n < 0 {
                                self.err(
                                    args[0].span,
                                    "E_TYPE",
                                    "pow exponent must be >= 0".into(),
                                );
                            }
                        }
                    }
                }
                base.clone()
            }
            "sqrt" | "floor" | "ceil" | "round" | "sin" | "cos" | "tan" | "log" | "exp" => {
                self.expect_args(args, 0, span, name);
                if *base != Ty::Float {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("{name} needs float, found {}", base.korr()),
                    );
                }
                Ty::Float
            }
            "clamp" => {
                if self.expect_args(args, 2, span, name) {
                    let lo = self.check_expr(&args[0], Some(base), Need::Read);
                    self.unify(base, &lo, args[0].span, name);
                    let hi = self.check_expr(&args[1], Some(base), Need::Read);
                    self.unify(base, &hi, args[1].span, name);
                }
                base.clone()
            }
            _ => Ty::Unit,
        };
        Some(ty)
    }

    fn map_method(
        &mut self,
        key: &Ty,
        val: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        let write = matches!(name, "insert" | "remove" | "get_or_insert");
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "get" | "insert" | "remove" | "contains_key" | "len" | "values" | "keys"
            | "get_or_insert" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let ty = match name {
            "get" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *key == Ty::Infer { None } else { Some(key) };
                    let got = self.check_expr(&args[0], hint, Need::R);
                    if *key == Ty::Infer && got != Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![got, val.clone()],
                            },
                        );
                    } else {
                        self.unify(key, &got, args[0].span, name);
                    }
                }
                self.option_of(val.clone())
            }
            "insert" => {
                if self.expect_args(args, 2, span, name) {
                    let kh = if *key == Ty::Infer { None } else { Some(key) };
                    let vh = if *val == Ty::Infer { None } else { Some(val) };
                    let gk = self.check_expr(&args[0], kh, Need::Own);
                    let gv = self.check_expr(&args[1], vh, Need::Own);
                    let nk = if *key == Ty::Infer && gk != Ty::Infer {
                        gk.clone()
                    } else {
                        key.clone()
                    };
                    let nv = if *val == Ty::Infer && gv != Ty::Infer {
                        gv.clone()
                    } else {
                        val.clone()
                    };
                    if *key == Ty::Infer || *val == Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![nk, nv],
                            },
                        );
                    }
                    self.unify(key, &gk, args[0].span, name);
                    self.unify(val, &gv, args[1].span, name);
                }
                Ty::Unit
            }
            "remove" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *key == Ty::Infer { None } else { Some(key) };
                    let got = self.check_expr(&args[0], hint, Need::R);
                    if *key == Ty::Infer && got != Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![got, val.clone()],
                            },
                        );
                    } else {
                        self.unify(key, &got, args[0].span, name);
                    }
                }
                self.option_of(val.clone())
            }
            "contains_key" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *key == Ty::Infer { None } else { Some(key) };
                    let got = self.check_expr(&args[0], hint, Need::R);
                    if *key == Ty::Infer && got != Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![got, val.clone()],
                            },
                        );
                    } else {
                        self.unify(key, &got, args[0].span, name);
                    }
                }
                Ty::Bool
            }
            "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "keys" => {
                self.expect_args(args, 0, span, name);
                Ty::Vec(Box::new(key.clone()))
            }
            "values" => {
                self.expect_args(args, 0, span, name);
                if !self.index.is_copy(val) && val != &Ty::String {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("values needs a copy value, found {}", val.korr()),
                    );
                }
                Ty::Vec(Box::new(val.clone()))
            }
            "get_or_insert" => {
                let mut out_val = val.clone();
                if self.expect_args(args, 2, span, name) {
                    let kh = if *key == Ty::Infer { None } else { Some(key) };
                    let vh = if *val == Ty::Infer { None } else { Some(val) };
                    let gk = self.check_expr(&args[0], kh, Need::Own);
                    let gv = self.check_expr(&args[1], vh, Need::Own);
                    let nk = if *key == Ty::Infer && gk != Ty::Infer {
                        gk.clone()
                    } else {
                        key.clone()
                    };
                    let nv = if *val == Ty::Infer && gv != Ty::Infer {
                        gv.clone()
                    } else {
                        val.clone()
                    };
                    if *key == Ty::Infer || *val == Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashMap".into()],
                                args: vec![nk, nv.clone()],
                            },
                        );
                    }
                    self.unify(key, &gk, args[0].span, name);
                    self.unify(val, &gv, args[1].span, name);
                    out_val = nv;
                }
                out_val
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn option_method(
        &mut self,
        inner: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "unwrap_or" | "is_some" | "is_none" | "ok_or" => self.reborrow(recv, Need::R),
            _ => return None,
        }
        let ty = match name {
            "unwrap_or" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *inner == Ty::Infer {
                        None
                    } else {
                        Some(inner)
                    };
                    let got = self.check_expr(&args[0], hint, Need::Own);
                    self.unify(inner, &got, args[0].span, name);
                    if *inner == Ty::Infer {
                        got
                    } else {
                        inner.clone()
                    }
                } else {
                    inner.clone()
                }
            }
            "is_some" | "is_none" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "ok_or" => {
                let err = if self.expect_args(args, 1, span, name) {
                    self.check_expr(&args[0], None, Need::Own)
                } else {
                    Ty::String
                };
                Ty::Result(Box::new(inner.clone()), Box::new(err))
            }
            _ => Ty::Unit,
        };
        Some(ty)
    }

    fn result_method(
        &mut self,
        ok: &Ty,
        _err: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "unwrap_or" | "map_err" | "is_ok" | "is_err" => self.reborrow(recv, Need::R),
            _ => return None,
        }
        let ty = match name {
            "unwrap_or" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(ok), Need::Own);
                    self.unify(ok, &got, args[0].span, name);
                }
                ok.clone()
            }
            "map_err" => {
                let err = if self.expect_args(args, 1, span, name) {
                    self.check_expr(&args[0], None, Need::Own)
                } else {
                    Ty::String
                };
                Ty::Result(Box::new(ok.clone()), Box::new(err))
            }
            "is_ok" | "is_err" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            _ => Ty::Unit,
        };
        Some(ty)
    }

    fn set_method(
        &mut self,
        elem: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        let write = matches!(name, "insert" | "remove");
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "insert" | "remove" | "contains" | "len" | "is_empty" | "iter" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let ty = match name {
            "insert" | "remove" | "contains" => {
                if self.expect_args(args, 1, span, name) {
                    let hint = if *elem == Ty::Infer { None } else { Some(elem) };
                    let need = if name == "contains" {
                        Need::R
                    } else {
                        Need::Own
                    };
                    let got = self.check_expr(&args[0], hint, need);
                    if *elem == Ty::Infer && got != Ty::Infer {
                        self.refine_local(
                            recv,
                            Ty::Named {
                                path: vec!["HashSet".into()],
                                args: vec![got],
                            },
                        );
                    } else {
                        self.unify(elem, &got, args[0].span, name);
                    }
                }
                Ty::Bool
            }
            "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "is_empty" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "iter" => {
                self.expect_args(args, 0, span, name);
                return Some(Ty::Iter(Box::new(elem.clone())));
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    fn json_method(&mut self, recv: &Expr, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        let write = matches!(name, "set" | "push");
        let (r0, w0) = (self.loans_r.len(), self.loans_w.len());
        match name {
            "get" | "at" | "as_str" | "as_int" | "as_float" | "as_bool" | "is_null" | "len"
            | "set" | "push" => {
                if !write {
                    self.reborrow(recv, Need::R);
                }
            }
            _ => return None,
        }
        let ty = match name {
            "get" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Ty::Json
            }
            "at" => {
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Ty::Json
            }
            "as_str" => {
                self.expect_args(args, 0, span, name);
                Ty::String
            }
            "as_int" | "len" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "as_float" => {
                self.expect_args(args, 0, span, name);
                Ty::Float
            }
            "as_bool" | "is_null" => {
                self.expect_args(args, 0, span, name);
                Ty::Bool
            }
            "set" => {
                if self.expect_args(args, 2, span, name) {
                    let gk = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &gk, args[0].span, name);
                    let gv = self.check_expr(&args[1], Some(&Ty::Json), Need::Own);
                    self.unify(&Ty::Json, &gv, args[1].span, name);
                }
                Ty::Unit
            }
            "push" => {
                if self.expect_args(args, 1, span, name) {
                    let gv = self.check_expr(&args[0], Some(&Ty::Json), Need::Own);
                    self.unify(&Ty::Json, &gv, args[0].span, name);
                }
                Ty::Unit
            }
            _ => Ty::Unit,
        };
        if write {
            self.loans_r.truncate(r0);
            self.loans_w.truncate(w0);
            self.reborrow(recv, Need::W);
        }
        Some(ty)
    }

    pub(super) fn option_of(&self, inner: Ty) -> Ty {
        Ty::Named {
            path: vec!["Option".into()],
            args: vec![inner],
        }
    }

    fn handle_method(
        &mut self,
        inner: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        if name != "join" {
            return None;
        }
        self.reborrow(recv, Need::Own);
        self.expect_args(args, 0, span, name);
        Some(inner.clone())
    }

    fn sender_method(
        &mut self,
        elem: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        if name != "send" {
            return None;
        }
        self.reborrow(recv, Need::R);
        if self.expect_args(args, 1, span, name) {
            let hint = if *elem == Ty::Infer { None } else { Some(elem) };
            let got = self.check_expr(&args[0], hint, Need::Own);
            self.unify(elem, &got, args[0].span, name);
        }
        Some(Ty::Bool)
    }

    fn receiver_method(
        &mut self,
        elem: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "recv" | "try_recv" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(self.option_of(elem.clone()))
            }
            "recv_timeout" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Some(self.option_of(elem.clone()))
            }
            _ => None,
        }
    }

    fn tcp_listener_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "accept" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["TcpStream".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                ))
            }
            "local_addr" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
            }
            _ => None,
        }
    }

    fn tcp_stream_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "write" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            "read_line" | "read_all" | "peer_addr" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
            }
            "set_read_timeout" | "set_write_timeout" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            _ => None,
        }
    }

    fn udp_socket_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "local_addr" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
            }
            "send_to" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 2, span, name) {
                    let d = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &d, args[0].span, name);
                    let a = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[1].span, name);
                }
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            "recv_from" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(
                    Box::new(Ty::Tuple(vec![Ty::String, Ty::String])),
                    Box::new(Ty::String),
                ))
            }
            _ => None,
        }
    }

    fn http_response_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "status" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Int)
            }
            "body" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::String)
            }
            "header" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Some(self.option_of(Ty::String))
            }
            _ => None,
        }
    }

    fn http_request_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "method" | "path" | "query" | "body" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::String)
            }
            "header" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Some(self.option_of(Ty::String))
            }
            _ => None,
        }
    }

    fn child_method(&mut self, recv: &Expr, name: &str, args: &[Expr], span: Span) -> Option<Ty> {
        match name {
            "pid" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Int)
            }
            "wait" | "kill" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            "stdout_read" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Result(Box::new(Ty::String), Box::new(Ty::String)))
            }
            "stdin_write" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &got, args[0].span, name);
                }
                Some(Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)))
            }
            _ => None,
        }
    }

    fn mutex_method(
        &mut self,
        inner: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "lock_get" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                self.mark_clone_ty(inner);
                Some(inner.clone())
            }
            "lock_set" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(inner), Need::Own);
                    self.unify(inner, &got, args[0].span, name);
                }
                Some(Ty::Unit)
            }
            "clone" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(named1("Mutex", inner.clone()))
            }
            _ => None,
        }
    }

    fn atomic_int_method(
        &mut self,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Ty> {
        match name {
            "load" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Int)
            }
            "store" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Some(Ty::Unit)
            }
            "fetch_add" => {
                self.reborrow(recv, Need::R);
                if self.expect_args(args, 1, span, name) {
                    let got = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &got, args[0].span, name);
                }
                Some(Ty::Int)
            }
            "clone" => {
                self.reborrow(recv, Need::R);
                self.expect_args(args, 0, span, name);
                Some(Ty::Named {
                    path: vec!["AtomicInt".into()],
                    args: vec![],
                })
            }
            _ => None,
        }
    }

    /// Resolves a method call: stdlib types first, then bounded generic traits, then inherent `impl`s.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn check_method(
        &mut self,
        base: &Ty,
        recv: &Expr,
        name: &str,
        args: &[Expr],
        arg_names: &[Option<String>],
        span: Span,
        callee_id: u32,
        call_id: u32,
    ) -> Ty {
        if let Some(ty) = self.std_method(base, recv, name, args, span) {
            self.reject_named_args(arg_names, span);
            self.exprs.insert(callee_id, ty.clone());
            return ty;
        }
        if let Ty::Dyn(tr_name) = base {
            if let Some(tr) = self
                .index
                .traits
                .iter()
                .find(|t| t.path.last().map(String::as_str) == Some(tr_name.as_str()))
            {
                if let Some(m) = tr
                    .fns
                    .iter()
                    .find(|f| f.path.last().map(String::as_str) == Some(name))
                    .cloned()
                {
                    let self_mode = m.params.first().map(|p| p.mode).unwrap_or(Mode::R);
                    let need = match self_mode {
                        Mode::W => Need::W,
                        Mode::Own => Need::Own,
                        Mode::R => Need::R,
                    };
                    self.reborrow(recv, need);
                    let rest: Vec<ParamInfo> = m.params.iter().skip(1).cloned().collect();
                    let dummy = FuncInfo {
                        path: m.path.clone(),
                        generics: m.generics.clone(),
                        generic_bounds: m.generic_bounds.clone(),
                        params: rest,
                        ret: m.ret.clone(),
                        abi: None,
                        extern_paths: vec![],
                        is_trait: true,
                        test: false,
                        is_pub: false,
                        body: None,
                        fact: m.fact,
                    };
                    let ret = if let Some(resolved) =
                        self.resolve_call_args(&dummy, args, arg_names, span)
                    {
                        let subst = self.infer_call_resolved(&dummy, &resolved, span);
                        self.resolved_calls
                            .insert(call_id, resolved.into_iter().map(|(e, _)| e).collect());
                        apply(&m.ret, &subst)
                    } else {
                        m.ret.clone()
                    };
                    self.trait_calls.insert(call_id, m);
                    self.exprs.insert(callee_id, ret.clone());
                    return ret;
                }
            }
        }
        if let Ty::Param(tvar) = base {
            let bounds: Vec<String> = self
                .generic_bounds
                .iter()
                .find(|(n, _)| n == tvar)
                .map(|(_, bs)| bs.clone())
                .unwrap_or_default();
            for b in bounds {
                if let Some(tr) = self
                    .index
                    .traits
                    .iter()
                    .find(|t| t.path.last().map(String::as_str) == Some(b.as_str()))
                {
                    if let Some(m) = tr
                        .fns
                        .iter()
                        .find(|f| f.path.last().map(String::as_str) == Some(name))
                        .cloned()
                    {
                        let self_mode = m.params.first().map(|p| p.mode).unwrap_or(Mode::R);
                        let need = match self_mode {
                            Mode::W => Need::W,
                            Mode::Own => Need::Own,
                            Mode::R => Need::R,
                        };
                        self.reborrow(recv, need);
                        let rest: Vec<ParamInfo> = m.params.iter().skip(1).cloned().collect();
                        let dummy = FuncInfo {
                            path: m.path.clone(),
                            generics: m.generics.clone(),
                            generic_bounds: m.generic_bounds.clone(),
                            params: rest,
                            ret: m.ret.clone(),
                            abi: None,
                            extern_paths: vec![],
                            is_trait: true,
                            test: false,
                            is_pub: false,
                            body: None,
                            fact: m.fact,
                        };
                        let ret = if let Some(resolved) =
                            self.resolve_call_args(&dummy, args, arg_names, span)
                        {
                            let subst = self.infer_call_resolved(&dummy, &resolved, span);
                            self.resolved_calls
                                .insert(call_id, resolved.into_iter().map(|(e, _)| e).collect());
                            apply(&m.ret, &subst)
                        } else {
                            m.ret.clone()
                        };
                        self.trait_calls.insert(call_id, m);
                        self.exprs.insert(callee_id, ret.clone());
                        return ret;
                    }
                }
            }
        }
        if let Ty::Named { .. }
        | Ty::Int
        | Ty::Long
        | Ty::Uint
        | Ty::Ulong
        | Ty::Byte
        | Ty::Bool
        | Ty::Float
        | Ty::String = base
        {
            let tname = ty_impl_key(base);
            if let Some(func) = self
                .index
                .funcs
                .iter()
                .find(|f| {
                    f.path.len() >= 2
                        && match base {
                            Ty::Named { path, .. } => f.path[..f.path.len() - 1] == *path,
                            _ => f.path[f.path.len() - 2] == tname,
                        }
                        && f.path.last().map(String::as_str) == Some(name)
                })
                .cloned()
            {
                let self_mode = func.params.first().map(|p| p.mode).unwrap_or(Mode::R);
                let need = match self_mode {
                    Mode::W => Need::W,
                    Mode::Own => Need::Own,
                    Mode::R => Need::R,
                };
                self.reborrow(recv, need);
                let rest: Vec<ParamInfo> = func.params.iter().skip(1).cloned().collect();
                let dummy = FuncInfo {
                    path: func.path.clone(),
                    generics: func.generics.clone(),
                    generic_bounds: func.generic_bounds.clone(),
                    params: rest,
                    ret: func.ret.clone(),
                    abi: None,
                    extern_paths: vec![],
                    is_trait: func.is_trait,
                    test: false,
                    is_pub: func.is_pub,
                    body: None,
                    fact: func.fact,
                };
                let ret =
                    if let Some(resolved) = self.resolve_call_args(&dummy, args, arg_names, span) {
                        let subst = self.infer_call_resolved(&dummy, &resolved, span);
                        self.resolved_calls
                            .insert(call_id, resolved.into_iter().map(|(e, _)| e).collect());
                        apply(&func.ret, &subst)
                    } else {
                        func.ret.clone()
                    };
                self.exprs.insert(callee_id, ret.clone());
                return ret;
            }
        }
        let guess = self.nearest_method(base, name);
        self.err_fix(span, "E_UNDEF", format!("no method {name}"), guess);
        Ty::Unit
    }
}
