//! `#[derive(Replicated)]` and `#[rpc(..)]`. Use them through `euc_replication`, which
//! re-exports both; the generated code names `::euc_replication`.
//!
//! Both read their arguments as the reflection spec's canonical text (REFL-04), the same text
//! `derive(Reflect)` stores in `TypeInfo::attrs`, and check them with replication's key table
//! (`euc_replication_attrs`), which REPL-02's runtime parse also uses. The tokens are read here
//! only to refuse a value written as the wrong kind (`profile = pawn`, `priority = "1"`), which
//! canonical text cannot tell apart. The output depends only on the input tokens.

#![forbid(unsafe_code)]

use euc_replication_attrs::{
    parse_replicated, parse_rpc, replicated_key, token_kind_error, AttrError, Condition, Direction,
    Stream, ValueKind,
};
use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser};
use syn::spanned::Spanned;
use syn::{parse_macro_input, Attribute, Data, DeriveInput, Error, Lit, Result, Token};

/// Implements `euc_replication::Replicated` from the type's one `#[replicated(..)]`.
///
/// `net` is declared too, as the REFL-04 decision chose; only `NetCodec` and `Reflect` read it.
#[proc_macro_derive(Replicated, attributes(replicated, net))]
pub fn derive_replicated(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand_replicated(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Implements `euc_replication::Rpc` for the struct or enum it is on, which it leaves as it is.
///
/// On a function it keeps the function and generates the message: a struct named for the
/// function in `PascalCase`, with a public field per parameter (a parameter's `#[net(..)]`
/// moves to its field), deriving `NetCodec`, `Clone`, `Debug` and `PartialEq`, implementing
/// `Rpc`, with a `call(self)` that calls the function with the fields. The crate needs
/// `euc_transport` for the derive.
#[proc_macro_attribute]
pub fn rpc(
    args: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    let item = TokenStream::from(item);
    match expand_rpc(args.into(), item.clone()) {
        Ok(out) => out.into(),
        // Keep the item, so one mistake gives one error; a function loses its parameters'
        // `#[net(..)]`, which nothing else reads.
        Err(e) => {
            let e = e.into_compile_error();
            let item = match syn::parse2::<syn::Item>(item.clone()) {
                Ok(syn::Item::Fn(mut f)) => {
                    strip_net(&mut f);
                    quote!(#f)
                }
                _ => item,
            };
            quote!(#item #e).into()
        }
    }
}

/// How a value was written. Canonical text cannot tell `10` from `"10"`, so the macros keep
/// this to refuse the wrong spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Written {
    Word,
    Number,
    Str,
    Bool,
    Range,
}

/// One `key` or `key = value`, its value as REFL-04 canonical text.
struct Arg {
    key: String,
    key_span: Span,
    value: Option<String>,
    value_span: Span,
    written: Option<Written>,
}

fn grammar_error(span: Span, ns: &str, key: &str, place: &str) -> Error {
    if replicated_key(key).is_some() || key == "max_per_second" {
        // A known key: say what it takes. `condition = Custom(X)` lands here.
        return Error::new(span, format!("{place}: {}", token_kind_error(key)));
    }
    Error::new(
        span,
        format!(
            "{place}: `{ns}` value of `{key}` is not a literal, a name or a range such as \
             `0..=200`; see the attribute value grammar in the reflection spec"
        ),
    )
}

/// The suffixes Rust gives number literals; the canonical text drops them (as REFL-04 does).
const NUMERIC_SUFFIXES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32",
    "f64",
];

/// Names what is being read, for messages.
struct Ctx<'a> {
    ns: &'a str,
    place: &'a str,
}

/// An optional number as canonical text: `None` when the next token cannot start one.
fn parse_number(input: ParseStream, cx: &Ctx, key: &str) -> Result<Option<String>> {
    let start = input.span();
    let negative = input.peek(Token![-]);
    if negative {
        input.parse::<Token![-]>()?;
    }
    let (digits, suffix, span) = if input.peek(syn::LitInt) {
        let lit = input.parse::<syn::LitInt>()?;
        (
            lit.base10_digits().to_string(),
            lit.suffix().to_string(),
            lit.span(),
        )
    } else if input.peek(syn::LitFloat) {
        let lit = input.parse::<syn::LitFloat>()?;
        (
            lit.base10_digits().to_string(),
            lit.suffix().to_string(),
            lit.span(),
        )
    } else if negative {
        return Err(grammar_error(start, cx.ns, key, cx.place));
    } else {
        return Ok(None);
    };
    if !suffix.is_empty() && !NUMERIC_SUFFIXES.contains(&suffix.as_str()) {
        return Err(Error::new(
            span,
            format!(
                "{}: `{}` value of `{key}` has suffix `{suffix}`, which is not a Rust number type",
                cx.place, cx.ns
            ),
        ));
    }
    Ok(Some(if negative {
        format!("-{digits}")
    } else {
        digits
    }))
}

fn parse_range_op(input: ParseStream) -> Result<&'static str> {
    if input.peek(Token![..=]) {
        input.parse::<Token![..=]>()?;
        Ok("..=")
    } else {
        input.parse::<Token![..]>()?;
        Ok("..")
    }
}

/// A value as REFL-04 canonical text: the same forms and spellings reflection stores.
fn parse_value(input: ParseStream, cx: &Ctx, key: &str) -> Result<(String, Written)> {
    let start = input.span();
    let (text, written) = if input.peek(Token![..=]) || input.peek(Token![..]) {
        let op = parse_range_op(input)?;
        let end = parse_number(input, cx, key)?.ok_or_else(|| {
            Error::new(
                start,
                format!("{}: the range of `{key}` needs an end", cx.place),
            )
        })?;
        (format!("{op}{end}"), Written::Range)
    } else if input.peek(Lit) && !input.peek(syn::LitInt) && !input.peek(syn::LitFloat) {
        match input.parse::<Lit>()? {
            Lit::Str(s) if s.suffix().is_empty() => (s.value(), Written::Str),
            Lit::Bool(b) => (b.value.to_string(), Written::Bool),
            _ => return Err(grammar_error(start, cx.ns, key, cx.place)),
        }
    } else if input.peek(Token![-]) || input.peek(syn::LitInt) || input.peek(syn::LitFloat) {
        let number = parse_number(input, cx, key)?
            .ok_or_else(|| grammar_error(start, cx.ns, key, cx.place))?;
        if input.peek(Token![..=]) || input.peek(Token![..]) {
            let op = parse_range_op(input)?;
            let end = match parse_number(input, cx, key)? {
                Some(end) => end,
                None if op == ".." => String::new(),
                None => {
                    return Err(Error::new(
                        start,
                        format!(
                            "{}: the range of `{key}` needs an end after `..=`",
                            cx.place
                        ),
                    ))
                }
            };
            (format!("{number}{op}{end}"), Written::Range)
        } else {
            (number, Written::Number)
        }
    } else if input.peek(syn::Ident) && !input.peek(Token![_]) {
        let path: syn::Path = input.call(syn::Path::parse_mod_style)?;
        if path.leading_colon.is_some() {
            return Err(grammar_error(start, cx.ns, key, cx.place));
        }
        let text = path
            .segments
            .iter()
            .map(|s| s.ident.unraw().to_string())
            .collect::<Vec<_>>()
            .join("::");
        (text, Written::Word)
    } else {
        return Err(grammar_error(start, cx.ns, key, cx.place));
    };
    if !input.is_empty() && !input.peek(Token![,]) {
        return Err(grammar_error(start, cx.ns, key, cx.place));
    }
    Ok((text, written))
}

fn parse_args(input: ParseStream, cx: &Ctx) -> Result<Vec<Arg>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let path: syn::Path = input.call(syn::Path::parse_mod_style)?;
        let ident = match path.get_ident() {
            Some(ident) if !ident.to_string().starts_with("r#") => ident.clone(),
            _ => {
                return Err(Error::new_spanned(
                    &path,
                    format!(
                        "{}: a `{}` key is one plain word, such as `stream`",
                        cx.place, cx.ns
                    ),
                ))
            }
        };
        let key = ident.to_string();
        let (value, value_span, written) = if input.peek(Token![=]) {
            input.parse::<Token![=]>()?;
            let span = input.span();
            let (text, written) = parse_value(input, cx, &key)?;
            (Some(text), span, Some(written))
        } else if input.peek(syn::token::Paren) {
            return Err(Error::new(
                input.span(),
                format!(
                    "{}: `{}` key `{key}` takes `{key} = value`, not a nested list",
                    cx.place, cx.ns
                ),
            ));
        } else {
            (None, ident.span(), None)
        };
        out.push(Arg {
            key,
            key_span: ident.span(),
            value,
            value_span,
            written,
        });
        if input.is_empty() {
            break;
        }
        input.parse::<Token![,]>()?;
    }
    Ok(out)
}

/// Whether a value written as `written` may be what `kind` asks for.
fn kind_matches(kind: ValueKind, written: Written) -> bool {
    matches!(
        (kind, written),
        (ValueKind::Word, Written::Word)
            | (ValueKind::Number, Written::Number)
            | (ValueKind::Str, Written::Str)
    )
}

/// Refuses a known key's value written as the wrong token kind.
fn check_kinds(args: &[Arg], place: &str) -> Result<()> {
    for arg in args {
        let Some(written) = arg.written else {
            continue;
        };
        let kind = match replicated_key(&arg.key) {
            Some(key) => key.value_kind(),
            None if arg.key == "max_per_second" => ValueKind::Number,
            None => continue,
        };
        if !kind_matches(kind, written) {
            return Err(Error::new(
                arg.value_span,
                format!("{place}: {}", token_kind_error(&arg.key)),
            ));
        }
    }
    Ok(())
}

fn attr_error(error: &AttrError, args: &[Arg], fallback: Span, place: &str) -> Error {
    let span = args
        .iter()
        .rev()
        .find(|a| a.key == error.key())
        .map(|a| {
            if error.blames_value() {
                a.value_span
            } else {
                a.key_span
            }
        })
        .unwrap_or(fallback);
    Error::new(span, format!("{place}: {error}"))
}

fn args_of(args: &[Arg]) -> impl Iterator<Item = (&str, Option<&str>)> {
    args.iter().map(|a| (a.key.as_str(), a.value.as_deref()))
}

/// Refuses generic parameters of any kind.
fn refuse_generics(generics: &syn::Generics, what: &str, place: &str) -> Result<()> {
    if generics.params.is_empty() {
        return Ok(());
    }
    Err(Error::new_spanned(
        generics,
        format!(
            "{place}: {what} does not take generic parameters (type, lifetime or const); write \
             it on a type without them"
        ),
    ))
}

fn expand_replicated(input: &DeriveInput) -> Result<TokenStream> {
    let ident = &input.ident;
    let place = format!("type `{}`", ident.unraw());
    if let Data::Union(data) = &input.data {
        return Err(Error::new(
            data.union_token.span,
            format!("{place}: `derive(Replicated)` is for a struct or enum, not a union"),
        ));
    }
    refuse_generics(&input.generics, "`derive(Replicated)`", &place)?;

    let attrs: Vec<&Attribute> = input
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("replicated"))
        .collect();
    let attr = match attrs.as_slice() {
        [] => {
            return Err(Error::new(
                ident.span(),
                format!(
                    "{place} derives `Replicated` but has no `#[replicated]`; add \
                     `#[replicated]` for the defaults or `#[replicated(key = value, ..)]`, after \
                     the `#[derive(..)]`"
                ),
            ))
        }
        [one] => *one,
        [_, second, ..] => {
            return Err(Error::new_spanned(
                second,
                format!("{place} has more than one `#[replicated]`; put every key in one"),
            ))
        }
    };
    let cx = Ctx {
        ns: "replicated",
        place: &place,
    };
    let args = match &attr.meta {
        syn::Meta::Path(_) => Vec::new(),
        syn::Meta::List(list) => {
            let args = (|input: ParseStream| parse_args(input, &cx)).parse2(list.tokens.clone())?;
            if args.is_empty() {
                return Err(Error::new_spanned(
                    attr,
                    format!(
                        "{place}: `#[replicated()]` is empty; write `#[replicated]` for no keys"
                    ),
                ));
            }
            args
        }
        syn::Meta::NameValue(_) => {
            return Err(Error::new_spanned(
                attr,
                format!("{place}: write `#[replicated(key = value, ...)]`"),
            ))
        }
    };
    check_kinds(&args, &place)?;
    let spec =
        parse_replicated(args_of(&args)).map_err(|e| attr_error(&e, &args, attr.span(), &place))?;

    // Always in this order, whatever order the source uses, so `DESC` reads the same.
    let given = |name: &str| args.iter().any(|a| a.key == name);
    let mut calls = TokenStream::new();
    if given("stream") {
        let v = match spec.stream {
            Stream::Snapshot => quote!(Snapshot),
            Stream::Event => quote!(Event),
        };
        calls.extend(quote!(.with_stream(::euc_replication::StreamKind::#v)));
    }
    if given("condition") {
        let v = match spec.condition {
            Condition::All => quote!(All),
            Condition::OwnerOnly => quote!(OwnerOnly),
            Condition::SkipOwner => quote!(SkipOwner),
            Condition::TeamOnly => quote!(TeamOnly),
        };
        calls.extend(quote!(.with_condition(::euc_replication::ReplicationCondition::#v)));
    }
    if given("priority") {
        let bits = proc_macro2::Literal::u32_suffixed(spec.priority.to_bits());
        calls.extend(quote!(.with_priority(::core::primitive::f32::from_bits(#bits))));
    }
    if let Some(hz) = spec.max_hz {
        let hz = proc_macro2::Literal::u16_suffixed(hz);
        calls.extend(quote!(.with_max_hz(#hz)));
    }
    if let Some(profile) = spec.profile {
        calls.extend(quote!(.with_profile(#profile)));
    }
    if spec.owner_exact {
        calls.extend(quote!(.with_owner_exact()));
    }
    Ok(quote! {
        impl ::euc_replication::Replicated for #ident {
            // The reflected path, from the same tokens as `TypeInfo::path` (ECS-22): a
            // `#[reflect(path = "...")]` pin is read once, by `derive(Reflect)`.
            const NAME: &'static str = <Self as ::euc_reflect::__derive::TypePath>::PATH;
            const DESC: ::euc_replication::ReplicatedDesc =
                ::euc_replication::ReplicatedDesc::DEFAULT #calls;
        }
    })
}

fn expand_rpc(args: TokenStream, item: TokenStream) -> Result<TokenStream> {
    let item: syn::Item = syn::parse2(item)?;
    let (ident, generics) = match &item {
        syn::Item::Struct(s) => (&s.ident, &s.generics),
        syn::Item::Enum(e) => (&e.ident, &e.generics),
        syn::Item::Fn(f) => return expand_rpc_fn(args, f.clone()),
        syn::Item::Union(u) => {
            return Err(Error::new(
                u.union_token.span,
                format!(
                    "type `{}`: `#[rpc]` is for a struct or enum, not a union",
                    u.ident.unraw()
                ),
            ))
        }
        other => {
            return Err(Error::new_spanned(
                other,
                "`#[rpc]` goes on a struct or enum",
            ))
        }
    };
    let name = ident.unraw().to_string();
    let place = format!("RPC `{name}`");
    refuse_generics(generics, "`#[rpc]`", &place)?;
    let cx = Ctx {
        ns: "rpc",
        place: &place,
    };
    let parsed = (|input: ParseStream| parse_args(input, &cx)).parse2(args.clone())?;
    check_kinds(&parsed, &place)?;
    let fallback = if args.is_empty() {
        ident.span()
    } else {
        args.span()
    };
    let spec =
        parse_rpc(args_of(&parsed)).map_err(|e| attr_error(&e, &parsed, fallback, &place))?;
    let imp = rpc_impl(ident, &name, &spec, &item_words(&item), &item_types(&item));
    Ok(quote! {
        #item
        #imp
    })
}

/// The words of a struct's or enum's fields for `Rpc::FIELDS` (REPL-29): each variant's name,
/// and each field's name (a tuple field has none) and type as written, in source order.
fn item_words(item: &syn::Item) -> Vec<String> {
    let mut words = Vec::new();
    let mut fields = |fields: &syn::Fields| {
        for field in fields {
            if let Some(ident) = &field.ident {
                words.push(ident.unraw().to_string());
            }
            words.push(type_words(&field.ty));
        }
    };
    match item {
        syn::Item::Struct(s) => fields(&s.fields),
        syn::Item::Enum(e) => {
            for v in &e.variants {
                fields(&v.fields);
            }
        }
        _ => {}
    }
    if let syn::Item::Enum(e) = item {
        let names: Vec<String> = e
            .variants
            .iter()
            .map(|v| v.ident.unraw().to_string())
            .collect();
        words.splice(0..0, names);
    }
    words
}

/// Each field of a struct or enum for `Rpc::field_types` (REPL-29, review S1): where it is
/// (`field`, `Variant.field`, a tuple field by its index) and its type, in source order.
fn item_types(item: &syn::Item) -> Vec<(String, syn::Type)> {
    let mut out = Vec::new();
    let mut fields = |prefix: Option<String>, fields: &syn::Fields| {
        for (i, field) in fields.iter().enumerate() {
            let name = match &field.ident {
                Some(ident) => ident.unraw().to_string(),
                None => i.to_string(),
            };
            let at = match &prefix {
                Some(p) => format!("{p}.{name}"),
                None => name,
            };
            out.push((at, field.ty.clone()));
        }
    };
    match item {
        syn::Item::Struct(s) => fields(None, &s.fields),
        syn::Item::Enum(e) => {
            for v in &e.variants {
                fields(Some(v.ident.unraw().to_string()), &v.fields);
            }
        }
        _ => {}
    }
    out
}

/// A type as written, without the spaces `quote` puts between tokens.
fn type_words(ty: &syn::Type) -> String {
    quote!(#ty).to_string().replace(' ', "")
}

/// The `Rpc` impl for `ident`, named `name`, whose fields read as `words`.
fn rpc_impl(
    ident: &syn::Ident,
    name: &str,
    spec: &euc_replication_attrs::RpcSpec,
    words: &[String],
    types: &[(String, syn::Type)],
) -> TokenStream {
    let probes = types.iter().map(|(at, ty)| {
        let written = type_words(ty);
        quote! {
            ::euc_replication::RpcFieldType {
                at: #at,
                type_name: #written,
                info: (&::euc_replication::TypeProbe::<#ty>(::core::marker::PhantomData))
                    .probe_info(),
            }
        }
    });
    let direction = match spec.direction {
        Direction::ToServer => quote!(ToServer),
        Direction::ToClient => quote!(ToClient),
        Direction::Multicast => quote!(Multicast),
    };
    let reliable = spec.reliable;
    let max = proc_macro2::Literal::u16_suffixed(spec.max_per_second.unwrap_or(0));
    quote! {
        impl ::euc_replication::Rpc for #ident {
            const NAME: &'static str = ::core::concat!(::core::module_path!(), "::", #name);
            const DIRECTION: ::euc_replication::RpcDirection =
                ::euc_replication::RpcDirection::#direction;
            const RELIABLE: bool = #reliable;
            const MAX_PER_SECOND: u16 = #max;
            const FIELDS: ::core::option::Option<&'static [&'static str]> =
                ::core::option::Option::Some(&[#(#words),*]);
            fn field_types() -> ::core::option::Option<
                ::std::vec::Vec<::euc_replication::RpcFieldType>,
            > {
                #[allow(unused_imports)]
                use ::euc_replication::{ProbeOpaque as _, ProbeReflected as _};
                ::core::option::Option::Some(::std::vec![#(#probes),*])
            }
        }
    }
}

/// Removes `#[net(..)]` from the function's parameters.
fn strip_net(f: &mut syn::ItemFn) {
    for input in &mut f.sig.inputs {
        if let syn::FnArg::Typed(p) = input {
            p.attrs.retain(|a| !a.path().is_ident("net"));
        }
    }
}

/// `request_reload` as `RequestReload`.
fn pascal_case(name: &str) -> String {
    name.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .collect()
}

/// The function form of `#[rpc]`.
fn expand_rpc_fn(args: TokenStream, mut f: syn::ItemFn) -> Result<TokenStream> {
    let fn_name = f.sig.ident.unraw().to_string();
    let place = format!("function `{fn_name}`");
    let struct_name = pascal_case(&fn_name);
    if struct_name.is_empty() {
        return Err(Error::new_spanned(
            &f.sig.ident,
            format!("{place}: `#[rpc]` needs a function name with a letter, to name the message"),
        ));
    }
    if let Some(token) = &f.sig.asyncness {
        return Err(Error::new_spanned(
            token,
            format!("{place}: `#[rpc]` does not take an `async` function"),
        ));
    }
    if !f.sig.generics.params.is_empty() || f.sig.generics.where_clause.is_some() {
        return Err(Error::new_spanned(
            &f.sig.generics,
            format!(
                "{place}: `#[rpc]` does not take generic parameters (type, lifetime or const) or \
                 a `where` clause"
            ),
        ));
    }
    if let Some(v) = &f.sig.variadic {
        return Err(Error::new_spanned(
            v,
            format!("{place}: `#[rpc]` does not take a variadic function"),
        ));
    }
    let mut fields = Vec::new();
    let mut words = Vec::new();
    let mut types: Vec<(String, syn::Type)> = Vec::new();
    for input in &f.sig.inputs {
        let p = match input {
            syn::FnArg::Receiver(r) => {
                return Err(Error::new_spanned(
                    r,
                    format!("{place}: `#[rpc]` does not take `self`; put it on a free function"),
                ))
            }
            syn::FnArg::Typed(p) => p,
        };
        let ident = match &*p.pat {
            syn::Pat::Ident(pi) if pi.by_ref.is_none() && pi.subpat.is_none() => &pi.ident,
            other => {
                return Err(Error::new_spanned(
                    other,
                    format!(
                        "{place}: parameter `{}` is a pattern; `#[rpc]` takes a plain name for \
                         each parameter, which names its field",
                        quote!(#other)
                    ),
                ))
            }
        };
        if contains_impl_trait(&p.ty) {
            return Err(Error::new_spanned(
                &p.ty,
                format!(
                    "{place}: parameter `{}` is `impl Trait`; `#[rpc]` needs a concrete type for \
                     its field",
                    ident.unraw()
                ),
            ));
        }
        let net: Vec<&Attribute> = p
            .attrs
            .iter()
            .filter(|a| a.path().is_ident("net"))
            .collect();
        let ty = &p.ty;
        words.push(ident.unraw().to_string());
        words.push(type_words(ty));
        types.push((ident.unraw().to_string(), (**ty).clone()));
        fields.push((ident.clone(), quote!(#(#net)* pub #ident: #ty)));
    }
    let name_ident = syn::Ident::new(&struct_name, f.sig.ident.span());
    let place = format!("RPC `{struct_name}`");
    let cx = Ctx {
        ns: "rpc",
        place: &place,
    };
    let parsed = (|input: ParseStream| parse_args(input, &cx)).parse2(args.clone())?;
    check_kinds(&parsed, &place)?;
    let fallback = if args.is_empty() {
        f.sig.ident.span()
    } else {
        args.span()
    };
    let spec =
        parse_rpc(args_of(&parsed)).map_err(|e| attr_error(&e, &parsed, fallback, &place))?;
    strip_net(&mut f);
    let vis = &f.vis;
    let fn_ident = &f.sig.ident;
    let output = &f.sig.output;
    let decls = fields.iter().map(|(_, decl)| decl);
    let names = fields.iter().map(|(ident, _)| ident);
    let doc = format!("The message of RPC function `{fn_name}`, from `#[rpc]`.");
    let rpc = rpc_impl(&name_ident, &struct_name, &spec, &words, &types);
    Ok(quote! {
        #f

        #[doc = #doc]
        #[derive(
            ::euc_transport::NetCodec,
            ::core::clone::Clone,
            ::core::fmt::Debug,
            ::core::cmp::PartialEq,
        )]
        #vis struct #name_ident {
            #(#decls,)*
        }

        impl #name_ident {
            /// Calls the function with the fields.
            #[allow(dead_code)]
            #vis fn call(self) #output {
                #fn_ident(#(self.#names),*)
            }
        }

        #rpc
    })
}

/// Whether `ty` holds an `impl Trait` anywhere.
fn contains_impl_trait(ty: &syn::Type) -> bool {
    struct Find(bool);
    impl<'ast> syn::visit::Visit<'ast> for Find {
        fn visit_type_impl_trait(&mut self, _: &'ast syn::TypeImplTrait) {
            self.0 = true;
        }
    }
    let mut find = Find(false);
    syn::visit::visit_type(&mut find, ty);
    find.0
}

#[cfg(test)]
mod tests;
