//! `#[derive(PredictedComponent)]` (NETC-12) and `#[derive(Interpolated)]` (NETC-17, `interp.rs`). Use it through `euc_netcode`, which re-exports it;
//! the generated code names `::euc_netcode`.
//!
//! The type carries one `#[predicted]` (or `#[predicted(pose)]`), and each quantised field a
//! `#[predict(tolerance = ..)]`. `derive(Reflect)` stores both as foreign attributes
//! (`predicted`, `predicted.pose`, `predict.tolerance`), which is how replication finds predicted
//! fields with no crate edge to netcode (REPL-25).
//!
//! The derive writes `PredictedComponent::matches`: a field with a tolerance matches within it,
//! and every other compared field by `==`. A field's codec step comes from its `#[net(..)]` keys
//! through transport's key table, so it is the step the wire uses:
//! - only an `f32` sent with `range` and `precision` or `bits` has a step;
//! - a type with such a field needs `#[replicated(owner_exact)]` (REPL-25), so the entity's owner
//!   gets the field's exact value and a corrected client carries no quantisation;
//! - such a field needs a tolerance, which may be below its step: the owner compares exact
//!   values. A client predicting an entity it does not own yet still gets the quantised codec,
//!   so a game that predicts such entities keeps the tolerance at least the step (NETC-12);
//! - a tolerance on a field without a step is refused, since that field arrives exact;
//! - fields reflection skips (`#[reflect(skip)]`) are not sent, so they are not compared.
//!
//! A field whose own type quantises inside its `NetCodec` (a nested struct of ranged `f32`s)
//! has no step this derive can see: it compiles and compares by `==`, which holds for its owner
//! once the type is `owner_exact` (the nested type's derived codec has an exact form too).
//!
//! An enum compares by `==` and takes no `#[predict]`. With `pose`, `visual_error` and
//! `body_pose` come from the type's `PredictedPose` impl (`pose_error` and `pose_body`). The
//! output depends only on the input tokens.

#![forbid(unsafe_code)]

use euc_transport_attrs::FieldCodec;
use proc_macro2::{Span, TokenStream, TokenTree};
use quote::quote;
use syn::parse::{ParseStream, Parser};
use syn::{parse_macro_input, Attribute, Data, DeriveInput, Error, Fields, Result, Token};

/// Implements `euc_netcode::PredictedComponent` from `#[predicted]` and the fields'
/// `#[predict(tolerance = ..)]`.
#[proc_macro_derive(PredictedComponent, attributes(predicted, predict))]
pub fn derive_predicted(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Implements `euc_netcode::Interpolated` field by field (NETC-17): see `interp.rs` for the
/// rules.
#[proc_macro_derive(Interpolated, attributes(interpolated, interpolate))]
pub fn derive_interpolated(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    interp::expand(&input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

mod interp;

/// One `key` or `key = value`: the value as REFL-04 canonical text when it is a number or a range
/// of numbers, `None` when bare, and `Other` for anything else (another derive reports it).
#[derive(Debug, PartialEq)]
enum Value {
    Bare,
    Text(String),
    Other,
}

struct Arg {
    key: String,
    key_span: Span,
    value: Value,
    value_span: Span,
}

fn number(input: ParseStream) -> Result<Option<String>> {
    let negative = input.peek(Token![-]);
    if negative {
        input.parse::<Token![-]>()?;
    }
    let digits = if input.peek(syn::LitInt) {
        input.parse::<syn::LitInt>()?.base10_digits().to_string()
    } else if input.peek(syn::LitFloat) {
        input.parse::<syn::LitFloat>()?.base10_digits().to_string()
    } else {
        return Ok(None);
    };
    Ok(Some(if negative {
        format!("-{digits}")
    } else {
        digits
    }))
}

fn range_op(input: ParseStream) -> Result<Option<&'static str>> {
    if input.peek(Token![..=]) {
        input.parse::<Token![..=]>()?;
        Ok(Some("..="))
    } else if input.peek(Token![..]) {
        input.parse::<Token![..]>()?;
        Ok(Some(".."))
    } else {
        Ok(None)
    }
}

/// Skips to the next `,` at this level.
fn skip_value(input: ParseStream) -> Result<()> {
    while !input.is_empty() && !input.peek(Token![,]) {
        input.parse::<TokenTree>()?;
    }
    Ok(())
}

fn value(input: ParseStream) -> Result<Value> {
    let fork = input.fork();
    let text = (|| -> Result<Option<String>> {
        let start = if fork.peek(Token![..=]) || fork.peek(Token![..]) {
            String::new()
        } else {
            match number(&fork)? {
                Some(n) => n,
                None => return Ok(None),
            }
        };
        let Some(op) = range_op(&fork)? else {
            return Ok(Some(start));
        };
        let end = number(&fork)?.unwrap_or_default();
        Ok(Some(format!("{start}{op}{end}")))
    })();
    match text {
        Ok(Some(text)) if fork.is_empty() || fork.peek(Token![,]) => {
            use syn::parse::discouraged::Speculative;
            input.advance_to(&fork);
            Ok(Value::Text(text))
        }
        _ => {
            skip_value(input)?;
            Ok(Value::Other)
        }
    }
}

fn args(input: ParseStream) -> Result<Vec<Arg>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let key: syn::Ident = input.parse()?;
        let value_span = input.span();
        let value = if input.peek(Token![=]) {
            input.parse::<Token![=]>()?;
            value(input)?
        } else if input.is_empty() || input.peek(Token![,]) {
            Value::Bare
        } else {
            skip_value(input)?;
            Value::Other
        };
        out.push(Arg {
            key: key.to_string(),
            key_span: key.span(),
            value,
            value_span,
        });
        if input.is_empty() {
            break;
        }
        input.parse::<Token![,]>()?;
    }
    Ok(out)
}

/// The arguments of `attr(..)`; a bare `attr` has none.
fn attr_args(attr: &Attribute) -> Result<Option<Vec<Arg>>> {
    match &attr.meta {
        syn::Meta::Path(_) => Ok(None),
        syn::Meta::List(list) => Ok(Some(args.parse2(list.tokens.clone())?)),
        syn::Meta::NameValue(_) => Err(Error::new_spanned(
            attr,
            "write `#[predicted]`, `#[predicted(pose)]` or `#[predict(tolerance = ..)]`",
        )),
    }
}

/// Whether `#[reflect(..)]` lists a bare `skip`, as `derive(NetCodec)` reads it.
fn is_skipped(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("reflect"))
        .filter_map(|a| match &a.meta {
            syn::Meta::List(list) => Some(list.tokens.clone()),
            _ => None,
        })
        .any(|tokens| {
            let trees: Vec<TokenTree> = tokens.into_iter().collect();
            trees.iter().enumerate().any(|(i, tree)| {
                let is_skip = matches!(tree, TokenTree::Ident(id) if id == "skip");
                let before =
                    i == 0 || matches!(&trees[i - 1], TokenTree::Punct(p) if p.as_char() == ',');
                let after = trees
                    .get(i + 1)
                    .is_none_or(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','));
                is_skip && before && after
            })
        })
}

/// Refuses `#[replicated(stream = event)]` on a predicted type (NETC-31): reconciliation compares
/// an entity's predicted components whole at one tick, which only the snapshot stream delivers.
/// `Prediction::register` refuses the same at compile time for a hand-written impl; this is the
/// early error, reported by `cargo check`.
/// Whether the type's `#[replicated(..)]` lists the bare key `owner_exact` (REPL-25).
fn owner_exact(input: &DeriveInput) -> bool {
    input
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("replicated"))
        .filter_map(|a| match &a.meta {
            syn::Meta::List(list) => Some(list.tokens.clone()),
            _ => None,
        })
        .any(|tokens| {
            let trees: Vec<TokenTree> = tokens.into_iter().collect();
            trees.iter().enumerate().any(|(i, tree)| {
                let at_key =
                    i == 0 || matches!(&trees[i - 1], TokenTree::Punct(p) if p.as_char() == ',');
                let bare = trees
                    .get(i + 1)
                    .is_none_or(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','));
                at_key && bare && matches!(tree, TokenTree::Ident(id) if id == "owner_exact")
            })
        })
}

fn snapshot_stream(input: &DeriveInput) -> Result<()> {
    let lists = input
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("replicated"))
        .filter_map(|a| match &a.meta {
            syn::Meta::List(list) => Some(list.tokens.clone()),
            _ => None,
        });
    for tokens in lists {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        for (i, tree) in trees.iter().enumerate() {
            let at_key =
                i == 0 || matches!(&trees[i - 1], TokenTree::Punct(p) if p.as_char() == ',');
            let is_stream = matches!(tree, TokenTree::Ident(id) if id == "stream");
            let eq = matches!(trees.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '=');
            if let (true, true, true, Some(TokenTree::Ident(value))) =
                (at_key, is_stream, eq, trees.get(i + 2))
                && value == "event"
            {
                return Err(Error::new(
                    value.span(),
                    format!(
                        "`{}` derives `PredictedComponent` but is on the event stream; a predicted \
                         component must be on the snapshot stream (NETC-31): write \
                         `#[replicated(stream = snapshot)]`, or leave `stream` out",
                        input.ident
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// The type's `#[predicted]`: whether it has `pose`.
fn type_attr(input: &DeriveInput) -> Result<bool> {
    let mut found: Option<&Attribute> = None;
    let mut pose = false;
    for attr in input
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("predicted"))
    {
        if found.is_some() {
            return Err(Error::new_spanned(
                attr,
                "more than one `#[predicted]`; put every key in one",
            ));
        }
        found = Some(attr);
        for arg in attr_args(attr)?.unwrap_or_default() {
            match (arg.key.as_str(), &arg.value) {
                ("pose", Value::Bare) => pose = true,
                ("pose", _) => {
                    return Err(Error::new(
                        arg.value_span,
                        "`pose` takes no value: write `#[predicted(pose)]`",
                    ))
                }
                (key, _) => {
                    return Err(Error::new(
                        arg.key_span,
                        format!("`predicted` has no key `{key}`; its one key is `pose`"),
                    ))
                }
            }
        }
    }
    if found.is_none() {
        return Err(Error::new(
            Span::call_site(),
            format!(
                "`{}` derives `PredictedComponent` but has no `#[predicted]`; add it",
                input.ident
            ),
        ));
    }
    if let Some(attr) = input.attrs.iter().find(|a| a.path().is_ident("predict")) {
        return Err(Error::new_spanned(
            attr,
            "`#[predict]` goes on a field; the type takes `#[predicted]`",
        ));
    }
    Ok(pose)
}

/// The field's `#[predict(tolerance = t)]`, with `t` a number above 0.
fn tolerance(attrs: &[Attribute], name: &str) -> Result<Option<(f64, String, Span)>> {
    let mut out = None;
    for attr in attrs.iter().filter(|a| a.path().is_ident("predict")) {
        let Some(args) = attr_args(attr)? else {
            return Err(Error::new_spanned(
                attr,
                format!("`#[predict]` on field `{name}` needs a key: `#[predict(tolerance = ..)]`"),
            ));
        };
        if args.is_empty() {
            return Err(Error::new_spanned(
                attr,
                format!("`#[predict()]` on field `{name}` is empty; give it `tolerance = ..`"),
            ));
        }
        for arg in args {
            if arg.key != "tolerance" {
                return Err(Error::new(
                    arg.key_span,
                    format!(
                        "field `{name}`: `predict` has no key `{}`; its one key is `tolerance`",
                        arg.key
                    ),
                ));
            }
            if out.is_some() {
                return Err(Error::new(
                    arg.key_span,
                    format!("field `{name}` has `tolerance` twice"),
                ));
            }
            let parsed = match &arg.value {
                Value::Text(text) => text.parse::<f64>().ok().map(|t| (t, text.clone())),
                _ => None,
            };
            match parsed {
                Some((t, text)) if t.is_finite() && t > 0.0 && (t as f32) > 0.0 => {
                    out = Some((f64::from(t as f32), text, arg.value_span));
                }
                _ => {
                    return Err(Error::new(
                        arg.value_span,
                        format!(
                            "field `{name}`: `tolerance` takes a number above 0, such as \
                             `tolerance = 0.002`"
                        ),
                    ))
                }
            }
        }
    }
    Ok(out)
}

/// The field's codec through transport's key table: `None` when its `#[net]` keys do not parse
/// (`derive(NetCodec)` reports that).
fn codec(field: &syn::Field) -> Option<FieldCodec> {
    let mut keys: Vec<(String, Option<String>)> = Vec::new();
    for attr in field.attrs.iter().filter(|a| a.path().is_ident("net")) {
        let syn::Meta::List(list) = &attr.meta else {
            return None;
        };
        let Ok(parsed) = args.parse2(list.tokens.clone()) else {
            return None;
        };
        for arg in parsed {
            match arg.value {
                Value::Bare => keys.push((arg.key, None)),
                Value::Text(text) => keys.push((arg.key, Some(text))),
                Value::Other => return None,
            }
        }
    }
    let ty = &field.ty;
    let type_name = quote!(#ty).to_string().replace(' ', "");
    euc_transport_attrs::field_codec(
        keys.iter().map(|(k, v)| (k.as_str(), v.as_deref())),
        &type_name,
    )
    .ok()
}

/// The distance between two adjacent wire values, for a quantised float.
fn step(codec: &FieldCodec) -> Option<f64> {
    match *codec {
        FieldCodec::FloatRange { min, max, bits } => {
            let steps = (1u64 << bits) - 1;
            Some((f64::from(max) - f64::from(min)) / steps as f64)
        }
        _ => None,
    }
}

/// `v` to 4 significant figures, for messages.
fn sig4(v: f64) -> String {
    format!("{v:.3e}")
        .parse::<f64>()
        .map(|r| r.to_string())
        .unwrap_or_else(|_| v.to_string())
}

/// One compared field.
struct Compare {
    member: syn::Member,
    tolerance: Option<f64>,
}

fn struct_fields(fields: &Fields, owner_exact: bool, ident: &syn::Ident) -> Result<Vec<Compare>> {
    let mut out = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let (member, name) = match &field.ident {
            Some(ident) => (syn::Member::Named(ident.clone()), ident.to_string()),
            None => (syn::Member::Unnamed(index.into()), index.to_string()),
        };
        let tolerance = tolerance(&field.attrs, &name)?;
        if is_skipped(&field.attrs) {
            if let Some((_, _, span)) = tolerance {
                return Err(Error::new(
                    span,
                    format!(
                        "field `{name}` is `skip`, so it is not sent or compared; it takes no \
                         tolerance"
                    ),
                ));
            }
            continue;
        }
        let codec = codec(field);
        let step = codec.as_ref().and_then(step);
        match (&tolerance, step, codec.is_some()) {
            (Some((_, _, span)), None, true) => {
                return Err(Error::new(
                    *span,
                    format!(
                        "field `{name}` has no codec step, so it arrives exact and compares by \
                         `==`; only an `f32` with `#[net(range = .., precision = ..)]` (or \
                         `bits`) takes a tolerance"
                    ),
                ));
            }
            (None, Some(step), _) => {
                return Err(Error::new_spanned(
                    field,
                    format!(
                        "field `{name}` is quantised (codec step {}) for a client that does not \
                         own the entity yet, where an exact compare always rolls back; give it \
                         `#[predict(tolerance = ..)]`",
                        sig4(step)
                    ),
                ));
            }
            _ => {}
        }
        if let (Some(step), false) = (step, owner_exact) {
            return Err(Error::new_spanned(
                field,
                format!(
                    "field `{name}` is quantised (codec step {}), so `{ident}` needs \
                     `#[replicated(owner_exact)]`: its owner then gets the exact value and a \
                     correction leaves no quantisation behind (REPL-25)",
                    sig4(step)
                ),
            ));
        }
        out.push(Compare {
            member,
            tolerance: tolerance.map(|(t, _, _)| t),
        });
    }
    Ok(out)
}

fn expand(input: &DeriveInput) -> Result<TokenStream> {
    snapshot_stream(input)?;
    let pose = type_attr(input)?;
    let matches = match &input.data {
        Data::Struct(data) => {
            let terms = struct_fields(&data.fields, owner_exact(input), &input.ident)?
                .into_iter()
                .map(|c| {
                    let m = &c.member;
                    match c.tolerance {
                        Some(t) => {
                            let t = proc_macro2::Literal::f32_suffixed(t as f32);
                            quote!(&& (predicted.#m - server.#m).abs() <= #t)
                        }
                        None => quote!(&& predicted.#m == server.#m),
                    }
                });
            quote!(true #(#terms)*)
        }
        Data::Enum(data) => {
            for variant in &data.variants {
                for field in &variant.fields {
                    if let Some(attr) = field.attrs.iter().find(|a| a.path().is_ident("predict")) {
                        return Err(Error::new_spanned(
                            attr,
                            "an enum compares by `==` and takes no `#[predict]`; put the \
                             tolerant fields in a struct",
                        ));
                    }
                    if !is_skipped(&field.attrs)
                        && let Some(step) = codec(field).as_ref().and_then(step)
                    {
                        return Err(Error::new_spanned(
                            field,
                            format!(
                                "an enum compares by `==`, but this field is quantised \
                                     (codec step {}), so it would always roll back; put it \
                                     in a struct with a tolerance",
                                sig4(step)
                            ),
                        ));
                    }
                }
            }
            quote!(predicted == server)
        }
        Data::Union(_) => {
            return Err(Error::new(
                Span::call_site(),
                "`PredictedComponent` derives on a struct or enum, not a union",
            ))
        }
    };
    let pose_fns = pose.then(|| {
        quote! {
            const CARRIES_POSE: bool = true;
            fn visual_error(
                old: &Self,
                new: &Self,
            ) -> ::core::option::Option<::euc_netcode::VisualError> {
                ::core::option::Option::Some(
                    <Self as ::euc_netcode::PredictedPose>::pose_error(old, new),
                )
            }
            fn body_pose(&self) -> ::core::option::Option<::euc_netcode::BodyPose> {
                <Self as ::euc_netcode::PredictedPose>::pose_body(self)
            }
        }
    });
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics ::euc_netcode::PredictedComponent
            for #ident #ty_generics #where_clause
        {
            #[allow(clippy::float_cmp, clippy::nonminimal_bool)]
            fn matches(predicted: &Self, server: &Self) -> bool {
                #matches
            }
            #pose_fns
        }
    })
}

#[cfg(test)]
mod tests;
