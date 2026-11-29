//! `#[script_api]` and `fn_info!` (REFL-07): records an `euc_reflect::FnInfo` for a public free
//! function, or for each public method of an inherent `impl` block, and changes nothing about
//! the function itself.
//!
//! A free function gains a hidden `static __EUC_SCRIPT_FN_<name>` beside it, which `fn_info!`
//! names. A block gains `impl euc_reflect::ScriptMethods`. Every refusal names the function and,
//! where there is one, the parameter.
//!
//! On a public struct or enum (REFL-16) the attribute adds `impl euc_reflect::ScriptType`,
//! built from the item's own tokens only, so it works above or below `#[derive(Reflect)]` and
//! the derive declares no helper of this name.

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned, ToTokens};
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::spanned::Spanned;
use syn::{Attribute, Error, FnArg, ImplItem, Item, Lit, LitStr, Result, ReturnType, Type};

use crate::{attr_tokens, check_path_of, doc_text, parse_attr_list, AttrArg};

/// The prefix of the hidden static beside a free function.
const STATIC_PREFIX: &str = "__EUC_SCRIPT_FN_";

/// What one `#[script_api(...)]` says.
#[derive(Default)]
struct Args {
    stability: Option<(String, Span)>,
    since: Option<LitStr>,
    path: Option<LitStr>,
    attrs: Vec<AttrArg>,
    skip: Option<Span>,
    /// `call`: generate the thunk behind `FnInfo::call` (REFL-17).
    call: Option<Span>,
    /// `component`, `resource` or `event`, on a type (REFL-16).
    kind: Option<(String, Span)>,
}

/// The words that say what a script type is (REFL-16), with the `ScriptTypeKind` each names.
const KINDS: [(&str, &str); 3] = [
    ("component", "Component"),
    ("resource", "Resource"),
    ("event", "Event"),
];

const STABILITIES: [&str; 3] = ["stable", "experimental", "internal"];

/// `MAJOR.MINOR` or `MAJOR.MINOR.PATCH`, each a run of ASCII digits.
fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_args(tokens: TokenStream, what: &str) -> Result<Args> {
    let mut args = Args::default();
    let parser = syn::meta::parser(|meta| {
        let key = crate::path_text(&meta.path);
        match key.as_str() {
            "stability" => {
                let lit: LitStr = meta.value()?.parse()?;
                if args.stability.is_some() {
                    return Err(Error::new_spanned(
                        &lit,
                        format!("{what} has `stability` twice"),
                    ));
                }
                let text = lit.value();
                if !STABILITIES.contains(&text.as_str()) {
                    return Err(Error::new_spanned(
                        &lit,
                        format!(
                            "{what} has stability `{text}`; it is one of `stable`, \
                             `experimental` and `internal`"
                        ),
                    ));
                }
                args.stability = Some((text, lit.span()));
            }
            "since" => {
                let lit: LitStr = meta.value()?.parse()?;
                if args.since.is_some() {
                    return Err(Error::new_spanned(
                        &lit,
                        format!("{what} has `since` twice"),
                    ));
                }
                if !is_version(&lit.value()) {
                    return Err(Error::new_spanned(
                        &lit,
                        format!(
                            "{what} has since `{}`; it is a version `MAJOR.MINOR` or \
                             `MAJOR.MINOR.PATCH`, such as \"0.4\"",
                            lit.value()
                        ),
                    ));
                }
                args.since = Some(lit);
            }
            "path" => {
                let lit: LitStr = meta.value()?.parse()?;
                if args.path.is_some() {
                    return Err(Error::new_spanned(&lit, format!("{what} has `path` twice")));
                }
                args.path = Some(lit);
            }
            "attr" => {
                let before = args.attrs.len();
                parse_attr_list(&meta, &mut args.attrs)?;
                if let Some(reserved) = args.attrs[before..]
                    .iter()
                    .find(|a| a.key == "stability" || a.key == "since")
                {
                    return Err(meta.error(format!(
                        "`{}` is an argument of `#[script_api]` itself, not an `attr` key",
                        reserved.key
                    )));
                }
            }
            "skip" => args.skip = Some(meta.path.span()),
            word @ ("component" | "resource" | "event") => {
                if let Some((first, _)) = &args.kind {
                    return Err(meta.error(format!(
                        "{what} is marked both `{first}` and `{word}`; a script type is one of \
                         `component`, `resource` and `event`, or none for a plain value"
                    )));
                }
                args.kind = Some((word.to_string(), meta.path.span()));
            }
            "call" => args.call = Some(meta.path.span()),
            "context" => {
                return Err(meta.error(format!(
                    "{what}: `context` marks a parameter: `#[script_api(context)] name: &mut T`"
                )))
            }
            other => {
                return Err(meta.error(format!(
                    "{what} has unknown `#[script_api]` argument `{other}`; the arguments are \
                     `stability`, `since`, `path`, `attr(...)`, `call` and, on a method, `skip`; \
                     on a type, `stability`, `since`, `attr(...)` and one of `component`, \
                     `resource` and `event`"
                )))
            }
        }
        Ok(())
    });
    parser.parse2(tokens)?;
    Ok(args)
}

/// The stability, `since` and `attr`s a function ends with: the block's, overridden key by key
/// by its own.
struct Merged {
    stability: String,
    since: Option<String>,
    attrs: Vec<AttrArg>,
    call: bool,
}

fn merge(block: Option<&Args>, own: &Args, what: &str, span: Span) -> Result<Merged> {
    let stability = own
        .stability
        .as_ref()
        .or(block.and_then(|b| b.stability.as_ref()))
        .map(|(text, _)| text.clone())
        .unwrap_or_else(|| "experimental".to_string());
    let since = own
        .since
        .as_ref()
        .or(block.and_then(|b| b.since.as_ref()))
        .map(LitStr::value);
    if stability == "stable" && since.is_none() {
        return Err(Error::new(
            span,
            format!("{what} is `stable` and needs `since = \"MAJOR.MINOR\"`, the version it was added in"),
        ));
    }
    let mut attrs: Vec<AttrArg> = Vec::new();
    for attr in block.map(|b| b.attrs.as_slice()).unwrap_or(&[]) {
        if !own.attrs.iter().any(|o| o.key == attr.key) {
            attrs.push(AttrArg {
                key: attr.key.clone(),
                value: attr.value.clone(),
            });
        }
    }
    for attr in &own.attrs {
        attrs.push(AttrArg {
            key: attr.key.clone(),
            value: attr.value.clone(),
        });
    }
    let call = own.call.is_some() || block.is_some_and(|b| b.call.is_some());
    Ok(Merged {
        stability,
        since,
        attrs,
        call,
    })
}

/// The stored attrs: `stability`, `since` when given, then the `attr(...)`s.
fn merged_attr_tokens(merged: &Merged) -> TokenStream {
    let mut stored = vec![AttrArg {
        key: "stability".into(),
        value: Some(merged.stability.clone()),
    }];
    if let Some(since) = &merged.since {
        stored.push(AttrArg {
            key: "since".into(),
            value: Some(since.clone()),
        });
    }
    stored.extend(merged.attrs.iter().map(|a| AttrArg {
        key: a.key.clone(),
        value: a.value.clone(),
    }));
    attr_tokens(&stored)
}

/// `#[deprecated]`, `#[deprecated = "note"]` or `#[deprecated(since = "..", note = "..")]`.
fn deprecation(attrs: &[Attribute]) -> Result<TokenStream> {
    let Some(attr) = attrs.iter().find(|a| a.path().is_ident("deprecated")) else {
        return Ok(quote!());
    };
    let (mut since, mut note): (Option<String>, Option<String>) = (None, None);
    match &attr.meta {
        syn::Meta::Path(_) => {}
        syn::Meta::NameValue(nv) => {
            if let syn::Expr::Lit(syn::ExprLit {
                lit: Lit::Str(s), ..
            }) = &nv.value
            {
                note = Some(s.value());
            }
        }
        syn::Meta::List(_) => attr.parse_nested_meta(|meta| {
            let lit: LitStr = meta.value()?.parse()?;
            if meta.path.is_ident("since") {
                since = Some(lit.value());
            } else if meta.path.is_ident("note") {
                note = Some(lit.value());
            }
            Ok(())
        })?,
    }
    let opt = |v: Option<String>| match v {
        Some(v) => quote!(::core::option::Option::Some(#v)),
        None => quote!(::core::option::Option::None),
    };
    let (since, note) = (opt(since), opt(note));
    Ok(quote!(.with_deprecated(::euc_reflect::Deprecation { since: #since, note: #note })))
}

/// `tokens` with every `Self` replaced by `self_ty`, for a type's text.
fn replace_self(tokens: TokenStream, self_ty: &TokenStream) -> TokenStream {
    tokens
        .into_iter()
        .flat_map(|tree| match tree {
            TokenTree::Ident(ident) if ident == "Self" => self_ty.clone(),
            TokenTree::Group(group) => {
                let mut out = proc_macro2::Group::new(
                    group.delimiter(),
                    replace_self(group.stream(), self_ty),
                );
                out.set_span(group.span());
                TokenTree::Group(out).into_token_stream()
            }
            other => other.into_token_stream(),
        })
        .collect()
}

fn type_text(ty: &Type, self_ty: Option<&TokenStream>) -> String {
    let tokens = ty.to_token_stream();
    let tokens = match self_ty {
        Some(self_ty) => replace_self(tokens, self_ty),
        None => tokens,
    };
    tokens.to_string().replace(' ', "")
}

/// Refuses a type no script can hold, naming `what` (the function and the parameter).
fn check_type(ty: &Type, what: &str) -> Result<()> {
    let refuse = |why: &str| Err(Error::new_spanned(ty, format!("{what} {why}")));
    match ty {
        Type::ImplTrait(_) => refuse("is `impl Trait`; a script API type is one reflected type"),
        Type::TraitObject(_) => {
            refuse("is a trait object; a script API type is one reflected type")
        }
        Type::Slice(_) => refuse("is a slice; take a `Vec<T>` or `&Vec<T>`"),
        Type::Ptr(_) => refuse("is a raw pointer; scripts cannot pass one"),
        Type::BareFn(_) => refuse("is a function pointer; callbacks are not in the script API yet"),
        Type::Never(_) => refuse("is `!`; a script API function returns"),
        Type::Reference(_) => refuse("is a reference to a reference; pass `&T` or `&mut T`"),
        Type::Infer(_) | Type::Macro(_) | Type::Verbatim(_) => {
            refuse("is not a type the script API can name")
        }
        Type::Paren(inner) => check_type(&inner.elem, what),
        Type::Group(inner) => check_type(&inner.elem, what),
        Type::Path(path) => {
            let last = path.path.segments.last().map(|s| s.ident.to_string());
            if last.as_deref() == Some("Result") {
                return refuse(
                    "is a `Result`; a script passes values, and only a return may be a `Result`",
                );
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The reflected type a script sees for `ty` and how it is passed.
struct ParamType {
    pass: TokenStream,
    /// The type `type_info` comes from.
    reflected: TokenStream,
    text: String,
    span: Span,
}

fn param_type(ty: &Type, what: &str, self_ty: Option<&TokenStream>) -> Result<ParamType> {
    let (pass, inner) = match ty {
        Type::Reference(r) => {
            let pass = if r.mutability.is_some() {
                quote!(::euc_reflect::Pass::Mut)
            } else {
                quote!(::euc_reflect::Pass::Ref)
            };
            (pass, &*r.elem)
        }
        other => (quote!(::euc_reflect::Pass::Value), other),
    };
    check_type(inner, what)?;
    let is_str = matches!(inner, Type::Path(p) if p.qself.is_none() && p.path.is_ident("str"));
    if is_str && !matches!(ty, Type::Reference(r) if r.mutability.is_none()) {
        return Err(Error::new_spanned(
            ty,
            format!("{what} takes `str` other than as `&str`"),
        ));
    }
    let reflected = if is_str {
        quote!(::std::string::String)
    } else {
        inner.to_token_stream()
    };
    Ok(ParamType {
        pass,
        reflected,
        text: type_text(inner, self_ty),
        span: inner.span(),
    })
}

fn param_info(name: &str, ty: ParamType) -> TokenStream {
    let ParamType {
        pass,
        reflected,
        text,
        span,
    } = ty;
    // Spanned at the type, so a type that is not reflected is reported there with
    // `Reflect`'s own "is not a reflected type" message.
    let type_info = quote_spanned!(span=> <#reflected as ::euc_reflect::Reflect>::type_info);
    quote!(::euc_reflect::ParamInfo::new(#name, #text, #pass, #type_info))
}

/// Takes `#[script_api(context)]` off a parameter, returning whether it was there.
fn take_context_mark(attrs: &mut Vec<Attribute>, what: &str) -> Result<bool> {
    let mut found = false;
    let mut kept = Vec::with_capacity(attrs.len());
    for attr in attrs.drain(..) {
        let is_ours = attr
            .path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "script_api");
        if !is_ours {
            kept.push(attr);
            continue;
        }
        let ok = matches!(&attr.meta, syn::Meta::List(list)
            if list.tokens.to_string() == "context");
        if !ok {
            return Err(Error::new_spanned(
                &attr,
                format!("{what}: a parameter takes only `#[script_api(context)]`"),
            ));
        }
        if found {
            return Err(Error::new_spanned(
                &attr,
                format!("{what} is marked `context` twice"),
            ));
        }
        found = true;
    }
    *attrs = kept;
    Ok(found)
}

/// What the thunk does with one parameter, in source order.
enum Arg {
    /// Argument `index` of the frame, built as `ty` and passed as `pass`.
    Script {
        index: usize,
        pass: Pass,
        ty: TokenStream,
        span: Span,
    },
    /// Context slot `index`, a `ty`, lent as `pass`.
    Context {
        index: usize,
        pass: Pass,
        ty: TokenStream,
        span: Span,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Value,
    Ref,
    Mut,
}

impl Pass {
    fn of(ty: &Type) -> Pass {
        match ty {
            Type::Reference(r) if r.mutability.is_some() => Pass::Mut,
            Type::Reference(_) => Pass::Ref,
            _ => Pass::Value,
        }
    }

    fn tokens(self) -> TokenStream {
        match self {
            Pass::Value => quote!(::euc_reflect::Pass::Value),
            Pass::Ref => quote!(::euc_reflect::Pass::Ref),
            Pass::Mut => quote!(::euc_reflect::Pass::Mut),
        }
    }
}

/// The return the thunk turns into a `Value`.
enum Ret {
    Unit,
    Value,
    Result {
        ok: Option<TokenStream>,
        err: Box<Type>,
    },
}

/// A `Result<T, E>` return's `T` (`None` for `()`) and `E`, or `None` if `ty` is no `Result`.
fn result_parts<'t>(ty: &'t Type, what: &str) -> Result<Option<(Option<&'t Type>, &'t Type)>> {
    let Type::Path(path) = ty else {
        return Ok(None);
    };
    let Some(last) = path.path.segments.last() else {
        return Ok(None);
    };
    if last.ident != "Result" {
        return Ok(None);
    }
    let types: Vec<&Type> = match &last.arguments {
        syn::PathArguments::AngleBracketed(args) => args
            .args
            .iter()
            .filter_map(|arg| match arg {
                syn::GenericArgument::Type(ty) => Some(ty),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let [ok, err] = types.as_slice() else {
        return Err(Error::new_spanned(
            ty,
            format!(
                "{what} is a `Result` without both its arguments; write `Result<T, E>` in \
                 full, so the error type is known"
            ),
        ));
    };
    match ok {
        Type::Tuple(t) if t.elems.is_empty() => Ok(Some((None, err))),
        Type::Reference(_) => Err(Error::new_spanned(
            ok,
            format!("{what} returns a reference; a script cannot hold a borrow"),
        )),
        other => {
            check_type(other, what)?;
            Ok(Some((Some(other), err)))
        }
    }
}

/// The `FnInfo` expression for `sig`. `self_ty` is the block's type for a method. Takes
/// `#[script_api(context)]` off the parameters.
fn fn_info_tokens(
    sig: &mut syn::Signature,
    attrs: &[Attribute],
    merged: Merged,
    pin: Option<&LitStr>,
    self_ty: Option<&TokenStream>,
) -> Result<TokenStream> {
    let name = sig.ident.unraw().to_string();
    let what = match self_ty {
        Some(ty) => format!(
            "script API method `{}::{name}`",
            ty.to_string().replace(' ', "")
        ),
        None => format!("script API function `{name}`"),
    };
    if let Some(constness) = &sig.asyncness {
        return Err(Error::new_spanned(
            constness,
            format!("{what} is `async`; script API functions are not yet"),
        ));
    }
    if let Some(unsafety) = &sig.unsafety {
        return Err(Error::new_spanned(
            unsafety,
            format!("{what} is `unsafe`; a script cannot uphold its contract"),
        ));
    }
    if let Some(abi) = &sig.abi {
        return Err(Error::new_spanned(
            abi,
            format!("{what} has an `extern` ABI; script API functions are Rust functions"),
        ));
    }
    if let Some(variadic) = &sig.variadic {
        return Err(Error::new_spanned(variadic, format!("{what} is variadic")));
    }
    if !sig.generics.params.is_empty() || sig.generics.where_clause.is_some() {
        return Err(Error::new_spanned(
            &sig.generics,
            format!("{what} is generic; a script calls one concrete function"),
        ));
    }
    if let Some(pin) = pin {
        check_path_of(pin, &name, "the function's name", "script_api")?;
    }
    // In the thunk, a nested `fn` where `Self` does not resolve.
    let concrete = |ty: TokenStream| match self_ty {
        Some(self_ty) => replace_self(ty, self_ty),
        None => ty,
    };

    let mut receiver = (quote!(::euc_reflect::Receiver::None), None::<Pass>);
    let mut params = Vec::new();
    let mut contexts = Vec::new();
    let mut args = Vec::new();
    for arg in &mut sig.inputs {
        match arg {
            FnArg::Receiver(r) => {
                if self_ty.is_none() {
                    return Err(Error::new_spanned(
                        r,
                        format!("{what} has `self`; put `#[script_api]` on its `impl` block"),
                    ));
                }
                if take_context_mark(&mut r.attrs, &what)? {
                    return Err(Error::new_spanned(
                        r,
                        format!("{what}: `self` cannot be a context parameter"),
                    ));
                }
                if r.colon_token.is_some() {
                    return Err(Error::new_spanned(
                        r,
                        format!("{what} takes a typed `self`; take `self`, `&self` or `&mut self`"),
                    ));
                }
                receiver = match (&r.reference, &r.mutability) {
                    (Some(_), Some(_)) => (quote!(::euc_reflect::Receiver::Mut), Some(Pass::Mut)),
                    (Some(_), None) => (quote!(::euc_reflect::Receiver::Ref), Some(Pass::Ref)),
                    (None, _) => (quote!(::euc_reflect::Receiver::Value), Some(Pass::Value)),
                };
            }
            FnArg::Typed(pt) => {
                let pname = match &*pt.pat {
                    syn::Pat::Ident(pi) if pi.by_ref.is_none() && pi.subpat.is_none() => {
                        pi.ident.unraw().to_string()
                    }
                    other => {
                        return Err(Error::new_spanned(
                            other,
                            format!(
                                "{what} has a pattern parameter; script API parameters are \
                                 plain names, so a script can name them"
                            ),
                        ))
                    }
                };
                let pwhat = format!("{what}: parameter `{pname}`");
                let pass = Pass::of(&pt.ty);
                if take_context_mark(&mut pt.attrs, &pwhat)? {
                    let Type::Reference(r) = &*pt.ty else {
                        return Err(Error::new_spanned(
                            &pt.ty,
                            format!(
                                "{pwhat} is a context parameter by value; the host lends it, \
                                 so take `&T` or `&mut T`"
                            ),
                        ));
                    };
                    let inner = &*r.elem;
                    let text = type_text(inner, self_ty);
                    let span = inner.span();
                    let pass_tokens = pass.tokens();
                    let id = quote_spanned!(span=> ::core::any::TypeId::of::<#inner>);
                    // Its place among the typed parameters, for generated code that calls
                    // the function itself (SCRIPT-06).
                    let position = args.len();
                    contexts.push(quote!(
                        ::euc_reflect::ContextInfo::new(#pname, #text, #pass_tokens, #id)
                            .at(#position)
                    ));
                    args.push(Arg::Context {
                        index: contexts.len() - 1,
                        pass,
                        ty: concrete(inner.to_token_stream()),
                        span,
                    });
                    continue;
                }
                let ty = param_type(&pt.ty, &pwhat, self_ty)?;
                args.push(Arg::Script {
                    index: params.len(),
                    pass,
                    ty: concrete(ty.reflected.clone()),
                    span: ty.span,
                });
                params.push(param_info(&pname, ty));
            }
        }
    }

    let (ret, ret_kind) = match &sig.output {
        ReturnType::Default => (quote!(), Ret::Unit),
        ReturnType::Type(_, ty) => match &**ty {
            Type::Tuple(t) if t.elems.is_empty() => (quote!(), Ret::Unit),
            Type::Reference(_) => {
                return Err(Error::new_spanned(
                    ty,
                    format!("{what} returns a reference; a script cannot hold a borrow"),
                ))
            }
            other => {
                let rwhat = format!("{what}: the return type");
                let ret_info = |ty: &Type| {
                    param_info(
                        "return",
                        ParamType {
                            pass: quote!(::euc_reflect::Pass::Value),
                            reflected: ty.to_token_stream(),
                            text: type_text(ty, self_ty),
                            span: ty.span(),
                        },
                    )
                };
                match result_parts(other, &rwhat)? {
                    Some((ok, err)) => {
                        let info = ok.map(|ok| {
                            let ret = ret_info(ok);
                            quote!(.with_ret(#ret))
                        });
                        (
                            quote!(#info .with_fallible()),
                            Ret::Result {
                                ok: ok.map(|ok| concrete(ok.to_token_stream())),
                                err: Box::new(err.clone()),
                            },
                        )
                    }
                    None => {
                        check_type(other, &rwhat)?;
                        let ret = ret_info(other);
                        (quote!(.with_ret(#ret)), Ret::Value)
                    }
                }
            }
        },
    };

    let call = if merged.call {
        let callee = match self_ty {
            Some(self_ty) => {
                let ident = &sig.ident;
                quote!(<#self_ty>::#ident)
            }
            None => sig.ident.to_token_stream(),
        };
        let thunk = thunk_tokens(
            &callee,
            self_ty,
            receiver.1,
            &args,
            contexts.len(),
            &ret_kind,
            &concrete,
        );
        quote!(.with_call(#thunk))
    } else {
        quote!()
    };

    let attrs_tokens = merged_attr_tokens(&merged);
    let doc = doc_text(attrs);
    let deprecated = deprecation(attrs)?;
    let pin = pin.map(|pin| quote!(.with_path_pin(#pin)));
    let receiver = receiver.0;
    let owner = self_ty.map(|_| {
        quote!(
            .with_owner(<Self as ::euc_reflect::Reflect>::type_info)
            .with_receiver(#receiver)
        )
    });
    let context = if contexts.is_empty() {
        quote!()
    } else {
        quote!(.with_context(&[#(#contexts),*]))
    };
    Ok(quote! {
        ::euc_reflect::FnInfo::new(#name, ::core::module_path!())
            #pin
            #owner
            .with_params(&[#(#params),*])
            #ret
            #context
            .with_attrs(#attrs_tokens)
            .with_doc(#doc)
            #deprecated
            #call
    })
}

/// The thunk behind `FnInfo::call`: a nested `fn` that checks and builds everything, then
/// calls the function once. Each bound is spanned at the type it is about.
fn thunk_tokens(
    callee: &TokenStream,
    owner: Option<&TokenStream>,
    receiver: Option<Pass>,
    args: &[Arg],
    context_count: usize,
    ret: &Ret,
    concrete: &dyn Fn(TokenStream) -> TokenStream,
) -> TokenStream {
    let context_names: Vec<_> = (0..context_count)
        .map(|k| format_ident!("__euc_c{k}"))
        .collect();
    let mut prepare = Vec::new();
    let mut build = Vec::new();
    let mut pass_args = Vec::new();
    let mut write_back = Vec::new();
    for arg in args {
        match arg {
            Arg::Context {
                index,
                pass,
                ty,
                span,
            } => {
                let local = &context_names[*index];
                let take = if *pass == Pass::Mut {
                    quote_spanned!(*span=> #local.as_mut::<#ty>(__euc_info, #index)?)
                } else {
                    quote_spanned!(*span=> #local.as_ref::<#ty>(__euc_info, #index)?)
                };
                prepare.push(quote!(let #local = #take;));
                pass_args.push(quote!(#local));
            }
            Arg::Script {
                index,
                pass,
                ty,
                span,
            } => {
                let local = format_ident!("__euc_a{index}");
                let built = quote_spanned!(*span=>
                    ::euc_reflect::__call::__arg::<#ty>(__euc_info, __euc_args, #index)?);
                match pass {
                    Pass::Value => {
                        build.push(quote!(let #local: #ty = #built;));
                        pass_args.push(quote!(#local));
                    }
                    Pass::Ref => {
                        build.push(quote!(let #local: #ty = #built;));
                        pass_args.push(quote!(&#local));
                    }
                    Pass::Mut => {
                        build.push(quote!(let mut #local: #ty = #built;));
                        pass_args.push(quote!(&mut #local));
                        write_back.push(quote!(
                            ::euc_reflect::__call::__write_back(__euc_args, #index, &#local);
                        ));
                    }
                }
            }
        }
    }
    let receiver = match (receiver, owner) {
        (Some(pass), Some(owner)) => {
            let owner = concrete(owner.clone());
            let take = match pass {
                Pass::Ref => quote!(__euc_receiver.as_ref::<#owner>(__euc_info)?),
                Pass::Mut => quote!(__euc_receiver.as_mut::<#owner>(__euc_info)?),
                Pass::Value => quote!(__euc_receiver.rebuilt::<#owner>(__euc_info)?),
            };
            prepare.push(quote!(let __euc_self = #take;));
            quote!(__euc_self,)
        }
        _ => {
            prepare.push(quote!(let _ = __euc_receiver;));
            quote!()
        }
    };
    let finish = match ret {
        Ret::Unit => quote!({
            let () = __euc_out;
            ::euc_reflect::__call::__ret_unit(__euc_result)
        }),
        Ret::Value => quote!(::euc_reflect::__call::__ret(__euc_result, __euc_out)),
        Ret::Result { ok: None, err } => {
            let span = err.span();
            let err = concrete(err.to_token_stream());
            quote_spanned!(span=>
                ::euc_reflect::__call::__ret_result_unit::<#err>(__euc_info, __euc_result, __euc_out))
        }
        Ret::Result { ok: Some(ok), err } => {
            let span = err.span();
            let err = concrete(err.to_token_stream());
            quote_spanned!(span=>
                ::euc_reflect::__call::__ret_result::<#ok, #err>(
                    __euc_info, __euc_result, __euc_out))
        }
    };
    quote!({
        // `deprecated`: the thunk names the function, and a deprecated one is still callable
        // through its `FnInfo` without warning in the crate that marks it (SCRIPT-22).
        #[allow(unused_variables, deprecated, clippy::all)]
        fn __euc_call(
            __euc_info: &::euc_reflect::FnInfo,
            __euc_frame: &mut ::euc_reflect::CallFrame<'_, '_>,
        ) -> ::core::result::Result<::euc_reflect::Value, ::euc_reflect::ReflectError> {
            let ::euc_reflect::__call::CallParts {
                receiver: __euc_receiver,
                args: __euc_args,
                result: __euc_result,
                context: [#(#context_names),*],
            } = __euc_frame.__parts::<#context_count>(__euc_info)?;
            #(#prepare)*
            #(#build)*
            let __euc_out = #callee(#receiver #(#pass_args),*);
            #(#write_back)*
            #finish
        }
        __euc_call
    })
}

fn is_pub(vis: &syn::Visibility) -> bool {
    matches!(vis, syn::Visibility::Public(_))
}

/// Takes the `#[script_api(...)]` attributes off a method, returning what they say.
fn take_method_args(attrs: &mut Vec<Attribute>, what: &str) -> Result<Option<Args>> {
    let mut found: Option<Args> = None;
    let mut kept = Vec::with_capacity(attrs.len());
    for attr in attrs.drain(..) {
        let is_ours = attr
            .path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "script_api");
        if !is_ours {
            kept.push(attr);
            continue;
        }
        if found.is_some() {
            return Err(Error::new_spanned(
                &attr,
                format!("{what} has `#[script_api]` twice"),
            ));
        }
        let tokens = match &attr.meta {
            syn::Meta::Path(_) => TokenStream::new(),
            syn::Meta::List(list) => list.tokens.clone(),
            syn::Meta::NameValue(nv) => {
                return Err(Error::new_spanned(nv, "write `#[script_api(...)]`"))
            }
        };
        found = Some(parse_args(tokens, what)?);
    }
    *attrs = kept;
    Ok(found)
}

pub(crate) fn expand(args: TokenStream, item: TokenStream) -> Result<TokenStream> {
    let item: Item = syn::parse2(item)?;
    match item {
        Item::Fn(func) => expand_fn(args, func),
        Item::Impl(block) => expand_impl(args, block),
        Item::Struct(ref s) => {
            let header = TypeHeader::new("struct", &s.attrs, &s.vis, &s.ident, &s.generics);
            expand_type(args, header, &item)
        }
        Item::Enum(ref e) => {
            let header = TypeHeader::new("enum", &e.attrs, &e.vis, &e.ident, &e.generics);
            expand_type(args, header, &item)
        }
        Item::Union(u) => Err(Error::new_spanned(
            u.union_token,
            format!(
                "script API type `{}` is a union; `#[script_api]` marks a struct or an enum \
                 that derives `Reflect`",
                u.ident.unraw()
            ),
        )),
        other => Err(Error::new_spanned(
            other,
            "`#[script_api]` goes on a public function, an inherent `impl` block, or a public \
             struct or enum that derives `Reflect`",
        )),
    }
}

/// Refuses `component`, `resource` and `event` on a function or a block: they say what a type
/// is.
fn refuse_kind(args: &Args, what: &str) -> Result<()> {
    match &args.kind {
        Some((word, span)) => Err(Error::new(
            *span,
            format!("{what}: `{word}` marks a type; put it on the struct or enum"),
        )),
        None => Ok(()),
    }
}

/// What `expand_type` reads of a struct or an enum.
struct TypeHeader<'a> {
    noun: &'static str,
    attrs: &'a [Attribute],
    vis: &'a syn::Visibility,
    ident: &'a syn::Ident,
    generics: &'a syn::Generics,
}

impl<'a> TypeHeader<'a> {
    fn new(
        noun: &'static str,
        attrs: &'a [Attribute],
        vis: &'a syn::Visibility,
        ident: &'a syn::Ident,
        generics: &'a syn::Generics,
    ) -> Self {
        Self {
            noun,
            attrs,
            vis,
            ident,
            generics,
        }
    }
}

/// `#[script_api]` on a struct or an enum (REFL-16): the item unchanged, and
/// `impl ScriptType` from its own tokens. `Reflect` is `ScriptType`'s supertrait, so a type
/// without it fails there; nothing here reads what the derive writes.
fn expand_type(args: TokenStream, header: TypeHeader, item: &Item) -> Result<TokenStream> {
    let ident = header.ident;
    let name = ident.unraw().to_string();
    let what = format!("script API type `{name}`");
    let args = parse_args(args, &what)?;
    if let Some(path) = &args.path {
        return Err(Error::new_spanned(
            path,
            format!(
                "{what}: a type's path is its reflected path; pin it with \
                 `#[reflect(path = \"...\")]`"
            ),
        ));
    }
    if let Some(call) = args.call {
        return Err(Error::new(
            call,
            format!("{what}: `call` is for a function or an `impl` block"),
        ));
    }
    if let Some(skip) = args.skip {
        return Err(Error::new(
            skip,
            format!("{what}: `skip` is for a method in a `#[script_api]` block"),
        ));
    }
    if !is_pub(header.vis) {
        return Err(Error::new_spanned(
            ident,
            format!("{what} is not `pub`; the script API is public"),
        ));
    }
    if !header.generics.params.is_empty() || header.generics.where_clause.is_some() {
        return Err(Error::new_spanned(
            header.generics,
            format!(
                "{what} is generic; a script names one concrete type, so mark a non-generic \
                 {} (a wrapper around one instantiation)",
                header.noun
            ),
        ));
    }
    let merged = merge(None, &args, &what, ident.span())?;
    let attrs = merged_attr_tokens(&merged);
    let kind = match &args.kind {
        Some((word, _)) => {
            let variant = KINDS
                .iter()
                .find(|(w, _)| w == word)
                .map(|(_, v)| format_ident!("{v}"))
                .expect("parse_args accepts only the kind words");
            quote!(.with_kind(::euc_reflect::ScriptTypeKind::#variant))
        }
        None => quote!(),
    };
    let doc = doc_text(header.attrs);
    let deprecated = deprecation(header.attrs)?;
    Ok(quote! {
        #item

        // A deprecated type is still listed; its own impl should not warn.
        #[allow(deprecated)]
        impl ::euc_reflect::ScriptType for #ident {
            const SCRIPT_TYPE: &'static ::euc_reflect::ScriptTypeInfo =
                &::euc_reflect::ScriptTypeInfo::new(<#ident as ::euc_reflect::Reflect>::type_info)
                    #kind
                    .with_attrs(#attrs)
                    .with_doc(#doc)
                    #deprecated;
        }
    })
}

fn expand_fn(args: TokenStream, mut func: syn::ItemFn) -> Result<TokenStream> {
    let name = func.sig.ident.unraw().to_string();
    let what = format!("script API function `{name}`");
    let args = parse_args(args, &what)?;
    refuse_kind(&args, &what)?;
    if let Some(skip) = args.skip {
        return Err(Error::new(
            skip,
            format!("{what}: `skip` is for a method in a `#[script_api]` block"),
        ));
    }
    if !is_pub(&func.vis) {
        return Err(Error::new_spanned(
            &func.sig.ident,
            format!("{what} is not `pub`; the script API is public"),
        ));
    }
    let merged = merge(None, &args, &what, func.sig.ident.span())?;
    let info = fn_info_tokens(&mut func.sig, &func.attrs, merged, args.path.as_ref(), None)?;
    let vis = &func.vis;
    let static_name = format_ident!("{STATIC_PREFIX}{name}");
    let doc = format!("The script API's `FnInfo` for [`{name}`]; name it with `fn_info!`.");
    Ok(quote! {
        #func

        #[doc = #doc]
        #[doc(hidden)]
        #[allow(non_upper_case_globals)]
        #vis static #static_name: ::euc_reflect::FnInfo = #info;
    })
}

fn expand_impl(args: TokenStream, mut block: syn::ItemImpl) -> Result<TokenStream> {
    let self_ty = block.self_ty.to_token_stream();
    let ty_text = self_ty.to_string().replace(' ', "");
    let what = format!("script API block `impl {ty_text}`");
    if let Some((_, path, _)) = &block.trait_ {
        return Err(Error::new_spanned(
            path,
            format!("{what} is a trait impl; `#[script_api]` goes on an inherent `impl` block"),
        ));
    }
    if !block.generics.params.is_empty() || block.generics.where_clause.is_some() {
        return Err(Error::new_spanned(
            &block.generics,
            format!("{what} is generic; a script calls one concrete type's methods"),
        ));
    }
    if let Some(unsafety) = &block.unsafety {
        return Err(Error::new_spanned(unsafety, format!("{what} is `unsafe`")));
    }
    let block_args = parse_args(args, &what)?;
    refuse_kind(&block_args, &what)?;
    if let Some(skip) = block_args.skip {
        return Err(Error::new(
            skip,
            format!("{what}: `skip` is for one method; leave the block unmarked instead"),
        ));
    }
    if let Some(path) = &block_args.path {
        return Err(Error::new_spanned(
            path,
            format!("{what}: `path` pins one method; a block's methods follow the type's reflected path"),
        ));
    }

    let mut infos = Vec::new();
    for item in &mut block.items {
        let ImplItem::Fn(method) = item else { continue };
        let name = method.sig.ident.unraw().to_string();
        let mwhat = format!("script API method `{ty_text}::{name}`");
        let own = take_method_args(&mut method.attrs, &mwhat)?;
        if let Some(own) = &own {
            refuse_kind(own, &mwhat)?;
        }
        if !is_pub(&method.vis) {
            if own.is_some() {
                return Err(Error::new_spanned(
                    &method.sig.ident,
                    format!("{mwhat} is not `pub`; the script API is public"),
                ));
            }
            continue;
        }
        let own = own.unwrap_or_default();
        if own.skip.is_some() {
            continue;
        }
        let merged = merge(Some(&block_args), &own, &mwhat, method.sig.ident.span())?;
        infos.push(fn_info_tokens(
            &mut method.sig,
            &method.attrs,
            merged,
            own.path.as_ref(),
            Some(&self_ty),
        )?);
    }

    let self_ty_tokens = &block.self_ty;
    Ok(quote! {
        #block

        impl ::euc_reflect::ScriptMethods for #self_ty_tokens {
            const SCRIPT_METHODS: &'static [::euc_reflect::FnInfo] = &[#(#infos),*];
        }
    })
}

/// `fn_info!(a::b::name)` → `&a::b::__EUC_SCRIPT_FN_name`.
pub(crate) fn fn_info(input: TokenStream) -> Result<TokenStream> {
    let mut path: syn::Path = syn::parse2(input)?;
    let Some(last) = path.segments.last_mut() else {
        return Err(Error::new(
            Span::call_site(),
            "`fn_info!` takes a function's path",
        ));
    };
    if !last.arguments.is_none() {
        return Err(Error::new_spanned(
            &last.arguments,
            "`fn_info!` takes a function's path without generic arguments",
        ));
    }
    let name = last.ident.unraw().to_string();
    last.ident = syn::Ident::new(&format!("{STATIC_PREFIX}{name}"), last.ident.span());
    Ok(quote!(&#path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(args: TokenStream, item: TokenStream) -> String {
        expand(args, item).unwrap_err().to_string()
    }

    #[test]
    fn versions_are_major_minor_with_an_optional_patch() {
        for good in ["0.4", "1.2.3", "10.0"] {
            assert!(is_version(good), "{good}");
        }
        for bad in ["1", "1.", "1.2.3.4", "v1.2", "1.x", ""] {
            assert!(!is_version(bad), "{bad}");
        }
    }

    #[test]
    fn refusals_name_the_function_and_the_parameter() {
        let generic = error(
            quote!(),
            quote!(
                pub fn pick<T>(x: T) {}
            ),
        );
        assert!(generic.contains("`pick` is generic"), "{generic}");
        let pattern = error(
            quote!(),
            quote!(
                pub fn add((a, b): (i32, i32)) {}
            ),
        );
        assert!(
            pattern.contains("`add` has a pattern parameter"),
            "{pattern}"
        );
        let slice = error(
            quote!(),
            quote!(
                pub fn sum(xs: &[i32]) {}
            ),
        );
        assert!(
            slice.contains("`sum`: parameter `xs` is a slice"),
            "{slice}"
        );
        let result = error(
            quote!(),
            quote!(
                pub fn load() -> io::Result<i32> {
                    Ok(1)
                }
            ),
        );
        assert!(
            result.contains("`load`: the return type is a `Result` without both its arguments"),
            "{result}"
        );
        let result_param = error(
            quote!(),
            quote!(
                pub fn take(r: Result<i32, ()>) {}
            ),
        );
        assert!(
            result_param.contains("`take`: parameter `r` is a `Result`"),
            "{result_param}"
        );
        let by_value = error(
            quote!(),
            quote!(
                pub fn tick(#[script_api(context)] clock: Clock) {}
            ),
        );
        assert!(
            by_value.contains("`tick`: parameter `clock` is a context parameter by value"),
            "{by_value}"
        );
        let other_mark = error(
            quote!(),
            quote!(
                pub fn tick(#[script_api(skip)] clock: &Clock) {}
            ),
        );
        assert!(
            other_mark.contains("`tick`: parameter `clock`: a parameter takes only"),
            "{other_mark}"
        );
        let on_fn = error(
            quote!(context),
            quote!(
                pub fn tick() {}
            ),
        );
        assert!(
            on_fn.contains("`tick`: `context` marks a parameter"),
            "{on_fn}"
        );
        let on_self = error(
            quote!(),
            quote!(impl S { pub fn go(#[script_api(context)] &self) {} }),
        );
        assert!(
            on_self.contains("`self` cannot be a context parameter"),
            "{on_self}"
        );
        let private = error(
            quote!(),
            quote!(
                fn hidden() {}
            ),
        );
        assert!(private.contains("`hidden` is not `pub`"), "{private}");
        let stable = error(
            quote!(stability = "stable"),
            quote!(
                pub fn go() {}
            ),
        );
        assert!(
            stable.contains("`go` is `stable` and needs `since"),
            "{stable}"
        );
        let unknown = error(
            quote!(stability = "beta"),
            quote!(
                pub fn go() {}
            ),
        );
        assert!(unknown.contains("stability `beta`"), "{unknown}");
        let reserved = error(
            quote!(attr(since = "1.0")),
            quote!(
                pub fn go() {}
            ),
        );
        assert!(reserved.contains("`since` is an argument"), "{reserved}");
        let pin = error(
            quote!(path = "game::other"),
            quote!(
                pub fn go() {}
            ),
        );
        assert!(
            pin.contains("must end in the function's name `go`"),
            "{pin}"
        );
        let selfish = error(
            quote!(),
            quote!(
                pub fn go(&self) {}
            ),
        );
        assert!(
            selfish.contains("put `#[script_api]` on its `impl` block"),
            "{selfish}"
        );
        let r#trait = error(
            quote!(),
            quote!(
                pub trait T {}
            ),
        );
        assert!(
            r#trait.contains("a public struct or enum that derives `Reflect`"),
            "{}",
            r#trait
        );
    }

    #[test]
    fn type_refusals_name_the_type() {
        for (args, item, expected) in [
            (
                quote!(),
                quote!(
                    struct Hidden;
                ),
                "script API type `Hidden` is not `pub`",
            ),
            (
                quote!(),
                quote!(
                    pub struct Boxed<T>(T);
                ),
                "script API type `Boxed` is generic",
            ),
            (
                quote!(),
                quote!(
                    pub union Bits {
                        a: u32,
                    }
                ),
                "script API type `Bits` is a union",
            ),
            (
                quote!(resource, event),
                quote!(
                    pub struct Clock;
                ),
                "`Clock` is marked both `resource` and `event`",
            ),
            (
                quote!(path = "a::Clock"),
                quote!(
                    pub struct Clock;
                ),
                "`Clock`: a type's path is its reflected path",
            ),
            (
                quote!(call),
                quote!(
                    pub enum Mode {
                        A,
                    }
                ),
                "`Mode`: `call` is for a function",
            ),
            (
                quote!(skip),
                quote!(
                    pub struct Clock;
                ),
                "`Clock`: `skip` is for a method",
            ),
            (
                quote!(stability = "stable"),
                quote!(
                    pub struct Clock;
                ),
                "`Clock` is `stable` and needs `since",
            ),
            (
                quote!(stability = "frozen"),
                quote!(
                    pub struct Clock;
                ),
                "`Clock` has stability `frozen`",
            ),
            (
                quote!(singleton),
                quote!(
                    pub struct Clock;
                ),
                "`Clock` has unknown `#[script_api]` argument `singleton`",
            ),
        ] {
            let message = error(args, item);
            assert!(message.contains(expected), "{message:?} lacks {expected:?}");
        }
    }

    #[test]
    fn kinds_are_refused_on_functions_blocks_and_methods() {
        let func = error(
            quote!(event),
            quote!(
                pub fn fire() {}
            ),
        );
        assert!(
            func.contains("function `fire`: `event` marks a type"),
            "{func}"
        );
        let block = error(
            quote!(resource),
            quote!(impl Clock { pub fn tick(&mut self) {} }),
        );
        assert!(
            block.contains("`impl Clock`: `resource` marks a type"),
            "{block}"
        );
        let method = error(
            quote!(),
            quote!(impl Clock { #[script_api(component)] pub fn tick(&mut self) {} }),
        );
        assert!(
            method.contains("method `Clock::tick`: `component` marks a type"),
            "{method}"
        );
    }

    #[test]
    fn a_type_gets_script_type_and_keeps_its_tokens() {
        let out = expand(
            quote!(
                event,
                stability = "stable",
                since = "1.0",
                attr(group = "g")
            ),
            quote!(
                #[derive(Reflect)]
                pub enum Signal {
                    Started,
                }
            ),
        )
        .unwrap()
        .to_string();
        for needle in [
            "# [derive (Reflect)] pub enum Signal",
            "impl :: euc_reflect :: ScriptType for Signal",
            "ScriptTypeKind :: Event",
            "\"stability\"",
            "\"stable\"",
            "\"since\"",
            "\"group\"",
        ] {
            assert!(out.contains(needle), "{needle} missing from {out}");
        }
        // A plain value names no kind and keeps the default.
        let plain = expand(
            quote!(),
            quote!(
                pub struct Meter;
            ),
        )
        .unwrap()
        .to_string();
        assert!(!plain.contains("with_kind"), "{plain}");
        assert!(plain.contains("\"experimental\""), "{plain}");
    }

    #[test]
    fn block_refusals_name_the_method() {
        let tr = error(
            quote!(),
            quote!(impl Clone for S { fn clone(&self) -> S { S } }),
        );
        assert!(tr.contains("`impl S` is a trait impl"), "{tr}");
        let generic = error(
            quote!(),
            quote!(
                impl<T> W<T> {}
            ),
        );
        assert!(generic.contains("is generic"), "{generic}");
        let private = error(
            quote!(),
            quote!(impl S {
                #[script_api(stability = "internal")]
                fn hidden(&self) {}
            }),
        );
        assert!(private.contains("`S::hidden` is not `pub`"), "{private}");
        let typed = error(quote!(), quote!(impl S { pub fn take(self: Box<Self>) {} }));
        assert!(typed.contains("`S::take` takes a typed `self`"), "{typed}");
        let borrowed = error(
            quote!(),
            quote!(impl S { pub fn get(&self) -> &i32 { &1 } }),
        );
        assert!(
            borrowed.contains("`S::get` returns a reference"),
            "{borrowed}"
        );
    }

    #[test]
    fn method_args_override_the_block_key_by_key() {
        let block = parse_args(
            quote!(
                stability = "stable",
                since = "1.0",
                attr(group = "a"),
                attr(x)
            ),
            "b",
        )
        .unwrap();
        let own = parse_args(quote!(stability = "internal", attr(group = "b")), "m").unwrap();
        let merged = merge(Some(&block), &own, "m", Span::call_site()).unwrap();
        assert_eq!(merged.stability, "internal");
        assert_eq!(merged.since.as_deref(), Some("1.0"));
        let keys: Vec<(&str, Option<&str>)> = merged
            .attrs
            .iter()
            .map(|a| (a.key.as_str(), a.value.as_deref()))
            .collect();
        assert_eq!(keys, [("x", None), ("group", Some("b"))]);
    }

    #[test]
    fn call_generates_a_thunk_and_only_call_does() {
        let item = quote!(
            pub fn add(a: i64, #[script_api(context)] host: &mut Host) -> Result<i64, E> {
                Ok(a)
            }
        );
        let plain = expand(quote!(), item.clone()).unwrap().to_string();
        assert!(!plain.contains("with_call"), "{plain}");
        assert!(plain.contains("with_fallible"), "{plain}");
        assert!(plain.contains("with_context"), "{plain}");
        // The mark is taken off the parameter.
        assert!(!plain.contains("script_api (context)"), "{plain}");
        let called = expand(quote!(call), item).unwrap().to_string();
        assert!(called.contains("with_call"), "{called}");
        assert!(called.contains("__ret_result"), "{called}");
        let block = expand(
            quote!(call),
            quote!(impl S { pub fn get(&self) -> Self { todo!() } }),
        )
        .unwrap()
        .to_string();
        // In the nested thunk `Self` is the block's type.
        assert!(block.contains("as_ref :: < S >"), "{block}");
        assert!(
            block.contains("__ret (__euc_result , __euc_out)"),
            "{block}"
        );
    }

    #[test]
    fn fn_info_names_the_hidden_static() {
        let out = fn_info(quote!(a::b::r#apply)).unwrap().to_string();
        assert_eq!(out, "& a :: b :: __EUC_SCRIPT_FN_apply");
    }
}
