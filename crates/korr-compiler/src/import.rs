//! Conservative, syntax-directed Rust import for reviewed training pairs.
//!
//! This is deliberately not a Rust type checker. Unsupported constructs fail
//! closed instead of being copied as plausible but semantically different Korr.

use proc_macro2::Span;
use quote::ToTokens;
use syn::{punctuated::Punctuated, spanned::Spanned, Token};

mod source;

/// Import failures refer to the original Rust source (one-based coordinates).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportDiagnostic {
    pub line: usize,
    pub col: usize,
    pub code: &'static str,
    pub message: String,
}

type Result<T> = std::result::Result<T, ImportDiagnostic>;

fn unsupported(span: Span, message: impl Into<String>) -> ImportDiagnostic {
    let at = span.start();
    ImportDiagnostic {
        line: at.line.max(1),
        col: at.column + 1,
        code: "E_IMPORT",
        message: message.into(),
    }
}

/// Convert a self-contained Rust source file into checked Korr source.
///
/// The result is atomic: unsupported syntax or a failed Korr check returns
/// diagnostics, never a partial translation. Rust must already be valid; callers
/// building training data must compile and compare both programs independently.
/// In particular this API cannot prove Rust name resolution or trait semantics.
/// All comments and documentation are omitted. Only `#[test]` is accepted as a
/// semantic attribute. Lifetime-bearing storage and platform-sized integers are
/// rejected because Korr cannot faithfully represent their contracts.
pub fn import_rust(source: &str) -> std::result::Result<String, Vec<ImportDiagnostic>> {
    self::source::check_nesting(source).map_err(|error| vec![error])?;
    let file = syn::parse_file(source)
        .map_err(|error| vec![unsupported(error.span(), format!("invalid Rust: {error}"))])?;
    attributes(&file.attrs, false).map_err(|error| vec![error])?;
    let mut converter = Converter::default();
    let mut errors = Vec::new();
    for item in &file.items {
        if let Err(error) = converter.item(item) {
            errors.push(error);
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let checked = crate::check::check_source(&converter.output, &|_| None);
    if !checked.errors.is_empty() {
        return Err(checked
            .errors
            .iter()
            .map(|error| {
                let origin = converter
                    .origins
                    .get(error.line.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or_else(Span::call_site)
                    .start();
                ImportDiagnostic {
                    line: origin.line.max(1),
                    col: origin.column + 1,
                    code: "E_IMPORT_CHECK",
                    message: format!(
                        "converted Korr {}:{}: {}: {}",
                        error.line, error.col, error.code, error.message
                    ),
                }
            })
            .collect());
    }
    Ok(converter.output)
}

fn attributes(attrs: &[syn::Attribute], test: bool) -> Result<bool> {
    let mut is_test = false;
    for attr in attrs {
        if attr.path().is_ident("doc") {
            continue;
        }
        if test && attr.path().is_ident("test") && matches!(attr.meta, syn::Meta::Path(_)) {
            is_test = true;
        } else {
            return Err(unsupported(
                attr.span(),
                "attribute cannot be preserved; expand or remove it explicitly",
            ));
        }
    }
    Ok(is_test)
}

fn visibility(vis: &syn::Visibility) -> Result<&'static str> {
    match vis {
        syn::Visibility::Inherited => Ok(""),
        syn::Visibility::Public(_) => Ok("pub "),
        _ => Err(unsupported(
            vis.span(),
            "restricted visibility is unsupported",
        )),
    }
}

fn ident(ident: &syn::Ident) -> Result<String> {
    let name = ident.to_string();
    if name.starts_with("r#")
        || matches!(
            name.as_str(),
            "r" | "w"
                | "own"
                | "int"
                | "long"
                | "uint"
                | "ulong"
                | "byte"
                | "float"
                | "defer"
                | "select"
                | "timeout"
        )
    {
        Err(unsupported(
            ident.span(),
            format!("identifier {name} conflicts with Korr syntax"),
        ))
    } else {
        Ok(name)
    }
}

fn binding_ident(name: &syn::Ident) -> Result<String> {
    if !crate::check::builtin_hover(&name.to_string()).is_empty() {
        return Err(unsupported(
            name.span(),
            "binding shadows a Korr builtin; rename it explicitly",
        ));
    }
    ident(name)
}

fn generics(generics: &syn::Generics, bounded: bool) -> Result<String> {
    if generics.where_clause.is_some() {
        return Err(unsupported(
            generics.span(),
            "where clauses are unsupported; use inline type bounds",
        ));
    }
    let mut params = Vec::new();
    for param in &generics.params {
        let syn::GenericParam::Type(param) = param else {
            return Err(unsupported(
                param.span(),
                "lifetime and const generics are unsupported",
            ));
        };
        attributes(&param.attrs, false)?;
        if param.default.is_some() || (!bounded && !param.bounds.is_empty()) {
            return Err(unsupported(
                param.span(),
                "default or declaration type bounds are unsupported here",
            ));
        }
        let mut name = ident(&param.ident)?;
        if !param.bounds.is_empty() {
            let mut bounds = Vec::new();
            for bound in &param.bounds {
                let syn::TypeParamBound::Trait(bound) = bound else {
                    return Err(unsupported(bound.span(), "lifetime bound is unsupported"));
                };
                if bound.lifetimes.is_some()
                    || !matches!(bound.modifier, syn::TraitBoundModifier::None)
                    || bound.path.segments.len() != 1
                    || !matches!(bound.path.segments[0].arguments, syn::PathArguments::None)
                {
                    return Err(unsupported(
                        bound.span(),
                        "only simple trait bounds are supported",
                    ));
                }
                bounds.push(ident(&bound.path.segments[0].ident)?);
            }
            name.push_str(": ");
            name.push_str(&bounds.join(" + "));
        }
        params.push(name);
    }
    Ok(if params.is_empty() {
        String::new()
    } else {
        format!("<{}>", params.join(", "))
    })
}

fn path(path: &syn::Path) -> Result<String> {
    if path.leading_colon.is_some() {
        return Err(unsupported(path.span(), "absolute paths are unsupported"));
    }
    let mut parts = Vec::new();
    for part in &path.segments {
        let mut name = ident(&part.ident)?;
        match &part.arguments {
            syn::PathArguments::None => {}
            syn::PathArguments::AngleBracketed(args) => {
                let types = args
                    .args
                    .iter()
                    .map(|arg| match arg {
                        syn::GenericArgument::Type(ty) => ty_name(ty),
                        _ => Err(unsupported(arg.span(), "only type arguments are supported")),
                    })
                    .collect::<Result<Vec<_>>>()?;
                name.push_str(&format!("<{}>", types.join(", ")));
            }
            _ => {
                return Err(unsupported(
                    part.span(),
                    "parenthesized path arguments are unsupported",
                ))
            }
        }
        parts.push(name);
    }
    Ok(parts.join("::"))
}

fn ty_name(ty: &syn::Type) -> Result<String> {
    match ty {
        syn::Type::Path(ty) if ty.qself.is_none() => {
            if ty.path.segments.len() == 1 {
                let segment = &ty.path.segments[0];
                let name = segment.ident.to_string();
                let mapped = match name.as_str() {
                    "i32" => Some("int"),
                    "i64" => Some("long"),
                    "u8" => Some("byte"),
                    "u32" => Some("uint"),
                    "u64" => Some("ulong"),
                    "f64" => Some("float"),
                    "usize" | "isize" | "i8" | "i16" | "u16" | "i128" | "u128" | "f32" | "char"
                    | "str" => {
                        return Err(unsupported(
                            ty.span(),
                            format!("Rust type {name} has no exact Korr value representation"),
                        ))
                    }
                    _ => None,
                };
                if let Some(mapped) = mapped {
                    return Ok(mapped.into());
                }
                if name == "Result" {
                    if let syn::PathArguments::AngleBracketed(args) = &segment.arguments {
                        if args.args.len() == 2 {
                            let mut args = args.args.iter();
                            if let (
                                Some(syn::GenericArgument::Type(ok)),
                                Some(syn::GenericArgument::Type(err)),
                            ) = (args.next(), args.next())
                            {
                                return Ok(format!("{}!{}", ty_name(ok)?, ty_name(err)?));
                            }
                        }
                    }
                }
            }
            path(&ty.path)
        }
        syn::Type::Tuple(tuple) => {
            let mut members = tuple
                .elems
                .iter()
                .map(ty_name)
                .collect::<Result<Vec<_>>>()?
                .join(", ");
            if tuple.elems.len() == 1 {
                members.push(',');
            }
            Ok(format!("({members})"))
        }
        syn::Type::Array(array) => {
            let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Int(len),
                ..
            }) = &array.len
            else {
                return Err(unsupported(
                    array.len.span(),
                    "array length must be a literal",
                ));
            };
            if !len.suffix().is_empty() {
                return Err(unsupported(
                    len.span(),
                    "array length suffix is unsupported",
                ));
            }
            Ok(format!(
                "[{}; {}]",
                ty_name(&array.elem)?,
                len.base10_digits()
            ))
        }
        syn::Type::Paren(ty) => ty_name(&ty.elem),
        _ => Err(unsupported(
            ty.span(),
            "type cannot be represented faithfully in Korr",
        )),
    }
}

fn item_span(item: &syn::Item) -> Span {
    match item {
        syn::Item::Fn(item) => item.sig.fn_token.span,
        syn::Item::Struct(item) => item.struct_token.span,
        syn::Item::Enum(item) => item.enum_token.span,
        syn::Item::Impl(item) => item.impl_token.span,
        syn::Item::Mod(item) => item.mod_token.span,
        syn::Item::Const(item) => item.const_token.span,
        _ => Span::call_site(),
    }
}

// syn's blanket Spanned implementation renders entire syntax trees. Read a
// node's own token instead: a diagnostic must not recurse through hostile input.
fn expr_span(expr: &syn::Expr) -> Span {
    match expr {
        syn::Expr::Binary(expr) => expr.op.span(),
        syn::Expr::Call(expr) => expr.paren_token.span.open(),
        syn::Expr::MethodCall(expr) => expr.method.span(),
        syn::Expr::Field(expr) => expr.dot_token.span,
        syn::Expr::Index(expr) => expr.bracket_token.span.open(),
        syn::Expr::Paren(expr) => expr.paren_token.span.open(),
        syn::Expr::Tuple(expr) => expr.paren_token.span.open(),
        syn::Expr::Array(expr) => expr.bracket_token.span.open(),
        syn::Expr::Repeat(expr) => expr.bracket_token.span.open(),
        syn::Expr::Unary(expr) => expr.op.span(),
        syn::Expr::If(expr) => expr.if_token.span,
        syn::Expr::Match(expr) => expr.match_token.span,
        syn::Expr::Loop(expr) => expr.loop_token.span,
        syn::Expr::While(expr) => expr.while_token.span,
        syn::Expr::ForLoop(expr) => expr.for_token.span,
        syn::Expr::Block(expr) => expr.block.brace_token.span.open(),
        syn::Expr::Return(expr) => expr.return_token.span,
        syn::Expr::Break(expr) => expr.break_token.span,
        syn::Expr::Continue(expr) => expr.continue_token.span,
        syn::Expr::Cast(expr) => expr.as_token.span,
        syn::Expr::Try(expr) => expr.question_token.span,
        syn::Expr::Struct(expr) => expr.brace_token.span.open(),
        syn::Expr::Reference(expr) => expr.and_token.span,
        syn::Expr::Closure(expr) => expr.or1_token.span,
        syn::Expr::Path(expr) => expr
            .path
            .segments
            .first()
            .map(|segment| segment.ident.span())
            .unwrap_or_else(Span::call_site),
        syn::Expr::Lit(expr) => expr.lit.span(),
        _ => Span::call_site(),
    }
}

#[derive(Default)]
struct Converter {
    output: String,
    level: usize,
    // Dereferencing signature loans is implicit in Korr; no general references.
    loans: Vec<String>,
    origin: Option<Span>,
    origins: Vec<Span>,
    expression_depth: std::cell::Cell<u32>,
}

impl Converter {
    fn line(&mut self, text: impl AsRef<str>) {
        self.origins
            .push(self.origin.unwrap_or_else(Span::call_site));
        self.output.push_str(&"  ".repeat(self.level));
        self.output.push_str(text.as_ref());
        self.output.push('\n');
    }

    fn item(&mut self, item: &syn::Item) -> Result<()> {
        self.origin = Some(item_span(item));
        match item {
            syn::Item::Fn(item) => {
                binding_ident(&item.sig.ident)?;
                let test = attributes(&item.attrs, true)?;
                self.function(&item.sig, &item.vis, Some(&item.block), test)
            }
            syn::Item::Struct(item) => {
                attributes(&item.attrs, false)?;
                let header = format!(
                    "{}struct {}{}",
                    visibility(&item.vis)?,
                    ident(&item.ident)?,
                    generics(&item.generics, false)?
                );
                let syn::Fields::Named(fields) = &item.fields else {
                    return Err(unsupported(
                        item.span(),
                        "only named-field structs are supported",
                    ));
                };
                if fields.named.is_empty() {
                    return Err(unsupported(item.span(), "empty structs are unsupported"));
                }
                self.line(header);
                self.level += 1;
                for field in &fields.named {
                    attributes(&field.attrs, false)?;
                    if !matches!(field.vis, syn::Visibility::Inherited) {
                        return Err(unsupported(
                            field.span(),
                            "field visibility cannot be preserved",
                        ));
                    }
                    self.line(format!(
                        "{} {}",
                        ident(field.ident.as_ref().unwrap())?,
                        ty_name(&field.ty)?
                    ));
                }
                self.level -= 1;
                Ok(())
            }
            syn::Item::Enum(item) => {
                attributes(&item.attrs, false)?;
                if item.variants.is_empty() {
                    return Err(unsupported(item.span(), "empty enums are unsupported"));
                }
                self.line(format!(
                    "{}enum {}{}",
                    visibility(&item.vis)?,
                    ident(&item.ident)?,
                    generics(&item.generics, false)?
                ));
                self.level += 1;
                for variant in &item.variants {
                    attributes(&variant.attrs, false)?;
                    if variant.discriminant.is_some() {
                        return Err(unsupported(
                            variant.span(),
                            "enum discriminants are unsupported",
                        ));
                    }
                    let mut name = ident(&variant.ident)?;
                    match &variant.fields {
                        syn::Fields::Unit => {}
                        syn::Fields::Unnamed(fields) => {
                            let types = fields
                                .unnamed
                                .iter()
                                .map(|field| {
                                    attributes(&field.attrs, false)?;
                                    ty_name(&field.ty)
                                })
                                .collect::<Result<Vec<_>>>()?;
                            name.push_str(&format!("({})", types.join(", ")));
                        }
                        _ => {
                            return Err(unsupported(
                                variant.span(),
                                "named enum fields are unsupported",
                            ))
                        }
                    }
                    self.line(name);
                }
                self.level -= 1;
                Ok(())
            }
            syn::Item::Impl(item) => {
                attributes(&item.attrs, false)?;
                if item.unsafety.is_some()
                    || item.defaultness.is_some()
                    || !generics(&item.generics, false)?.is_empty()
                {
                    return Err(unsupported(
                        item.span(),
                        "unsafe, default, and generic impl blocks are unsupported",
                    ));
                }
                let target = ty_name(&item.self_ty)?;
                let header = if let Some((negative, name, _)) = &item.trait_ {
                    if negative.is_some() || name.segments.len() != 1 {
                        return Err(unsupported(
                            item.span(),
                            "negative or qualified trait impl is unsupported",
                        ));
                    }
                    format!("impl {} for {target}", path(name)?)
                } else {
                    format!("impl {target}")
                };
                self.line(header);
                self.level += 1;
                for item in &item.items {
                    let syn::ImplItem::Fn(item) = item else {
                        return Err(unsupported(item.span(), "only impl methods are supported"));
                    };
                    if item.defaultness.is_some() {
                        return Err(unsupported(item.span(), "default methods are unsupported"));
                    }
                    let test = attributes(&item.attrs, false)?;
                    self.function(&item.sig, &item.vis, Some(&item.block), test)?;
                }
                self.level -= 1;
                Ok(())
            }
            syn::Item::Mod(item) => {
                attributes(&item.attrs, false)?;
                let Some((_, items)) = &item.content else {
                    return Err(unsupported(
                        item.span(),
                        "external modules must be assembled before import",
                    ));
                };
                if items.is_empty() {
                    return Err(unsupported(item.span(), "empty modules are unsupported"));
                }
                self.line(format!(
                    "{}mod {}",
                    visibility(&item.vis)?,
                    ident(&item.ident)?
                ));
                self.level += 1;
                for item in items {
                    self.item(item)?;
                }
                self.level -= 1;
                Ok(())
            }
            syn::Item::Const(item) => {
                attributes(&item.attrs, false)?;
                if !generics(&item.generics, false)?.is_empty() {
                    return Err(unsupported(
                        item.span(),
                        "generic constants are unsupported",
                    ));
                }
                self.line(format!(
                    "{}const {} {} = {}",
                    visibility(&item.vis)?,
                    ident(&item.ident)?,
                    ty_name(&item.ty)?,
                    self.expr(&item.expr)?
                ));
                Ok(())
            }
            _ => Err(unsupported(
                item_span(item),
                "Rust item is outside the supported import subset",
            )),
        }
    }

    fn function(
        &mut self,
        sig: &syn::Signature,
        vis: &syn::Visibility,
        body: Option<&syn::Block>,
        test: bool,
    ) -> Result<()> {
        if sig.asyncness.is_some()
            || sig.unsafety.is_some()
            || sig.constness.is_some()
            || sig.abi.is_some()
            || sig.variadic.is_some()
        {
            return Err(unsupported(
                sig.span(),
                "async, unsafe, const, ABI, and variadic functions are unsupported",
            ));
        }
        self.loans.clear();
        let mut params = Vec::new();
        for param in &sig.inputs {
            match param {
                syn::FnArg::Receiver(receiver) => {
                    attributes(&receiver.attrs, false)?;
                    if receiver.colon_token.is_some()
                        || receiver.mutability.is_some() && receiver.reference.is_none()
                        || receiver
                            .reference
                            .as_ref()
                            .is_some_and(|(_, lifetime)| lifetime.is_some())
                    {
                        return Err(unsupported(
                            receiver.span(),
                            "explicit, mutable value, or lifetime receivers are unsupported",
                        ));
                    }
                    let mode = if receiver.reference.is_none() {
                        "own"
                    } else if receiver.mutability.is_some() {
                        "w"
                    } else {
                        "r"
                    };
                    params.push(if mode == "own" {
                        "self".into()
                    } else {
                        format!("self {mode}")
                    });
                }
                syn::FnArg::Typed(param) => {
                    attributes(&param.attrs, false)?;
                    let syn::Pat::Ident(binding) = param.pat.as_ref() else {
                        return Err(unsupported(
                            param.pat.span(),
                            "function parameters must be plain identifiers",
                        ));
                    };
                    if binding.mutability.is_some()
                        || binding.by_ref.is_some()
                        || binding.subpat.is_some()
                    {
                        return Err(unsupported(binding.span(), "mutable or destructured parameters are unsupported; use a local binding"));
                    }
                    let name = binding_ident(&binding.ident)?;
                    let (mode, ty) = if let syn::Type::Reference(reference) = param.ty.as_ref() {
                        if reference.lifetime.is_some()
                            || matches!(reference.elem.as_ref(), syn::Type::Reference(_))
                        {
                            return Err(unsupported(
                                reference.span(),
                                "explicit lifetimes and nested references are unsupported",
                            ));
                        }
                        self.loans.push(name.clone());
                        let ty = match reference.elem.as_ref() {
                            syn::Type::Path(ty)
                                if ty.path.is_ident("str") && reference.mutability.is_none() =>
                            {
                                "String".into()
                            }
                            syn::Type::Slice(slice) if reference.mutability.is_none() => {
                                format!("Vec<{}>", ty_name(&slice.elem)?)
                            }
                            // Shared Vec/String become slices/str in Korr. Reject APIs
                            // whose original Rust contract required their owned type.
                            syn::Type::Path(ty)
                                if reference.mutability.is_none()
                                    && ty.path.segments.last().is_some_and(|s| {
                                        s.ident == "Vec" || s.ident == "String"
                                    }) =>
                            {
                                return Err(unsupported(
                                    reference.span(),
                                    "use &str or &[T] instead of borrowed owned containers",
                                ))
                            }
                            ty => ty_name(ty)?,
                        };
                        (
                            if reference.mutability.is_some() {
                                "w"
                            } else {
                                "r"
                            },
                            ty,
                        )
                    } else {
                        ("own", ty_name(&param.ty)?)
                    };
                    params.push(if mode == "own" {
                        format!("{name} {ty}")
                    } else {
                        format!("{name} {mode} {ty}")
                    });
                }
            }
        }
        let ret = match &sig.output {
            syn::ReturnType::Default => String::new(),
            syn::ReturnType::Type(_, ty) => format!(" {}", ty_name(ty)?),
        };
        if test {
            self.line("@test");
        }
        self.line(format!(
            "{}fn {}{}({}){ret}",
            visibility(vis)?,
            ident(&sig.ident)?,
            generics(&sig.generics, true)?,
            params.join(", ")
        ));
        if let Some(body) = body {
            self.level += 1;
            self.block(body)?;
            self.level -= 1;
        }
        Ok(())
    }

    fn block(&mut self, block: &syn::Block) -> Result<()> {
        if block.stmts.is_empty() {
            self.line("let _ = 0");
        }
        for statement in &block.stmts {
            self.statement(statement)?;
        }
        Ok(())
    }

    fn statement(&mut self, statement: &syn::Stmt) -> Result<()> {
        self.origin = Some(match statement {
            syn::Stmt::Local(local) => local.let_token.span,
            syn::Stmt::Expr(expr, _) => expr_span(expr),
            syn::Stmt::Item(item) => item_span(item),
            syn::Stmt::Macro(item) => item.mac.bang_token.span,
        });
        match statement {
            syn::Stmt::Local(local) => {
                attributes(&local.attrs, false)?;
                let Some(init) = &local.init else {
                    return Err(unsupported(
                        local.span(),
                        "uninitialized bindings are unsupported",
                    ));
                };
                if init.diverge.is_some() {
                    return Err(unsupported(local.span(), "let-else is unsupported"));
                }
                let (pat, ty) = if let syn::Pat::Type(typed) = &local.pat {
                    (typed.pat.as_ref(), format!(" {}", ty_name(&typed.ty)?))
                } else {
                    (&local.pat, String::new())
                };
                let mutable =
                    matches!(pat, syn::Pat::Ident(binding) if binding.mutability.is_some());
                self.line(format!(
                    "let {}{}{ty} = {}",
                    if mutable { "mut " } else { "" },
                    self.pattern(pat, true)?,
                    self.expr(&init.expr)?
                ));
                Ok(())
            }
            syn::Stmt::Expr(expr, semi) => match expr {
                syn::Expr::If(expr) => self.if_statement(expr),
                syn::Expr::While(expr) => {
                    attributes(&expr.attrs, false)?;
                    if expr.label.is_some() {
                        return Err(unsupported(expr.span(), "loop labels are unsupported"));
                    }
                    self.line(format!("while {}", self.expr(&expr.cond)?));
                    self.level += 1;
                    self.block(&expr.body)?;
                    self.level -= 1;
                    Ok(())
                }
                syn::Expr::ForLoop(expr) => {
                    attributes(&expr.attrs, false)?;
                    if expr.label.is_some() {
                        return Err(unsupported(expr.span(), "loop labels are unsupported"));
                    }
                    self.line(format!(
                        "for {} in {}",
                        self.pattern(&expr.pat, false)?,
                        self.expr(&expr.expr)?
                    ));
                    self.level += 1;
                    self.block(&expr.body)?;
                    self.level -= 1;
                    Ok(())
                }
                syn::Expr::Loop(expr) => {
                    attributes(&expr.attrs, false)?;
                    if expr.label.is_some() {
                        return Err(unsupported(expr.span(), "loop labels are unsupported"));
                    }
                    self.line("loop");
                    self.level += 1;
                    self.block(&expr.body)?;
                    self.level -= 1;
                    Ok(())
                }
                syn::Expr::Match(expr) => self.match_statement(expr),
                syn::Expr::Return(expr) => {
                    attributes(&expr.attrs, false)?;
                    self.line(format!(
                        "return {}",
                        expr.expr
                            .as_ref()
                            .ok_or_else(|| unsupported(expr.span(), "bare return is unsupported"))
                            .and_then(|expr| self.expr(expr))?
                    ));
                    Ok(())
                }
                syn::Expr::Break(expr) if expr.label.is_none() && expr.expr.is_none() => {
                    attributes(&expr.attrs, false)?;
                    self.line("break");
                    Ok(())
                }
                syn::Expr::Continue(expr) if expr.label.is_none() => {
                    attributes(&expr.attrs, false)?;
                    self.line("continue");
                    Ok(())
                }
                syn::Expr::Assign(expr) => {
                    attributes(&expr.attrs, false)?;
                    self.line(format!(
                        "{} = {}",
                        self.expr(&expr.left)?,
                        self.expr(&expr.right)?
                    ));
                    Ok(())
                }
                syn::Expr::Binary(expr) if is_assign(&expr.op) => {
                    attributes(&expr.attrs, false)?;
                    self.line(format!(
                        "{} {} {}",
                        self.expr(&expr.left)?,
                        operator(&expr.op)?,
                        self.expr(&expr.right)?
                    ));
                    Ok(())
                }
                _ => {
                    self.line(format!(
                        "{}{}",
                        if semi.is_some() { "let _ = " } else { "" },
                        self.expr(expr)?
                    ));
                    Ok(())
                }
            },
            syn::Stmt::Macro(statement) => {
                attributes(&statement.attrs, false)?;
                self.line(self.macro_expr(&statement.mac)?);
                Ok(())
            }
            _ => Err(unsupported(
                statement.span(),
                "nested Rust items are unsupported",
            )),
        }
    }

    fn if_statement(&mut self, expr: &syn::ExprIf) -> Result<()> {
        attributes(&expr.attrs, false)?;
        self.line(format!("if {}", self.expr(&expr.cond)?));
        self.level += 1;
        self.block(&expr.then_branch)?;
        self.level -= 1;
        if let Some((_, branch)) = &expr.else_branch {
            self.line("else");
            self.level += 1;
            match branch.as_ref() {
                syn::Expr::Block(block) if block.label.is_none() => {
                    attributes(&block.attrs, false)?;
                    self.block(&block.block)?;
                }
                syn::Expr::If(expr) => self.if_statement(expr)?,
                _ => return Err(unsupported(branch.span(), "unsupported else branch")),
            }
            self.level -= 1;
        }
        Ok(())
    }

    fn match_statement(&mut self, expr: &syn::ExprMatch) -> Result<()> {
        attributes(&expr.attrs, false)?;
        self.line(format!("match {}", self.expr(&expr.expr)?));
        self.level += 1;
        for arm in &expr.arms {
            attributes(&arm.attrs, false)?;
            let guard = arm
                .guard
                .as_ref()
                .map(|(_, expr)| self.expr(expr).map(|expr| format!(" if {expr}")))
                .transpose()?
                .unwrap_or_default();
            let header = format!("{}{guard} =>", self.pattern(&arm.pat, false)?);
            match arm.body.as_ref() {
                syn::Expr::Block(block) if block.label.is_none() => {
                    attributes(&block.attrs, false)?;
                    self.line(header);
                    self.level += 1;
                    self.block(&block.block)?;
                    self.level -= 1;
                }
                expr => self.line(format!("{header} {}", self.expr(expr)?)),
            }
        }
        self.level -= 1;
        Ok(())
    }

    fn pattern(&self, pat: &syn::Pat, binding: bool) -> Result<String> {
        match pat {
            syn::Pat::Ident(pat)
                if pat.by_ref.is_none()
                    && pat.subpat.is_none()
                    && (binding || pat.mutability.is_none()) =>
            {
                attributes(&pat.attrs, false)?;
                binding_ident(&pat.ident)
            }
            syn::Pat::Wild(pat) => {
                attributes(&pat.attrs, false)?;
                Ok("_".into())
            }
            syn::Pat::Tuple(pat) => {
                attributes(&pat.attrs, false)?;
                let mut value = pat
                    .elems
                    .iter()
                    .map(|pat| self.pattern(pat, false))
                    .collect::<Result<Vec<_>>>()?
                    .join(", ");
                if pat.elems.len() == 1 {
                    value.push(',');
                }
                Ok(format!("({value})"))
            }
            syn::Pat::TupleStruct(pat) if pat.qself.is_none() => {
                attributes(&pat.attrs, false)?;
                Ok(format!(
                    "{}({})",
                    path(&pat.path)?,
                    pat.elems
                        .iter()
                        .map(|pat| self.pattern(pat, false))
                        .collect::<Result<Vec<_>>>()?
                        .join(", ")
                ))
            }
            syn::Pat::Path(pat) if pat.qself.is_none() => {
                attributes(&pat.attrs, false)?;
                path(&pat.path)
            }
            syn::Pat::Lit(lit) => {
                attributes(&lit.attrs, false)?;
                self.literal(&lit.lit)
            }
            syn::Pat::Or(pat) => {
                attributes(&pat.attrs, false)?;
                Ok(pat
                    .cases
                    .iter()
                    .map(|pat| self.pattern(pat, false))
                    .collect::<Result<Vec<_>>>()?
                    .join(" | "))
            }
            _ => Err(unsupported(
                pat.span(),
                "pattern is outside the supported import subset",
            )),
        }
    }

    fn literal(&self, lit: &syn::Lit) -> Result<String> {
        match lit {
            syn::Lit::Bool(value) => Ok(value.value.to_string()),
            syn::Lit::Str(value) => {
                // Braces trigger Korr interpolation, even in ordinary strings.
                let value = value.value();
                if value.contains(['{', '}']) {
                    return Err(unsupported(
                        lit.span(),
                        "string braces require explicit interpolation review",
                    ));
                }
                Ok(format!("{:?}", value))
            }
            syn::Lit::Int(value) => {
                if value.suffix().is_empty() {
                    return Ok(value.base10_digits().into());
                }
                let ty: syn::Type = syn::parse_str(value.suffix())
                    .map_err(|_| unsupported(value.span(), "invalid integer suffix"))?;
                Ok(format!("({} as {})", value.base10_digits(), ty_name(&ty)?))
            }
            syn::Lit::Float(value) => {
                if !value.suffix().is_empty() && value.suffix() != "f64" {
                    return Err(unsupported(value.span(), "only f64 floats are supported"));
                }
                let parsed = value
                    .base10_parse::<f64>()
                    .map_err(|_| unsupported(value.span(), "invalid float"))?;
                if !parsed.is_finite() {
                    return Err(unsupported(value.span(), "non-finite float literal"));
                }
                // Korr has no exponent lexer; use a decimal representation.
                let rendered = parsed.to_string();
                Ok(if rendered.contains('.') {
                    rendered
                } else {
                    format!("{rendered}.0")
                })
            }
            _ => Err(unsupported(
                lit.span(),
                "literal has no exact Korr representation",
            )),
        }
    }

    fn expr(&self, expr: &syn::Expr) -> Result<String> {
        let depth = self.expression_depth.get();
        if depth >= 64 {
            return Err(unsupported(
                expr_span(expr),
                "Rust expression nesting exceeds import limit",
            ));
        }
        self.expression_depth.set(depth + 1);
        let result = self.expr_inner(expr);
        self.expression_depth.set(depth);
        result
    }

    fn expr_inner(&self, expr: &syn::Expr) -> Result<String> {
        match expr {
            syn::Expr::Lit(expr) => {
                attributes(&expr.attrs, false)?;
                self.literal(&expr.lit)
            }
            syn::Expr::Path(expr) if expr.qself.is_none() => {
                attributes(&expr.attrs, false)?;
                path(&expr.path)
            }
            syn::Expr::Paren(expr) => {
                attributes(&expr.attrs, false)?;
                Ok(format!("({})", self.expr(&expr.expr)?))
            }
            syn::Expr::Group(expr) => {
                attributes(&expr.attrs, false)?;
                self.expr(&expr.expr)
            }
            syn::Expr::Binary(expr) if !is_assign(&expr.op) => {
                attributes(&expr.attrs, false)?;
                Ok(format!(
                    "{} {} {}",
                    self.expr(&expr.left)?,
                    operator(&expr.op)?,
                    self.expr(&expr.right)?
                ))
            }
            syn::Expr::Unary(expr) => {
                attributes(&expr.attrs, false)?;
                match expr.op {
                    syn::UnOp::Neg(_) => Ok(format!("-{}", self.expr(&expr.expr)?)),
                    syn::UnOp::Not(_) => Ok(format!("!{}", self.expr(&expr.expr)?)),
                    syn::UnOp::Deref(_) if matches!(expr.expr.as_ref(), syn::Expr::Path(path) if path.qself.is_none() && path.path.get_ident().is_some_and(|name| self.loans.contains(&name.to_string()))) => {
                        self.expr(&expr.expr)
                    }
                    _ => Err(unsupported(
                        expr.span(),
                        "only direct parameter-loan dereferences are supported",
                    )),
                }
            }
            syn::Expr::Call(expr) => {
                attributes(&expr.attrs, false)?;
                Ok(format!(
                    "{}({})",
                    self.expr(&expr.func)?,
                    expr.args
                        .iter()
                        .map(|arg| self.argument(arg))
                        .collect::<Result<Vec<_>>>()?
                        .join(", ")
                ))
            }
            syn::Expr::MethodCall(expr) => {
                attributes(&expr.attrs, false)?;
                if matches!(
                    expr.method.to_string().as_str(),
                    "len"
                        | "get"
                        | "first"
                        | "last"
                        | "iter"
                        | "iter_mut"
                        | "chars"
                        | "bytes"
                        | "split"
                        | "lines"
                        | "trim"
                        | "map"
                        | "filter"
                        | "filter_map"
                        | "fold"
                        | "zip"
                        | "enumerate"
                        | "collect"
                        | "retain"
                        | "sort_by"
                ) {
                    return Err(unsupported(expr.method.span(), "method has a Rust reference, iterator, or usize contract requiring explicit semantic review"));
                }
                if expr.turbofish.is_some() {
                    return Err(unsupported(expr.span(), "method turbofish is unsupported"));
                }
                if matches!(expr.method.to_string().as_str(), "to_string" | "to_owned")
                    && expr.args.is_empty()
                {
                    if let syn::Expr::Lit(lit) = expr.receiver.as_ref() {
                        if matches!(lit.lit, syn::Lit::Str(_)) {
                            return self.expr(&expr.receiver);
                        }
                    }
                }
                Ok(format!(
                    "{}.{}({})",
                    self.expr(&expr.receiver)?,
                    ident(&expr.method)?,
                    expr.args
                        .iter()
                        .map(|arg| self.argument(arg))
                        .collect::<Result<Vec<_>>>()?
                        .join(", ")
                ))
            }
            syn::Expr::Field(expr) => {
                attributes(&expr.attrs, false)?;
                let member = match &expr.member {
                    syn::Member::Named(name) => ident(name)?,
                    syn::Member::Unnamed(index) => index.index.to_string(),
                };
                Ok(format!("{}.{member}", self.expr(&expr.base)?))
            }
            syn::Expr::Index(expr) => {
                attributes(&expr.attrs, false)?;
                Ok(format!(
                    "{}[{}]",
                    self.expr(&expr.expr)?,
                    self.expr(&expr.index)?
                ))
            }
            syn::Expr::Cast(expr) => {
                attributes(&expr.attrs, false)?;
                Ok(format!(
                    "({} as {})",
                    self.expr(&expr.expr)?,
                    ty_name(&expr.ty)?
                ))
            }
            syn::Expr::Try(expr) => {
                attributes(&expr.attrs, false)?;
                Ok(format!("{}?", self.expr(&expr.expr)?))
            }
            syn::Expr::Tuple(expr) => {
                attributes(&expr.attrs, false)?;
                let mut value = expr
                    .elems
                    .iter()
                    .map(|expr| self.expr(expr))
                    .collect::<Result<Vec<_>>>()?
                    .join(", ");
                if expr.elems.len() == 1 {
                    value.push(',');
                }
                Ok(format!("({value})"))
            }
            syn::Expr::Struct(expr) if expr.qself.is_none() => {
                attributes(&expr.attrs, false)?;
                let mut fields = Vec::new();
                for field in &expr.fields {
                    attributes(&field.attrs, false)?;
                    let syn::Member::Named(name) = &field.member else {
                        return Err(unsupported(
                            field.span(),
                            "tuple struct fields are unsupported",
                        ));
                    };
                    fields.push(format!("{}: {}", ident(name)?, self.expr(&field.expr)?));
                }
                if let Some(base) = &expr.rest {
                    fields.push(format!("..{}", self.expr(base)?));
                }
                Ok(format!("{}{{{}}}", path(&expr.path)?, fields.join(", ")))
            }
            syn::Expr::Range(expr) => {
                attributes(&expr.attrs, false)?;
                let (Some(start), Some(end)) = (&expr.start, &expr.end) else {
                    return Err(unsupported(expr.span(), "open ranges are unsupported"));
                };
                Ok(format!(
                    "{}{}{}",
                    self.expr(start)?,
                    if matches!(expr.limits, syn::RangeLimits::Closed(_)) {
                        "..="
                    } else {
                        ".."
                    },
                    self.expr(end)?
                ))
            }
            syn::Expr::Closure(expr) => {
                attributes(&expr.attrs, false)?;
                if expr.asyncness.is_some()
                    || expr.constness.is_some()
                    || expr.movability.is_some()
                    || expr.lifetimes.is_some()
                    || !matches!(expr.output, syn::ReturnType::Default)
                {
                    return Err(unsupported(
                        expr.span(),
                        "qualified closures are unsupported",
                    ));
                }
                let params = expr
                    .inputs
                    .iter()
                    .map(|pat| match pat {
                        syn::Pat::Type(typed) => Ok(format!(
                            "{} {}",
                            self.pattern(&typed.pat, false)?,
                            ty_name(&typed.ty)?
                        )),
                        pat => self.pattern(pat, false),
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(format!(
                    "{}|{}| {}",
                    if expr.capture.is_some() { "move " } else { "" },
                    params.join(", "),
                    self.expr(&expr.body)?
                ))
            }
            syn::Expr::Macro(expr) => {
                attributes(&expr.attrs, false)?;
                self.macro_expr(&expr.mac)
            }
            _ => Err(unsupported(
                expr_span(expr),
                "expression is outside the supported import subset",
            )),
        }
    }

    fn argument(&self, expr: &syn::Expr) -> Result<String> {
        if let syn::Expr::Reference(reference) = expr {
            attributes(&reference.attrs, false)?;
            // Loan modes are declared once in Korr signatures.
            self.expr(&reference.expr)
        } else {
            self.expr(expr)
        }
    }

    fn macro_expr(&self, mac: &syn::Macro) -> Result<String> {
        if mac.path.is_ident("vec") {
            let (values, repeat) = mac
                .parse_body_with(|input: syn::parse::ParseStream<'_>| {
                    let mut values = Vec::new();
                    let mut repeat = None;
                    if !input.is_empty() {
                        values.push(input.parse::<syn::Expr>()?);
                        if input.peek(Token![;]) {
                            input.parse::<Token![;]>()?;
                            repeat = Some(input.parse::<syn::Expr>()?);
                        } else {
                            while !input.is_empty() {
                                input.parse::<Token![,]>()?;
                                if input.is_empty() {
                                    break;
                                }
                                values.push(input.parse::<syn::Expr>()?);
                            }
                        }
                    }
                    Ok((values, repeat))
                })
                .map_err(|_| unsupported(mac.span(), "invalid vec! literal"))?;
            if let Some(count) = repeat {
                return Ok(format!(
                    "[{}; {}]",
                    self.expr(&values[0])?,
                    self.expr(&count)?
                ));
            }
            return Ok(format!(
                "[{}]",
                values
                    .iter()
                    .map(|value| self.expr(value))
                    .collect::<Result<Vec<_>>>()?
                    .join(", ")
            ));
        }
        let args = mac
            .parse_body_with(Punctuated::<syn::Expr, Token![,]>::parse_terminated)
            .map_err(|_| unsupported(mac.span(), "macro arguments must be expressions"))?;
        let name = mac
            .path
            .get_ident()
            .map(ToString::to_string)
            .unwrap_or_default();
        let expected = match name.as_str() {
            "assert" => 1,
            "assert_eq" => 2,
            "println" | "eprintln" => 1,
            _ => {
                return Err(unsupported(
                    mac.span(),
                    "macro must be expanded before import",
                ))
            }
        };
        if (name == "println" || name == "eprintln")
            && args.len() == 2
            && matches!(args.first(), Some(syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(fmt), .. })) if fmt.value() == "{}")
        {
            return Ok(format!("{name}({})", self.expr(&args[1])?));
        }
        if args.len() != expected {
            return Err(unsupported(
                mac.span(),
                "macro formatting or custom assertion messages are unsupported",
            ));
        }
        if (name == "println" || name == "eprintln")
            && !matches!(
                args.first(),
                Some(syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(_),
                    ..
                }))
            )
        {
            return Err(unsupported(
                mac.span(),
                "print macro requires a literal format string",
            ));
        }
        Ok(format!(
            "{name}({})",
            args.iter()
                .map(|arg| self.expr(arg))
                .collect::<Result<Vec<_>>>()?
                .join(", ")
        ))
    }
}

fn is_assign(op: &syn::BinOp) -> bool {
    matches!(
        op,
        syn::BinOp::AddAssign(_)
            | syn::BinOp::SubAssign(_)
            | syn::BinOp::MulAssign(_)
            | syn::BinOp::DivAssign(_)
            | syn::BinOp::RemAssign(_)
    )
}

fn operator(op: &syn::BinOp) -> Result<String> {
    match op {
        syn::BinOp::Add(_)
        | syn::BinOp::Sub(_)
        | syn::BinOp::Mul(_)
        | syn::BinOp::Div(_)
        | syn::BinOp::Rem(_)
        | syn::BinOp::And(_)
        | syn::BinOp::Or(_)
        | syn::BinOp::Eq(_)
        | syn::BinOp::Lt(_)
        | syn::BinOp::Le(_)
        | syn::BinOp::Ne(_)
        | syn::BinOp::Ge(_)
        | syn::BinOp::Gt(_)
        | syn::BinOp::AddAssign(_)
        | syn::BinOp::SubAssign(_)
        | syn::BinOp::MulAssign(_)
        | syn::BinOp::DivAssign(_)
        | syn::BinOp::RemAssign(_) => Ok(op.to_token_stream().to_string()),
        _ => Err(unsupported(
            op.span(),
            "bitwise and shift operators are unsupported",
        )),
    }
}
