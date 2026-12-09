//! Prelude built-in functions, concurrency (`spawn`/`channel`/`par_map`), and bitwise intrinsics.

use crate::ast::*;

use super::ty::{channel_ty, named1, named_arg, Ty};
use super::{Ck, Need};

impl Ck<'_> {
    // ============================================================================
    //  BUILTINS, CONCURRENCY & CLOSURES — runtime intrinsics, spawn/channel, lambdas
    // ============================================================================

    /// Typechecks Korr's built-in prelude functions (I/O, fs, JSON, net, bitwise, etc.).
    pub(super) fn builtin_call(
        &mut self,
        name: &str,
        args: &[Expr],
        callee_id: u32,
        span: Span,
    ) -> Ty {
        let ty = match name {
            "println" | "print" | "eprintln" => {
                for a in args {
                    let t = self.check_expr(a, None, Need::R);
                    if !self.is_displayable(&t) {
                        self.err(
                            a.span,
                            "E_TYPE",
                            format!("{name} expects scalar or String, found {}", t.korr()),
                        );
                    } else {
                        self.mark_display_ty(&t);
                    }
                }
                Ty::Unit
            }
            "arg" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &t, a.span, "arg");
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "read_string" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, a.span, "read_string");
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "words" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, a.span, "words");
                }
                Ty::Vec(Box::new(Ty::String))
            }
            "to_string" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], None, Need::R);
                    if !self.is_displayable(&t) {
                        self.err(
                            args[0].span,
                            "E_TYPE",
                            format!("to_string expects scalar or String, found {}", t.korr()),
                        );
                    } else {
                        self.mark_display_ty(&t);
                    }
                }
                Ty::String
            }
            "write_string" => {
                if args.len() >= 2 {
                    let p = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    let t = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &p, args[0].span, "write_string");
                    self.unify(&Ty::String, &t, args[1].span, "write_string");
                } else {
                    self.err(span, "E_TYPE", "write_string takes two arguments".into());
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "read_line" => {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "read_line takes no arguments".into());
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "exit" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &t, a.span, "exit");
                }
                Ty::Never
            }
            "args" => {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "args takes no arguments".into());
                }
                Ty::Vec(Box::new(Ty::String))
            }
            "env" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                self.option_of(Ty::String)
            }
            "read_bytes" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::Vec(Box::new(Ty::Byte))), Box::new(Ty::String))
            }
            "write_bytes" => {
                if self.expect_args(args, 2, span, name) {
                    let p = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    let want = Ty::Vec(Box::new(Ty::Byte));
                    let b = self.check_expr(&args[1], Some(&want), Need::R);
                    self.unify(&Ty::String, &p, args[0].span, name);
                    self.unify(&want, &b, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "exists" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Bool
            }
            "list_dir" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Vec(Box::new(Ty::String))),
                    Box::new(Ty::String),
                )
            }
            "mkdir" | "remove_file" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "cwd" => {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "cwd takes no arguments".into());
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "time_ms" => {
                if !args.is_empty() {
                    self.err(span, "E_TYPE", "time_ms takes no arguments".into());
                }
                Ty::Long
            }
            "sleep_ms" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &t, args[0].span, name);
                }
                Ty::Unit
            }
            "exec" => {
                if self.expect_args(args, 2, span, name) {
                    let cmd = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &cmd, args[0].span, name);
                    let want = Ty::Vec(Box::new(Ty::String));
                    let got = self.check_expr(&args[1], Some(&want), Need::R);
                    self.unify(&want, &got, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "bit_and" | "bit_or" => self.check_bit_binop(name, args, span),
            "bit_not" => {
                let t = if self.expect_args(args, 1, span, name) {
                    self.check_expr(&args[0], None, Need::Read)
                } else {
                    Ty::Int
                };
                if !t.integer() {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("expected integer, found {}", t.korr()),
                    );
                }
                t
            }
            "json_parse" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::Json), Box::new(Ty::String))
            }
            "json_stringify" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::Json), Need::R);
                    self.unify(&Ty::Json, &t, args[0].span, name);
                }
                Ty::String
            }
            "tcp_listen" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["TcpListener".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "tcp_connect" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["TcpStream".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "udp_bind" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["UdpSocket".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "walk_dir" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Vec(Box::new(Ty::String))),
                    Box::new(Ty::String),
                )
            }
            "temp_dir" => {
                self.expect_args(args, 0, span, name);
                Ty::String
            }
            "is_dir" | "is_file" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Bool
            }
            "remove_dir_all" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "stdin_read_all" => {
                self.expect_args(args, 0, span, name);
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "env_vars" => {
                self.expect_args(args, 0, span, name);
                Ty::Named {
                    path: vec!["HashMap".into()],
                    args: vec![Ty::String, Ty::String],
                }
            }
            "http_get" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "http_post" => {
                if self.expect_args(args, 2, span, name) {
                    let u = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &u, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "http_request" => {
                if self.expect_args(args, 4, span, name) {
                    let m = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &m, args[0].span, name);
                    let u = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &u, args[1].span, name);
                    let b = self.check_expr(&args[2], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[2].span, name);
                    let h_want = Ty::Named {
                        path: vec!["HashMap".into()],
                        args: vec![Ty::String, Ty::String],
                    };
                    let h = self.check_expr(&args[3], Some(&h_want), Need::R);
                    self.unify(&h_want, &h, args[3].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["HttpResponse".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "path_join" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::String
            }
            "path_parent" | "path_basename" | "path_ext" | "sha256" | "base64_encode" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::String
            }
            "copy_file" | "rename_file" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "env_set" => {
                if self.expect_args(args, 2, span, name) {
                    let k = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &k, args[0].span, name);
                    let v = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &v, args[1].span, name);
                }
                Ty::Unit
            }
            "hex_encode" => {
                if self.expect_args(args, 1, span, name) {
                    let want = Ty::Vec(Box::new(Ty::Byte));
                    let got = self.check_expr(&args[0], Some(&want), Need::R);
                    self.unify(&want, &got, args[0].span, name);
                }
                Ty::String
            }
            "base64_decode" => {
                if self.expect_args(args, 1, span, name) {
                    let t = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &t, args[0].span, name);
                }
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String))
            }
            "rand_int" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &b, args[1].span, name);
                }
                Ty::Int
            }
            "now_iso" => {
                self.expect_args(args, 0, span, name);
                Ty::String
            }
            "cpu_count" => {
                self.expect_args(args, 0, span, name);
                Ty::Int
            }
            "glob_match" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                Ty::Bool
            }
            "regex_find" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let b = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &b, args[1].span, name);
                }
                self.option_of(Ty::String)
            }
            "spawn_process" => {
                if self.expect_args(args, 2, span, name) {
                    let c = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &c, args[0].span, name);
                    let v_want = Ty::Vec(Box::new(Ty::String));
                    let v = self.check_expr(&args[1], Some(&v_want), Need::R);
                    self.unify(&v_want, &v, args[1].span, name);
                }
                Ty::Result(
                    Box::new(Ty::Named {
                        path: vec!["Child".into()],
                        args: vec![],
                    }),
                    Box::new(Ty::String),
                )
            }
            "http_serve" => {
                if self.expect_args(args, 2, span, name) {
                    let a = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &a, args[0].span, name);
                    let req_ty = Ty::Named {
                        path: vec!["HttpRequest".into()],
                        args: vec![],
                    };
                    let resp_ty = Ty::Named {
                        path: vec!["HttpResponse".into()],
                        args: vec![],
                    };
                    let want_fn = Ty::Fn {
                        params: vec![req_ty],
                        ret: Box::new(resp_ty),
                    };
                    let got = self.check_expr(&args[1], Some(&want_fn), Need::Own);
                    self.unify(&want_fn, &got, args[1].span, name);
                }
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String))
            }
            "flag_str" => {
                if self.expect_args(args, 2, span, name) {
                    let n = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &n, args[0].span, name);
                    let d = self.check_expr(&args[1], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &d, args[1].span, name);
                }
                Ty::String
            }
            "flag_int" => {
                if self.expect_args(args, 2, span, name) {
                    let n = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &n, args[0].span, name);
                    let d = self.check_expr(&args[1], Some(&Ty::Int), Need::Read);
                    self.unify(&Ty::Int, &d, args[1].span, name);
                }
                Ty::Int
            }
            "flag_bool" => {
                if self.expect_args(args, 1, span, name) {
                    let n = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &n, args[0].span, name);
                }
                Ty::Bool
            }
            "log_info" | "log_warn" | "log_err" => {
                if self.expect_args(args, 1, span, name) {
                    let m = self.check_expr(&args[0], Some(&Ty::String), Need::R);
                    self.unify(&Ty::String, &m, args[0].span, name);
                }
                Ty::Unit
            }
            "keys" => {
                if let Some(a) = args.first() {
                    let t = self.check_expr(a, None, Need::R);
                    match &t {
                        Ty::Named { path, args }
                            if path.last().map(String::as_str) == Some("HashMap")
                                && args.len() == 2
                                && args[0] == Ty::String
                                && args[1] == Ty::Int =>
                        {
                            Ty::Vec(Box::new(Ty::String))
                        }
                        other => {
                            self.err(
                                a.span,
                                "E_TYPE",
                                format!("keys expects HashMap, found {}", other.korr()),
                            );
                            Ty::Vec(Box::new(Ty::String))
                        }
                    }
                } else {
                    self.err(span, "E_TYPE", "keys takes one argument".into());
                    Ty::Vec(Box::new(Ty::String))
                }
            }
            _ => Ty::Unit,
        };
        self.exprs.insert(callee_id, ty.clone());
        ty
    }

    pub(super) fn builtin_spawn(&mut self, args: &[Expr], callee_id: u32, span: Span) -> Ty {
        let ret = if self.expect_args(args, 1, span, "spawn") {
            self.spawn_ret(&args[0])
        } else {
            Ty::Unit
        };
        let ty = named1("Handle", ret);
        self.exprs.insert(callee_id, ty.clone());
        ty
    }

    pub(super) fn builtin_par_map(
        &mut self,
        args: &[Expr],
        expected: Option<&Ty>,
        callee_id: u32,
        span: Span,
    ) -> Ty {
        let out_elem = if self.expect_args(args, 2, span, "par_map") {
            let xs_ty = self.check_expr(&args[0], None, Need::R);
            let elem_ty = match xs_ty {
                Ty::Vec(t) => *t,
                Ty::Never => Ty::Never,
                other => {
                    self.err(
                        args[0].span,
                        "E_TYPE",
                        format!("par_map expects Vec<T>, found {}", other.korr()),
                    );
                    Ty::Unit
                }
            };
            let hint = match expected {
                Some(Ty::Vec(want_u)) => Ty::Fn {
                    params: vec![elem_ty.clone()],
                    ret: want_u.clone(),
                },
                _ => Ty::Closure {
                    params: vec![elem_ty.clone()],
                    ret: None,
                },
            };
            let f_ty = self.check_expr(&args[1], Some(&hint), Need::Own);
            match f_ty {
                Ty::Fn { params, ret } => {
                    if params.len() != 1 {
                        self.err(
                            args[1].span,
                            "E_TYPE",
                            format!(
                                "par_map callback expects 1 argument, found {}",
                                params.len()
                            ),
                        );
                    } else {
                        self.unify(&elem_ty, &params[0], args[1].span, "par_map");
                    }
                    *ret
                }
                Ty::Closure { params, ret } => {
                    if params.len() != 1 {
                        self.err(
                            args[1].span,
                            "E_TYPE",
                            format!(
                                "par_map callback expects 1 argument, found {}",
                                params.len()
                            ),
                        );
                    } else {
                        self.unify(&elem_ty, &params[0], args[1].span, "par_map");
                    }
                    ret.map(|r| *r).unwrap_or(Ty::Unit)
                }
                other => {
                    self.err(
                        args[1].span,
                        "E_TYPE",
                        format!("expected fn({}) U, found {}", elem_ty.korr(), other.korr()),
                    );
                    Ty::Unit
                }
            }
        } else {
            Ty::Unit
        };
        let ret = Ty::Vec(Box::new(out_elem));
        self.exprs.insert(callee_id, ret.clone());
        ret
    }

    fn spawn_ret(&mut self, arg: &Expr) -> Ty {
        let got = self.check_expr(
            arg,
            Some(&Ty::Fn {
                params: vec![],
                ret: Box::new(Ty::Infer),
            }),
            Need::Own,
        );
        match got {
            Ty::Fn { params, ret } if params.is_empty() => *ret,
            Ty::Closure {
                params,
                ret: Some(ret),
            } if params.is_empty() => *ret,
            other => {
                self.err(
                    arg.span,
                    "E_TYPE",
                    format!("expected fn() T, found {}", other.korr()),
                );
                Ty::Unit
            }
        }
    }

    /// `channel<T>()` or `let (tx, rx): (Sender<T>, Receiver<T>) = channel()` — either side can supply `T`.
    pub(super) fn builtin_channel(
        &mut self,
        seg: &Seg,
        args: &[Expr],
        expected: Option<&Ty>,
        callee_id: u32,
        span: Span,
    ) -> Ty {
        if !args.is_empty() {
            self.err(span, "E_TYPE", "channel takes no arguments".into());
        }
        let explicit = self.channel_explicit(seg, span);
        let inferred = self.channel_expected(expected, span);
        let inner = match (explicit, inferred) {
            (Some(t), Some(u)) => {
                if !Self::ty_matches(&t, &u) {
                    self.err(
                        span,
                        "E_TYPE",
                        format!("expected {}, found {}", u.korr(), t.korr()),
                    );
                }
                if t == Ty::Infer {
                    u
                } else {
                    t
                }
            }
            (Some(t), None) | (None, Some(t)) => t,
            (None, None) => Ty::Infer,
        };
        let ty = channel_ty(inner);
        self.exprs.insert(callee_id, ty.clone());
        ty
    }

    fn channel_explicit(&mut self, seg: &Seg, span: Span) -> Option<Ty> {
        if seg.tys.is_empty() {
            return None;
        }
        if seg.tys.len() != 1 {
            self.err(span, "E_TYPE", "channel takes one type argument".into());
            return None;
        }
        Some(
            self.index
                .scoped_ty(&seg.tys[0], &self.generics, &self.mod_path),
        )
    }

    fn channel_expected(&mut self, expected: Option<&Ty>, span: Span) -> Option<Ty> {
        let expected = expected?;
        if matches!(expected, Ty::Unit | Ty::Infer) {
            return None;
        }
        let Ty::Tuple(parts) = expected else {
            self.err(
                span,
                "E_TYPE",
                format!(
                    "expected (Sender<T>, Receiver<T>), found {}",
                    expected.korr()
                ),
            );
            return None;
        };
        if parts.len() != 2 {
            self.err(span, "E_TYPE", "expected (Sender<T>, Receiver<T>)".into());
            return None;
        }
        let (Some(t), Some(u)) = (
            named_arg(&parts[0], "Sender"),
            named_arg(&parts[1], "Receiver"),
        ) else {
            self.err(span, "E_TYPE", "expected (Sender<T>, Receiver<T>)".into());
            return None;
        };
        if !Self::ty_matches(&t, &u) {
            self.err(
                span,
                "E_TYPE",
                format!("channel type {} does not match {}", t.korr(), u.korr()),
            );
        }
        Some(if t == Ty::Infer { u } else { t })
    }

    fn check_bit_binop(&mut self, name: &str, args: &[Expr], span: Span) -> Ty {
        if !self.expect_args(args, 2, span, name) {
            return Ty::Int;
        }
        let a = self.check_expr(&args[0], None, Need::Read);
        let b = self.check_expr(&args[1], Some(&a), Need::Read);
        if !a.integer() {
            self.err(
                args[0].span,
                "E_TYPE",
                format!("expected integer, found {}", a.korr()),
            );
        }
        if a != b && b != Ty::Never {
            self.err(
                args[1].span,
                "E_TYPE",
                format!("expected {}, found {}", a.korr(), b.korr()),
            );
        }
        a
    }
}
