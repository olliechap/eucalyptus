//! `#[derive(NetCodec)]`. Use it through `euc_transport`, which re-exports it.
//!
//! Fields go on the wire in declaration order; an enum first sends its variant index in
//! declaration order. A field without `#[net(..)]` uses its type's own `NetCodec`; a field with
//! keys (`range`, `bits`, `precision`) is quantised as transport's key table says
//! (`euc_transport_attrs`), and keys are checked here at compile time with spans. A
//! `#[reflect(skip)]` field is not sent and decodes to `Default`. `encode_delta` writes one
//! changed bit per sent field, then each changed field in full (a struct with one sent field
//! delegates to that field's delta).
//!
//! TRAN-22: where every sent field is a fixed number of bits whose equality is the value's
//! equality, the derive also writes `encode_delta_bits`, the same delta computed from two
//! encodings without decoding them, and sets `DELTA_BITS`. A field qualifies when it is keyed
//! as an integer, keyed as a float within `euc_transport_attrs::float_delta_bits`' bound, or
//! unkeyed with a type that is one word (`NetCodec::WORD`). A fieldless enum is one word.

#![forbid(unsafe_code)]

use euc_transport_attrs::{FieldCodec, FieldSpec, KeyError, ScalarKind};
use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{format_ident, quote};
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser};
use syn::spanned::Spanned;
use syn::{
    parse_macro_input, Attribute, Data, DeriveInput, Error, Fields, GenericParam, Lit, Result,
    Token,
};

/// Implements `euc_transport::NetCodec`. See the crate docs.
#[proc_macro_derive(NetCodec, attributes(net, net_entity_ref))]
pub fn derive_net_codec(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// One `key` or `key = value` of a `#[net(..)]`, its value as REFL-04 canonical text.
struct NetArg {
    key: String,
    key_span: Span,
    value: Option<String>,
    value_span: Span,
    /// How the value was written: `net` values must be numbers or ranges of them.
    written: Written,
}

/// The token kind of a `net` value. The stored text cannot tell `10` from `"10"`, so the derive
/// keeps this to refuse the second spelling.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    /// A number or a range of numbers, none with a float suffix.
    Number,
    /// A number or range where some literal has an `f32` or `f64` suffix.
    FloatSuffixed,
    /// A string, bool or word.
    Other,
}

/// One field and how it goes on the wire.
struct Field {
    member: syn::Member,
    ty: syn::Type,
    /// Its name, for messages.
    name: String,
    /// The binding a pattern gives it.
    bind: syn::Ident,
    skip: bool,
    codec: FieldCodec,
}

fn reject_net(attrs: &[Attribute], place: &str) -> Result<()> {
    match attrs.iter().find(|a| a.path().is_ident("net")) {
        Some(attr) => Err(Error::new_spanned(
            attr,
            format!("`#[net]` is not allowed on {place}; it goes on a field"),
        )),
        None => Ok(()),
    }
}

/// Whether `#[reflect(..)]` lists a bare `skip`. Reflection's other arguments are not parsed.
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

fn grammar_error(span: Span, key: &str) -> Error {
    Error::new(
        span,
        format!(
            "`net` value of `{key}` is not a literal, a name or a range such as `0..=200`; see \
             the attribute value grammar in the reflection spec"
        ),
    )
}

/// The suffixes Rust gives number literals; the canonical text drops them (as REFL-04 does).
const NUMERIC_SUFFIXES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32",
    "f64",
];

/// An optional number as canonical text: `None` when the next token cannot start one.
fn parse_number(input: ParseStream, key: &str) -> Result<Option<(String, bool)>> {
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
        return Err(grammar_error(start, key));
    } else {
        return Ok(None);
    };
    if !suffix.is_empty() && !NUMERIC_SUFFIXES.contains(&suffix.as_str()) {
        return Err(Error::new(
            span,
            format!(
                "`net` value of `{key}` has suffix `{suffix}`, which is not a Rust number type"
            ),
        ));
    }
    let text = if negative {
        format!("-{digits}")
    } else {
        digits
    };
    Ok(Some((text, suffix.starts_with('f'))))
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
fn parse_value(input: ParseStream, key: &str) -> Result<(String, Written)> {
    let start = input.span();
    let number_kind = |float: bool| {
        if float {
            Written::FloatSuffixed
        } else {
            Written::Number
        }
    };
    let (text, written) = if input.peek(Token![..=]) || input.peek(Token![..]) {
        let op = parse_range_op(input)?;
        let (end, float) = parse_number(input, key)?
            .ok_or_else(|| Error::new(start, format!("the range of `{key}` needs an end")))?;
        (format!("{op}{end}"), number_kind(float))
    } else if input.peek(Lit) && !input.peek(syn::LitInt) && !input.peek(syn::LitFloat) {
        let text = match input.parse::<Lit>()? {
            Lit::Str(s) if s.suffix().is_empty() => s.value(),
            Lit::Bool(b) => b.value.to_string(),
            _ => return Err(grammar_error(start, key)),
        };
        (text, Written::Other)
    } else if input.peek(Token![-]) || input.peek(syn::LitInt) || input.peek(syn::LitFloat) {
        let (number, float) = parse_number(input, key)?.ok_or_else(|| grammar_error(start, key))?;
        if input.peek(Token![..=]) || input.peek(Token![..]) {
            let op = parse_range_op(input)?;
            let (end, end_float) = match parse_number(input, key)? {
                Some(end) => end,
                None if op == ".." => (String::new(), false),
                None => {
                    return Err(Error::new(
                        start,
                        format!("the range of `{key}` needs an end after `..=`"),
                    ))
                }
            };
            (
                format!("{number}{op}{end}"),
                number_kind(float || end_float),
            )
        } else {
            (number, number_kind(float))
        }
    } else if input.peek(syn::Ident) && !input.peek(Token![_]) {
        let path: syn::Path = input.call(syn::Path::parse_mod_style)?;
        if path.leading_colon.is_some() {
            return Err(grammar_error(start, key));
        }
        let text = path
            .segments
            .iter()
            .map(|s| s.ident.unraw().to_string())
            .collect::<Vec<_>>()
            .join("::");
        (text, Written::Other)
    } else {
        return Err(grammar_error(start, key));
    };
    if !input.is_empty() && !input.peek(Token![,]) {
        return Err(grammar_error(input.span(), key));
    }
    Ok((text, written))
}

fn parse_args(input: ParseStream) -> Result<Vec<NetArg>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let path: syn::Path = input.call(syn::Path::parse_mod_style)?;
        let ident = match path.get_ident() {
            Some(ident) if !ident.to_string().starts_with("r#") => ident.clone(),
            _ => {
                return Err(Error::new_spanned(
                    &path,
                    "a `net` key is one plain word, such as `bits`",
                ))
            }
        };
        let key = ident.to_string();
        let (value, value_span, written) = if input.peek(Token![=]) {
            input.parse::<Token![=]>()?;
            let span = input.span();
            let (text, written) = parse_value(input, &key)?;
            (Some(text), span, written)
        } else if input.peek(syn::token::Paren) {
            return Err(Error::new(
                input.span(),
                format!("`net` key `{key}` takes `{key} = value`, not a nested list"),
            ));
        } else {
            (None, ident.span(), Written::Number)
        };
        out.push(NetArg {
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

/// Whether `ty` is written as a collection `NetCodec` has no impl for, so the error can say why:
/// a one-segment path whose name is exactly `String`, `Vec`, `VecDeque`, `HashMap`, `BTreeMap`,
/// `HashSet` or `BTreeSet`, or `Box<[T]>`. Best effort only: the missing impl and its
/// `on_unimplemented` note are the real guarantee, so this must never match a type that has one
/// (`StringId`).
fn collection(ty: &syn::Type) -> bool {
    const NAMES: &[&str] = &[
        "String", "Vec", "VecDeque", "HashMap", "BTreeMap", "HashSet", "BTreeSet",
    ];
    let syn::Type::Path(path) = ty else {
        return false;
    };
    if path.qself.is_some() || path.path.leading_colon.is_some() || path.path.segments.len() != 1 {
        return false;
    }
    let segment = &path.path.segments[0];
    if NAMES.iter().any(|name| segment.ident == name) {
        return true;
    }
    segment.ident == "Box"
        && matches!(&segment.arguments, syn::PathArguments::AngleBracketed(args)
            if matches!(args.args.first(), Some(syn::GenericArgument::Type(syn::Type::Slice(_)))))
}

fn key_error(error: &KeyError, args: &[NetArg], fallback: Span, field: &str) -> Error {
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
    Error::new(span, format!("field `{field}`: {error}"))
}

fn fields(fields: &Fields) -> Result<Vec<Field>> {
    let mut out = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let (member, name) = match &field.ident {
            Some(ident) => (syn::Member::Named(ident.clone()), ident.to_string()),
            None => (syn::Member::Unnamed(index.into()), index.to_string()),
        };
        let skip = is_skipped(&field.attrs);
        let mut args = Vec::new();
        let mut net_attr = None;
        for attr in field.attrs.iter().filter(|a| a.path().is_ident("net")) {
            net_attr.get_or_insert(attr.span());
            let list = match &attr.meta {
                syn::Meta::List(list) => list,
                _ => return Err(Error::new_spanned(attr, "write `#[net(key = value, ...)]`")),
            };
            let parsed = parse_args.parse2(list.tokens.clone())?;
            for arg in &parsed {
                let refused = match arg.written {
                    Written::Number => false,
                    Written::FloatSuffixed => arg.key == "bits",
                    Written::Other => true,
                };
                if refused {
                    let error = euc_transport_attrs::token_kind_error(&arg.key);
                    let span = if error.blames_value() {
                        arg.value_span
                    } else {
                        arg.key_span
                    };
                    return Err(Error::new(span, format!("field `{name}`: {error}")));
                }
            }
            if parsed.is_empty() {
                return Err(Error::new_spanned(
                    attr,
                    format!("`#[net()]` on field `{name}` is empty; give it a key"),
                ));
            }
            args.extend(parsed);
        }
        let ty = &field.ty;
        let type_name = quote!(#ty).to_string().replace(' ', "");
        if skip && !args.is_empty() {
            return Err(Error::new_spanned(
                field,
                format!("field `{name}` is `skip`, so it takes no net attribute"),
            ));
        }
        if args.is_empty() && !skip && collection(ty) {
            return Err(Error::new_spanned(
                ty,
                format!(
                    "field `{name}`: `{type_name}` has no `NetCodec`; collections need `max_len`, \
                     which is not supported yet; give the field a fixed-size type"
                ),
            ));
        }
        let fallback = net_attr.unwrap_or_else(|| field.span());
        let mut spec = FieldSpec::default();
        for arg in &args {
            euc_transport_attrs::parse_key(&arg.key, arg.value.as_deref(), &mut spec).map_err(
                |e| {
                    let span = if e.blames_value() {
                        arg.value_span
                    } else {
                        arg.key_span
                    };
                    Error::new(span, format!("field `{name}`: {e}"))
                },
            )?;
        }
        let codec =
            euc_transport_attrs::resolve(&spec, ScalarKind::from_type_name(&type_name), &type_name)
                .map_err(|e| key_error(&e, &args, fallback, &name))?;
        out.push(Field {
            member,
            name,
            ty: field.ty.clone(),
            bind: format_ident!("__f{}", index),
            skip,
            codec,
        });
    }
    Ok(out)
}

fn i128_tokens(v: i128) -> TokenStream {
    let abs = proc_macro2::Literal::i128_suffixed(v.unsigned_abs() as i128);
    if v < 0 {
        quote!((-#abs))
    } else {
        quote!(#abs)
    }
}

fn f32_tokens(v: f32) -> TokenStream {
    let bits = proc_macro2::Literal::u32_suffixed(v.to_bits());
    quote!(::core::primitive::f32::from_bits(#bits))
}

fn codec_tokens(codec: &FieldCodec) -> TokenStream {
    match *codec {
        FieldCodec::Inner => quote!(::euc_transport::FieldCodec::Inner),
        FieldCodec::IntRange { min, max, bits } => {
            let (min, max) = (i128_tokens(min), i128_tokens(max));
            quote!(::euc_transport::FieldCodec::IntRange { min: #min, max: #max, bits: #bits })
        }
        FieldCodec::UintBits { bits } => {
            quote!(::euc_transport::FieldCodec::UintBits { bits: #bits })
        }
        FieldCodec::FloatRange { min, max, bits } => {
            let (min, max) = (f32_tokens(min), f32_tokens(max));
            quote!(::euc_transport::FieldCodec::FloatRange { min: #min, max: #max, bits: #bits })
        }
    }
}

/// Statements writing the field bound to `v` (a reference). `exact` writes the exact codec
/// (REPL-25): a ranged `f32` as its 32 raw bits, and a field of a type with its own codec
/// through that type's `encode_exact`.
fn encode_field(field: &Field, v: &syn::Ident, exact: bool) -> TokenStream {
    let ty = &field.ty;
    match field.codec {
        FieldCodec::Inner if exact => {
            quote!(<#ty as ::euc_transport::NetCodec>::encode_exact(#v, w)?;)
        }
        FieldCodec::FloatRange { .. } if exact => {
            quote!(w.write_bits(u64::from(::core::primitive::f32::to_bits(*#v)), 32)?;)
        }
        FieldCodec::Inner => quote!(<#ty as ::euc_transport::NetCodec>::encode(#v, w)?;),
        FieldCodec::IntRange { min, max, bits } => {
            let (min, max) = (i128_tokens(min), i128_tokens(max));
            quote! {{
                let v = *#v as i128;
                if !(#min..=#max).contains(&v) {
                    return ::core::result::Result::Err(::euc_transport::BitError::OutOfRange);
                }
                w.write_bits((v - #min) as u64, #bits)?;
            }}
        }
        FieldCodec::UintBits { bits } => {
            let check = if bits < 64 {
                quote! {
                    if v >> #bits != 0 {
                        return ::core::result::Result::Err(::euc_transport::BitError::OutOfRange);
                    }
                }
            } else {
                quote!()
            };
            quote! {{
                let v = *#v as u64;
                #check
                w.write_bits(v, #bits)?;
            }}
        }
        FieldCodec::FloatRange { min, max, bits } => {
            let (min, max) = (f32_tokens(min), f32_tokens(max));
            quote!(w.write_quantized_f32(*#v, #min, #max, #bits)?;)
        }
    }
}

/// An expression reading the field; `exact` as [`encode_field`].
fn decode_field(field: &Field, exact: bool) -> TokenStream {
    let ty = &field.ty;
    if field.skip {
        return quote!(<#ty as ::core::default::Default>::default());
    }
    match field.codec {
        FieldCodec::Inner if exact => quote!(<#ty as ::euc_transport::NetCodec>::decode_exact(r)?),
        FieldCodec::FloatRange { .. } if exact => {
            quote!(::core::primitive::f32::from_bits(r.read_bits(32)? as u32))
        }
        FieldCodec::Inner => quote!(<#ty as ::euc_transport::NetCodec>::decode(r)?),
        FieldCodec::IntRange { min, max, bits } => {
            let span = proc_macro2::Literal::u128_suffixed((max - min) as u128);
            let min = i128_tokens(min);
            quote! {{
                let raw = r.read_bits(#bits)?;
                if u128::from(raw) > #span {
                    return ::core::result::Result::Err(::euc_transport::BitError::OutOfRange);
                }
                (#min + raw as i128) as #ty
            }}
        }
        FieldCodec::UintBits { bits } => quote!((r.read_bits(#bits)? as #ty)),
        FieldCodec::FloatRange { min, max, bits } => {
            let (min, max) = (f32_tokens(min), f32_tokens(max));
            quote!(r.read_quantized_f32(#min, #max, #bits)?)
        }
    }
}

/// Whether the field bound to `a` differs from `b` on the wire; `exact` as [`encode_field`],
/// where a ranged `f32` differs by its bits.
fn changed(field: &Field, a: &syn::Ident, b: &syn::Ident, exact: bool) -> TokenStream {
    match field.codec {
        FieldCodec::FloatRange { .. } if exact => quote! {
            ::core::primitive::f32::to_bits(*#a) != ::core::primitive::f32::to_bits(*#b)
        },
        FieldCodec::FloatRange { min, max, bits } => {
            let (min, max) = (f32_tokens(min), f32_tokens(max));
            quote! {
                ::euc_transport::__derive::quantize_f32(*#a, #min, #max, #bits)
                    != ::euc_transport::__derive::quantize_f32(*#b, #min, #max, #bits)
            }
        }
        _ => quote!(#a != #b),
    }
}

/// Whether the field's bits can stand for its value in a delta, as a constant expression, and
/// why not when it is false.
fn field_delta_bits(field: &Field) -> (TokenStream, String) {
    let ty = &field.ty;
    match field.codec {
        FieldCodec::Inner => (
            quote!(::euc_transport::__derive::is_word::<#ty>()),
            "its type is not one fixed-width word (bool, u8 to u64, i8, i16 or a derived \
             fieldless enum)"
                .to_string(),
        ),
        FieldCodec::IntRange { .. } | FieldCodec::UintBits { .. } => (quote!(true), String::new()),
        FieldCodec::FloatRange { min, max, bits } => {
            let ok = euc_transport_attrs::float_delta_bits(min, max, bits);
            (
                quote!(#ok),
                format!(
                    "a quantised value of `{min:?}..={max:?}` at {bits} bits does not survive the \
                     round trip through `f32`; use fewer bits or a narrower range"
                ),
            )
        }
    }
}

/// An expression reading the field's word from the reader `r`, with `decode`'s checks.
fn read_field_bits(field: &Field, r: &syn::Ident) -> TokenStream {
    let ty = &field.ty;
    match field.codec {
        FieldCodec::Inner => quote!(::euc_transport::__derive::read_word::<#ty>(#r)?),
        FieldCodec::IntRange { min, max, bits } => {
            let span = proc_macro2::Literal::u128_suffixed((max - min) as u128);
            quote! {{
                let raw = #r.read_bits(#bits)?;
                if u128::from(raw) > #span {
                    return ::core::result::Result::Err(::euc_transport::BitError::OutOfRange);
                }
                raw
            }}
        }
        FieldCodec::UintBits { bits } | FieldCodec::FloatRange { bits, .. } => {
            quote!(#r.read_bits(#bits)?)
        }
    }
}

/// A statement writing the word bound to `v`.
fn write_field_bits(field: &Field, v: &syn::Ident) -> TokenStream {
    let ty = &field.ty;
    match field.codec {
        FieldCodec::Inner => quote!(::euc_transport::__derive::write_word::<#ty>(w, #v)?;),
        FieldCodec::IntRange { bits, .. }
        | FieldCodec::UintBits { bits }
        | FieldCodec::FloatRange { bits, .. } => quote!(w.write_bits(#v, #bits)?;),
    }
}

fn max_bits(field: &Field, exact: bool) -> TokenStream {
    let ty = &field.ty;
    match field.codec {
        FieldCodec::Inner if exact => {
            return quote!(<#ty as ::euc_transport::NetCodec>::MAX_EXACT_BITS);
        }
        FieldCodec::FloatRange { .. } if exact => return quote!(32u32),
        _ => {}
    }
    match field.codec.bits() {
        Some(bits) => quote!(#bits),
        None => quote!(<#ty as ::euc_transport::NetCodec>::MAX_BITS),
    }
}

/// One shape (a struct, or one enum variant) and the code for it.
#[derive(Clone, Copy)]
struct Shape<'a> {
    fields: &'a [Field],
    kind: &'a Fields,
    /// Writes the exact codec (REPL-25) rather than the quantised one.
    exact: bool,
}

impl Shape<'_> {
    fn sent(&self) -> impl Iterator<Item = &Field> {
        self.fields.iter().filter(|f| !f.skip)
    }

    /// `{ a: __f0, .. }` or `(__f0, _)`, binding fields with `prefix`.
    fn pattern(&self, prefix: &str) -> TokenStream {
        let bind = |f: &Field| format_ident!("{}{}", prefix, f.bind);
        match self.kind {
            Fields::Named(_) => {
                let items = self.fields.iter().map(|f| {
                    let member = &f.member;
                    if f.skip {
                        quote!(#member: _)
                    } else {
                        let b = bind(f);
                        quote!(#member: #b)
                    }
                });
                quote!({ #(#items),* })
            }
            Fields::Unnamed(_) => {
                let items = self.fields.iter().map(|f| {
                    if f.skip {
                        quote!(_)
                    } else {
                        let b = bind(f);
                        quote!(#b)
                    }
                });
                quote!(( #(#items),* ))
            }
            Fields::Unit => quote!(),
        }
    }

    fn build(&self, value: impl Fn(&Field) -> TokenStream) -> TokenStream {
        match self.kind {
            Fields::Named(_) => {
                let items = self.fields.iter().map(|f| {
                    let member = &f.member;
                    let v = value(f);
                    quote!(#member: #v)
                });
                quote!({ #(#items),* })
            }
            Fields::Unnamed(_) => {
                let items = self.fields.iter().map(&value);
                quote!(( #(#items),* ))
            }
            Fields::Unit => quote!(),
        }
    }

    fn encode(&self, prefix: &str) -> TokenStream {
        let items = self
            .sent()
            .map(|f| encode_field(f, &format_ident!("{}{}", prefix, f.bind), self.exact));
        quote!(#(#items)*)
    }

    fn decode(&self) -> TokenStream {
        self.build(|f| decode_field(f, self.exact))
    }

    /// `false || <F as EntityRefs>::ENTITY_REFS || ..` over the sent fields (REPL-38).
    fn entity_refs(&self) -> TokenStream {
        let items = self.sent().map(|f| {
            let ty = &f.ty;
            quote!(<#ty as ::euc_transport::EntityRefs>::ENTITY_REFS)
        });
        quote!(false #(|| #items)*)
    }

    /// Visits each sent field's references in declaration order, the fields bound by
    /// `pattern("")` to `&mut`.
    fn map_entity_refs(&self) -> TokenStream {
        let items = self.sent().map(|f| {
            let b = &f.bind;
            quote!(::euc_transport::EntityRefs::map_entity_refs(#b, f);)
        });
        quote!(#(#items)*)
    }

    fn max_bits(&self) -> TokenStream {
        let items = self.sent().map(|f| max_bits(f, self.exact));
        quote!(0u32 #(+ #items)*)
    }

    fn max_delta_bits(&self) -> TokenStream {
        let sent: Vec<&Field> = self.sent().collect();
        match sent.as_slice() {
            [] => quote!(0u32),
            [one] if one.codec == FieldCodec::Inner => {
                let ty = &one.ty;
                if self.exact {
                    quote!(<#ty as ::euc_transport::NetCodec>::MAX_EXACT_DELTA_BITS)
                } else {
                    quote!(<#ty as ::euc_transport::NetCodec>::MAX_DELTA_BITS)
                }
            }
            [one] => {
                let bits = max_bits(one, self.exact);
                quote!((1u32 + #bits))
            }
            many => {
                let n = many.len() as u32;
                let items = many.iter().map(|f| max_bits(f, self.exact));
                quote!((#n #(+ #items)*))
            }
        }
    }

    /// Writes the delta of fields bound with `s_` against fields bound with `b_`.
    fn encode_delta(&self) -> TokenStream {
        let sent: Vec<&Field> = self.sent().collect();
        let s = |f: &Field| format_ident!("s_{}", f.bind);
        let b = |f: &Field| format_ident!("b_{}", f.bind);
        match sent.as_slice() {
            [] => quote!(),
            [one] if one.codec == FieldCodec::Inner => {
                let (ty, sv, bv) = (&one.ty, s(one), b(one));
                if self.exact {
                    quote!(<#ty as ::euc_transport::NetCodec>::encode_delta_exact(#sv, #bv, w)?;)
                } else {
                    quote!(<#ty as ::euc_transport::NetCodec>::encode_delta(#sv, #bv, w)?;)
                }
            }
            many if self.exact => {
                let flags: Vec<syn::Ident> =
                    many.iter().map(|f| format_ident!("c_{}", f.bind)).collect();
                let tests = many.iter().map(|f| changed(f, &s(f), &b(f), true));
                let writes = many.iter().zip(&flags).map(|(f, c)| {
                    let enc = encode_field(f, &s(f), true);
                    quote!(if #c { #enc })
                });
                quote! {
                    #(let #flags: bool = #tests; w.write_bool(#flags)?;)*
                    #(#writes)*
                }
            }
            many => {
                let flags: Vec<syn::Ident> =
                    many.iter().map(|f| format_ident!("c_{}", f.bind)).collect();
                // A ranged float is quantised once for its test and its write: `q_` holds
                // what `write_quantized_f32` would compute again.
                let tests = many.iter().map(|f| match f.codec {
                    FieldCodec::FloatRange { min, max, bits } => {
                        let (min, max) = (f32_tokens(min), f32_tokens(max));
                        let (q, sv, bv) = (format_ident!("q_{}", f.bind), s(f), b(f));
                        quote! {{
                            #q = ::euc_transport::__derive::quantize_f32(*#sv, #min, #max, #bits);
                            #q != ::euc_transport::__derive::quantize_f32(*#bv, #min, #max, #bits)
                        }}
                    }
                    _ => changed(f, &s(f), &b(f), false),
                });
                let decls = many.iter().filter_map(|f| match f.codec {
                    FieldCodec::FloatRange { .. } => {
                        let q = format_ident!("q_{}", f.bind);
                        Some(quote!(let #q: u32;))
                    }
                    _ => None,
                });
                let writes = many.iter().zip(&flags).map(|(f, c)| match f.codec {
                    FieldCodec::FloatRange { bits, .. } => {
                        let q = format_ident!("q_{}", f.bind);
                        if bits == 0 || bits > 32 {
                            // The refusal `write_quantized_f32` makes.
                            quote! {
                                if #c {
                                    let _ = #q;
                                    return ::core::result::Result::Err(
                                        ::euc_transport::BitError::OutOfRange,
                                    );
                                }
                            }
                        } else {
                            quote!(if #c { w.write_bits(u64::from(#q), #bits)?; })
                        }
                    }
                    _ => {
                        let enc = encode_field(f, &s(f), false);
                        quote!(if #c { #enc })
                    }
                });
                quote! {
                    #(#decls)*
                    #(let #flags: bool = #tests; w.write_bool(#flags)?;)*
                    #(#writes)*
                }
            }
        }
    }

    /// `DELTA_BITS` and `DELTA_BITS_WHY` for a struct of this shape named `ident`.
    fn delta_bits(&self, ident: &syn::Ident) -> (TokenStream, TokenStream) {
        let sent: Vec<&Field> = self.sent().collect();
        let why = |f: &Field, reason: &str| {
            format!(
                "`{ident}` has no bitwise delta: field `{}`: {reason}",
                f.name
            )
        };
        match sent.as_slice() {
            [] => (quote!(true), quote!("")),
            [one] if one.codec == FieldCodec::Inner => {
                let ty = &one.ty;
                let text = why(one, "its type has no bitwise delta");
                (
                    quote!(<#ty as ::euc_transport::NetCodec>::DELTA_BITS),
                    quote!(if <#ty as ::euc_transport::NetCodec>::DELTA_BITS { "" } else { #text }),
                )
            }
            many => {
                let parts: Vec<(TokenStream, String)> = many
                    .iter()
                    .map(|f| {
                        let (ok, reason) = field_delta_bits(f);
                        (ok, why(f, &reason))
                    })
                    .collect();
                let oks = parts.iter().map(|p| &p.0);
                let all = quote!((true #(&& #oks)*));
                let chain = parts.iter().rev().fold(
                    quote!(""),
                    |rest, (ok, text)| quote!(if !#ok { #text } else { #rest }),
                );
                (all, chain)
            }
        }
    }

    /// The body of `encode_delta_bits`: `encode_delta` from the readers `base` and `target`.
    /// Every field of `base` is read, then every field of `target`, with `decode`'s checks,
    /// before anything is written.
    fn encode_delta_bits(&self) -> TokenStream {
        let sent: Vec<&Field> = self.sent().collect();
        let (base, target) = (format_ident!("base"), format_ident!("target"));
        match sent.as_slice() {
            [] => quote!(),
            [one] if one.codec == FieldCodec::Inner => {
                let ty = &one.ty;
                quote!(<#ty as ::euc_transport::NetCodec>::encode_delta_bits(base, target, w)?;)
            }
            many => {
                let b: Vec<syn::Ident> =
                    many.iter().map(|f| format_ident!("b_{}", f.bind)).collect();
                let t: Vec<syn::Ident> =
                    many.iter().map(|f| format_ident!("t_{}", f.bind)).collect();
                let read_b = many.iter().map(|f| read_field_bits(f, &base));
                let read_t = many.iter().map(|f| read_field_bits(f, &target));
                let writes = many.iter().zip(&t).map(|(f, v)| write_field_bits(f, v));
                quote! {
                    #(let #b: u64 = #read_b;)*
                    #(let #t: u64 = #read_t;)*
                    #(w.write_bool(#t != #b)?;)*
                    #(if #t != #b { #writes })*
                }
            }
        }
    }

    /// An expression building `path` (`Self` or `Self::Variant`) from a delta against fields
    /// bound with `b_`.
    fn decode_delta(&self, path: TokenStream) -> TokenStream {
        let sent: Vec<&Field> = self.sent().collect();
        let b = |f: &Field| format_ident!("b_{}", f.bind);
        let c = |f: &Field| format_ident!("c_{}", f.bind);
        let exact = self.exact;
        match sent.as_slice() {
            [] => {
                let ctor = self.build(|f| decode_field(f, exact));
                quote!(#path #ctor)
            }
            [one] if one.codec == FieldCodec::Inner => {
                let ctor = self.build(|f| {
                    if f.skip {
                        decode_field(f, exact)
                    } else {
                        let (ty, bv) = (&f.ty, b(f));
                        if exact {
                            quote!(<#ty as ::euc_transport::NetCodec>::decode_delta_exact(#bv, r)?)
                        } else {
                            quote!(<#ty as ::euc_transport::NetCodec>::decode_delta(#bv, r)?)
                        }
                    }
                });
                quote!(#path #ctor)
            }
            many => {
                let flags: Vec<syn::Ident> = many.iter().map(|f| c(f)).collect();
                let ctor = self.build(|f| {
                    if f.skip {
                        decode_field(f, exact)
                    } else {
                        let (cv, bv, dec) = (c(f), b(f), decode_field(f, exact));
                        quote!(if #cv { #dec } else { ::core::clone::Clone::clone(#bv) })
                    }
                });
                quote!({ #(let #flags = r.read_bool()?;)* #path #ctor })
            }
        }
    }

    /// Whether the exact codec differs from the quantised one, as a constant expression: a sent
    /// ranged `f32`, or a sent field whose type's own codec has an exact form.
    fn has_exact(&self) -> TokenStream {
        let items = self.sent().map(|f| match f.codec {
            FieldCodec::FloatRange { .. } => quote!(true),
            FieldCodec::Inner => {
                let ty = &f.ty;
                quote!(<#ty as ::euc_transport::NetCodec>::EXACT)
            }
            _ => quote!(false),
        });
        quote!((false #(|| #items)*))
    }

    fn plan(&self) -> TokenStream {
        let items = self.sent().map(|f| codec_tokens(&f.codec));
        quote!(&[#(#items),*])
    }
}

fn expand(input: DeriveInput) -> Result<TokenStream> {
    let ident = &input.ident;
    reject_net(&input.attrs, &format!("type `{ident}`"))?;

    let mut generics = input.generics.clone();
    for param in &mut generics.params {
        if let GenericParam::Type(param) = param {
            param
                .bounds
                .push(syn::parse_quote!(::euc_transport::NetCodec));
            param
                .bounds
                .push(syn::parse_quote!(::euc_transport::EntityRefs));
        }
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    let refs = entity_refs_impl(&input)?;

    let body = match &input.data {
        Data::Struct(data) => {
            let parsed = fields(&data.fields)?;
            let shape = Shape {
                fields: &parsed,
                kind: &data.fields,
                exact: false,
            };
            let exact_shape = Shape {
                exact: true,
                ..shape
            };
            let (p_self, p_s, p_b) = (shape.pattern(""), shape.pattern("s_"), shape.pattern("b_"));
            let has_exact = shape.has_exact();
            let encode_exact = exact_shape.encode("");
            let decode_exact = exact_shape.decode();
            let max_exact_bits = exact_shape.max_bits();
            let max_exact_delta = exact_shape.max_delta_bits();
            let encode_delta_exact = exact_shape.encode_delta();
            let decode_delta_exact = exact_shape.decode_delta(quote!(Self));
            let encode = shape.encode("");
            let decode = shape.decode();
            let max_bits = shape.max_bits();
            let max_delta = shape.max_delta_bits();
            let encode_delta = shape.encode_delta();
            let decode_delta = shape.decode_delta(quote!(Self));
            let plan = shape.plan();
            let (delta_bits, delta_bits_why) = shape.delta_bits(ident);
            let encode_delta_bits = shape.encode_delta_bits();
            quote! {
                const MAX_BITS: u32 = #max_bits;
                const MAX_DELTA_BITS: u32 = #max_delta;
                const DELTA_BITS: bool = #delta_bits;
                const DELTA_BITS_WHY: &'static str = #delta_bits_why;

                fn encode_delta_bits(
                    base: &mut ::euc_transport::BitReader<'_>,
                    target: &mut ::euc_transport::BitReader<'_>,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    if !<Self as ::euc_transport::NetCodec>::DELTA_BITS {
                        return ::core::result::Result::Err(::euc_transport::BitError::OutOfRange);
                    }
                    #encode_delta_bits
                    ::core::result::Result::Ok(())
                }

                const NET_PLAN: ::core::option::Option<&'static ::euc_transport::NetPlan> =
                    ::core::option::Option::Some(&::euc_transport::NetPlan {
                        is_enum: false,
                        variants: &[#plan],
                    });

                fn encode(
                    &self,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    let Self #p_self = self;
                    #encode
                    ::core::result::Result::Ok(())
                }

                fn decode(
                    r: &mut ::euc_transport::BitReader<'_>,
                ) -> ::core::result::Result<Self, ::euc_transport::BitError> {
                    ::core::result::Result::Ok(Self #decode)
                }

                fn encode_delta(
                    &self,
                    base: &Self,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    let Self #p_s = self;
                    let Self #p_b = base;
                    #encode_delta
                    ::core::result::Result::Ok(())
                }

                fn decode_delta(
                    base: &Self,
                    r: &mut ::euc_transport::BitReader<'_>,
                ) -> ::core::result::Result<Self, ::euc_transport::BitError> {
                    let Self #p_b = base;
                    ::core::result::Result::Ok(#decode_delta)
                }

                const EXACT: bool = #has_exact;
                const MAX_EXACT_BITS: u32 = #max_exact_bits;
                const MAX_EXACT_DELTA_BITS: u32 = #max_exact_delta;

                fn encode_exact(
                    &self,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    let Self #p_self = self;
                    #encode_exact
                    ::core::result::Result::Ok(())
                }

                fn decode_exact(
                    r: &mut ::euc_transport::BitReader<'_>,
                ) -> ::core::result::Result<Self, ::euc_transport::BitError> {
                    ::core::result::Result::Ok(Self #decode_exact)
                }

                fn encode_delta_exact(
                    &self,
                    base: &Self,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    let Self #p_s = self;
                    let Self #p_b = base;
                    #encode_delta_exact
                    ::core::result::Result::Ok(())
                }

                fn decode_delta_exact(
                    base: &Self,
                    r: &mut ::euc_transport::BitReader<'_>,
                ) -> ::core::result::Result<Self, ::euc_transport::BitError> {
                    let Self #p_b = base;
                    ::core::result::Result::Ok(#decode_delta_exact)
                }
            }
        }
        Data::Enum(data) => {
            if data.variants.is_empty() {
                return Err(Error::new_spanned(
                    ident,
                    format!("enum `{ident}` has no variants, so no value exists to send"),
                ));
            }
            let mut parsed = Vec::new();
            for variant in &data.variants {
                reject_net(&variant.attrs, &format!("variant `{}`", variant.ident))?;
                parsed.push(fields(&variant.fields)?);
            }
            let n = data.variants.len();
            let index_bits = euc_transport_attrs::bits_for((n - 1) as u128);
            let shapes: Vec<Shape> = data
                .variants
                .iter()
                .zip(&parsed)
                .map(|(v, f)| Shape {
                    fields: f,
                    kind: &v.fields,
                    exact: false,
                })
                .collect();
            let exact_shapes: Vec<Shape> =
                shapes.iter().map(|s| Shape { exact: true, ..*s }).collect();
            let names: Vec<&syn::Ident> = data.variants.iter().map(|v| &v.ident).collect();
            let indices: Vec<u64> = (0..n as u64).collect();

            let write_index = |i: u64| {
                if index_bits == 0 {
                    quote!()
                } else {
                    quote!(w.write_bits(#i, #index_bits)?;)
                }
            };
            let arms = |shapes: &[Shape]| {
                let encode_arms: Vec<TokenStream> = shapes
                    .iter()
                    .zip(&names)
                    .zip(&indices)
                    .map(|((s, name), i)| {
                        let pattern = s.pattern("");
                        let index = write_index(*i);
                        let body = s.encode("");
                        quote!(Self::#name #pattern => { #index #body })
                    })
                    .collect();
                let decode_arms: Vec<TokenStream> = shapes
                    .iter()
                    .zip(&names)
                    .zip(&indices)
                    .map(|((s, name), i)| {
                        let ctor = s.decode();
                        quote!(#i => Self::#name #ctor)
                    })
                    .collect();
                let delta_arms: Vec<TokenStream> = shapes
                    .iter()
                    .zip(&names)
                    .map(|(s, name)| {
                        let (ps, pb) = (s.pattern("s_"), s.pattern("b_"));
                        let body = s.encode_delta();
                        quote!((Self::#name #ps, Self::#name #pb) => {
                            w.write_bool(true)?;
                            #body
                        })
                    })
                    .collect();
                let undelta_arms: Vec<TokenStream> = shapes
                    .iter()
                    .zip(&names)
                    .map(|(s, name)| {
                        let pb = s.pattern("b_");
                        let value = s.decode_delta(quote!(Self::#name));
                        quote!(Self::#name #pb => #value)
                    })
                    .collect();
                (encode_arms, decode_arms, delta_arms, undelta_arms)
            };
            let read_index = if index_bits == 0 {
                quote!(0u64)
            } else {
                quote!(r.read_bits(#index_bits)?)
            };
            let (encode_arms, decode_arms, delta_arms, undelta_arms) = arms(&shapes);
            let (x_encode_arms, x_decode_arms, x_delta_arms, x_undelta_arms) = arms(&exact_shapes);
            let has_exact = shapes.iter().map(|s| s.has_exact());
            let variant_exact_bits = exact_shapes.iter().map(|s| s.max_bits());
            let variant_exact_delta_bits = exact_shapes.iter().map(|s| s.max_delta_bits());
            let variant_bits = shapes.iter().map(|s| s.max_bits());
            let variant_delta_bits = shapes.iter().map(|s| s.max_delta_bits());
            let plans = shapes.iter().map(|s| s.plan());
            // A fieldless enum is one word, its index: equal values are equal indices, and
            // `decode` refuses an index of `n` or more.
            let word = if parsed.iter().all(Vec::is_empty) {
                let limit = (n - 1) as u64;
                quote! {
                    const WORD: ::core::option::Option<::euc_transport::NetWord> =
                        ::core::option::Option::Some(::euc_transport::NetWord {
                            bits: #index_bits,
                            limit: #limit,
                        });
                    const DELTA_BITS: bool = true;
                    const DELTA_BITS_WHY: &'static str = "";

                    fn encode_delta_bits(
                        base: &mut ::euc_transport::BitReader<'_>,
                        target: &mut ::euc_transport::BitReader<'_>,
                        w: &mut ::euc_transport::BitWriter<'_>,
                    ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                        ::euc_transport::__derive::unit_enum_delta::<Self>(base, target, w)
                    }
                }
            } else {
                let text = format!("`{ident}` has no bitwise delta: it is an enum with fields");
                quote!(const DELTA_BITS_WHY: &'static str = #text;)
            };
            quote! {
                #word
                const MAX_BITS: u32 = #index_bits
                    + { let m = 0u32; #(let m = ::euc_transport::__derive::max(m, #variant_bits);)* m };
                const MAX_DELTA_BITS: u32 = 1u32 + ::euc_transport::__derive::max(
                    Self::MAX_BITS,
                    { let m = 0u32; #(let m = ::euc_transport::__derive::max(m, #variant_delta_bits);)* m },
                );
                const NET_PLAN: ::core::option::Option<&'static ::euc_transport::NetPlan> =
                    ::core::option::Option::Some(&::euc_transport::NetPlan {
                        is_enum: true,
                        variants: &[#(#plans),*],
                    });

                fn encode(
                    &self,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    match self { #(#encode_arms)* }
                    ::core::result::Result::Ok(())
                }

                fn decode(
                    r: &mut ::euc_transport::BitReader<'_>,
                ) -> ::core::result::Result<Self, ::euc_transport::BitError> {
                    ::core::result::Result::Ok(match #read_index {
                        #(#decode_arms,)*
                        _ => return ::core::result::Result::Err(::euc_transport::BitError::OutOfRange),
                    })
                }

                #[allow(unreachable_patterns)]
                fn encode_delta(
                    &self,
                    base: &Self,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    match (self, base) {
                        #(#delta_arms)*
                        _ => {
                            w.write_bool(false)?;
                            ::euc_transport::NetCodec::encode(self, w)?;
                        }
                    }
                    ::core::result::Result::Ok(())
                }

                fn decode_delta(
                    base: &Self,
                    r: &mut ::euc_transport::BitReader<'_>,
                ) -> ::core::result::Result<Self, ::euc_transport::BitError> {
                    if !r.read_bool()? {
                        return <Self as ::euc_transport::NetCodec>::decode(r);
                    }
                    ::core::result::Result::Ok(match base { #(#undelta_arms,)* })
                }

                const EXACT: bool = false #(|| #has_exact)*;
                const MAX_EXACT_BITS: u32 = #index_bits
                    + { let m = 0u32; #(let m = ::euc_transport::__derive::max(m, #variant_exact_bits);)* m };
                const MAX_EXACT_DELTA_BITS: u32 = 1u32 + ::euc_transport::__derive::max(
                    Self::MAX_EXACT_BITS,
                    { let m = 0u32; #(let m = ::euc_transport::__derive::max(m, #variant_exact_delta_bits);)* m },
                );

                fn encode_exact(
                    &self,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    match self { #(#x_encode_arms)* }
                    ::core::result::Result::Ok(())
                }

                fn decode_exact(
                    r: &mut ::euc_transport::BitReader<'_>,
                ) -> ::core::result::Result<Self, ::euc_transport::BitError> {
                    ::core::result::Result::Ok(match #read_index {
                        #(#x_decode_arms,)*
                        _ => return ::core::result::Result::Err(::euc_transport::BitError::OutOfRange),
                    })
                }

                #[allow(unreachable_patterns)]
                fn encode_delta_exact(
                    &self,
                    base: &Self,
                    w: &mut ::euc_transport::BitWriter<'_>,
                ) -> ::core::result::Result<(), ::euc_transport::BitError> {
                    match (self, base) {
                        #(#x_delta_arms)*
                        _ => {
                            w.write_bool(false)?;
                            ::euc_transport::NetCodec::encode_exact(self, w)?;
                        }
                    }
                    ::core::result::Result::Ok(())
                }

                fn decode_delta_exact(
                    base: &Self,
                    r: &mut ::euc_transport::BitReader<'_>,
                ) -> ::core::result::Result<Self, ::euc_transport::BitError> {
                    if !r.read_bool()? {
                        return <Self as ::euc_transport::NetCodec>::decode_exact(r);
                    }
                    ::core::result::Result::Ok(match base { #(#x_undelta_arms,)* })
                }
            }
        }
        Data::Union(data) => {
            return Err(Error::new(
                data.union_token.span,
                format!("`{ident}` is a union; NetCodec derives for structs and enums"),
            ))
        }
    };

    Ok(quote! {
        #[automatically_derived]
        #[allow(unused_variables, clippy::absurd_extreme_comparisons, clippy::unnecessary_cast)]
        impl #impl_generics ::euc_transport::NetCodec for #ident #ty_generics #where_clause {
            #body
        }

        #[automatically_derived]
        #[allow(unused_variables)]
        impl #impl_generics ::euc_transport::EntityRefs for #ident #ty_generics #where_clause {
            #refs
        }
    })
}

/// The body of the `EntityRefs` impl (REPL-38): the type's own, from `#[net_entity_ref]`, or
/// from its fields.
fn entity_refs_impl(input: &DeriveInput) -> Result<TokenStream> {
    let ident = &input.ident;
    let marker = input
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("net_entity_ref"))
        .collect::<Vec<_>>();
    if let Some(&attr) = marker.first() {
        if marker.len() > 1 || !matches!(attr.meta, syn::Meta::Path(_)) {
            return Err(Error::new_spanned(
                attr,
                "write `#[net_entity_ref]` once, with no arguments",
            ));
        }
        let one_u32 = match &input.data {
            Data::Struct(data) => match &data.fields {
                Fields::Unnamed(f) if f.unnamed.len() == 1 => {
                    let ty = &f.unnamed[0].ty;
                    quote!(#ty).to_string() == "u32"
                }
                _ => false,
            },
            _ => false,
        };
        if !one_u32 || !input.generics.params.is_empty() {
            return Err(Error::new_spanned(
                attr,
                format!(
                    "`#[net_entity_ref]` marks an entity id: `{ident}` must be a tuple struct of \
                     exactly one `u32`, with no generics"
                ),
            ));
        }
        return Ok(quote! {
            const ENTITY_REFS: bool = true;
            fn map_entity_refs(&mut self, f: &mut dyn ::core::ops::FnMut(&mut u32)) {
                f(&mut self.0);
            }
        });
    }
    Ok(match &input.data {
        Data::Struct(data) => {
            let parsed = fields(&data.fields)?;
            let shape = Shape {
                fields: &parsed,
                kind: &data.fields,
                exact: false,
            };
            let any = shape.entity_refs();
            let pattern = shape.pattern("");
            let visit = shape.map_entity_refs();
            quote! {
                const ENTITY_REFS: bool = #any;
                fn map_entity_refs(&mut self, f: &mut dyn ::core::ops::FnMut(&mut u32)) {
                    let Self #pattern = self;
                    #visit
                }
            }
        }
        Data::Enum(data) => {
            let mut any = Vec::new();
            let mut arms = Vec::new();
            for variant in &data.variants {
                let parsed = fields(&variant.fields)?;
                let shape = Shape {
                    fields: &parsed,
                    kind: &variant.fields,
                    exact: false,
                };
                any.push(shape.entity_refs());
                let pattern = shape.pattern("");
                let visit = shape.map_entity_refs();
                let name = &variant.ident;
                arms.push(quote!(Self::#name #pattern => { #visit }));
            }
            quote! {
                const ENTITY_REFS: bool = false #(|| #any)*;
                #[allow(unreachable_patterns)]
                fn map_entity_refs(&mut self, f: &mut dyn ::core::ops::FnMut(&mut u32)) {
                    match self { #(#arms)* }
                }
            }
        }
        // `expand` refuses a union with its own message.
        Data::Union(_) => quote!(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    fn texts(attr: Attribute) -> Result<Vec<(String, Option<String>)>> {
        let syn::Meta::List(list) = attr.meta else {
            panic!("not a list")
        };
        Ok(parse_args
            .parse2(list.tokens)?
            .into_iter()
            .map(|a| (a.key, a.value))
            .collect())
    }

    #[test]
    fn canonical_text_matches_reflection() {
        let got = texts(parse_quote!(
            #[net(a = 0 ..= 200, b = 200u16, c = 1_000, d = 0x10, e = -1.0f32..=1.0, f = 1e3,
                g = -3, k, l = r#type, m = 7usize, n = 5..)]
        ))
        .unwrap();
        let expected = [
            ("a", Some("0..=200")),
            ("b", Some("200")),
            ("c", Some("1000")),
            ("d", Some("16")),
            ("e", Some("-1.0..=1.0")),
            ("f", Some("1e3")),
            ("g", Some("-3")),
            ("k", None),
            ("l", Some("type")),
            ("m", Some("7")),
            ("n", Some("5..")),
        ];
        let expected: Vec<(String, Option<String>)> = expected
            .iter()
            .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
            .collect();
        assert_eq!(got, expected);
    }

    fn derive_error(input: DeriveInput) -> String {
        match expand(input) {
            Ok(_) => panic!("expected an error"),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn net_values_are_numbers_not_strings_bools_or_words() {
        let bits = "field `a`: `bits` takes a whole number such as `10`";
        let range = "field `a`: `range` takes a range such as `0..=200`";
        let precision = "field `a`: `precision` takes a number such as `0.01`";
        let cases: Vec<(DeriveInput, &str)> = vec![
            (
                parse_quote!(
                    struct S {
                        #[net(bits = "10")]
                        a: u16,
                    }
                ),
                bits,
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(range = "0..=5")]
                        a: u8,
                    }
                ),
                range,
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(range = -1.0..=1.0, precision = "0.01")]
                        a: f32,
                    }
                ),
                precision,
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(bits = true)]
                        a: u16,
                    }
                ),
                bits,
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(range = wide)]
                        a: u16,
                    }
                ),
                range,
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(bits = a::b)]
                        a: u16,
                    }
                ),
                bits,
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(bits = 8f32)]
                        a: u16,
                    }
                ),
                bits,
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(other = "x")]
                        a: u16,
                    }
                ),
                "field `a`: unknown `net` key `other`",
            ),
        ];
        for (input, expected) in cases {
            let message = derive_error(input);
            assert!(message.starts_with(expected), "{message}");
        }
        // A float suffix stays fine where the key takes a float.
        let ok: DeriveInput = parse_quote!(
            struct S {
                #[net(range = -1.0f32..=1.0, precision = 0.01f64)]
                a: f32,
            }
        );
        assert!(expand(ok).is_ok());
    }

    #[test]
    fn collections_empty_enums_and_unions_have_their_own_messages() {
        let message = derive_error(parse_quote!(
            struct S {
                a: Vec<u8>,
            }
        ));
        assert_eq!(
            message,
            "field `a`: `Vec<u8>` has no `NetCodec`; collections need `max_len`, which is not \
             supported yet; give the field a fixed-size type"
        );
        for input in [
            parse_quote!(
                struct S {
                    a: String,
                }
            ),
            parse_quote!(
                struct S {
                    a: Box<[u8]>,
                }
            ),
            parse_quote!(
                struct S {
                    a: HashMap<u8, u8>,
                }
            ),
            parse_quote!(
                struct S {
                    a: VecDeque<u8>,
                }
            ),
        ] {
            let input: DeriveInput = input;
            assert!(derive_error(input).contains("collections need `max_len`"));
        }
        // Names that only start like a collection are ordinary types.
        for input in [
            parse_quote!(
                struct S {
                    a: StringId,
                }
            ),
            parse_quote!(
                struct S {
                    a: VecPos,
                }
            ),
            parse_quote!(
                struct S {
                    a: Box<u8>,
                }
            ),
        ] {
            let input: DeriveInput = input;
            assert!(expand(input).is_ok());
        }
        assert_eq!(
            derive_error(parse_quote!(
                enum S {}
            )),
            "enum `S` has no variants, so no value exists to send"
        );
        let message = derive_error(parse_quote!(union S { a: u8 }));
        assert!(message.contains("`S` is a union"), "{message}");
    }

    #[test]
    fn grammar_edges_match_reflection() {
        for (input, expected) in [
            (
                parse_quote!(
                    struct S {
                        #[net(range = 5..=)]
                        x: u16,
                    }
                ),
                "needs an end after `..=`",
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(bits = 8u7)]
                        x: u16,
                    }
                ),
                "suffix `u7`",
            ),
            (
                parse_quote!(
                    struct S {
                        #[net(range = ..)]
                        x: u16,
                    }
                ),
                "needs an end",
            ),
        ] {
            let input: DeriveInput = input;
            let message = derive_error(input);
            assert!(message.contains(expected), "{message}");
        }
    }

    #[test]
    fn misplaced_empty_and_duplicate_net_are_errors_naming_the_place() {
        let message = derive_error(parse_quote! {
            #[net(bits = 8)]
            struct S { x: u8 }
        });
        assert!(message.contains("type `S`"), "{message}");
        let message = derive_error(parse_quote! {
            enum E { #[net(bits = 8)] A }
        });
        assert!(message.contains("variant `A`"), "{message}");
        let message = derive_error(parse_quote! {
            struct S { #[net()] x: u8 }
        });
        assert!(
            message.contains("field `x`") && message.contains("empty"),
            "{message}"
        );
        let message = derive_error(parse_quote! {
            struct S { #[net(bits = 8)] #[net(bits = 9)] x: u8 }
        });
        assert!(
            message.contains("field `x`") && message.contains("appears twice"),
            "{message}"
        );
        let message = derive_error(parse_quote! {
            struct S { #[net] x: u8 }
        });
        assert!(
            message.contains("write `#[net(key = value, ...)]`"),
            "{message}"
        );
    }

    #[test]
    fn skip_is_found_without_parsing_reflection() {
        let field: syn::Field = parse_quote!(#[reflect(rename = "y", skip)] x: u8);
        assert!(is_skipped(&field.attrs));
        let field: syn::Field = parse_quote!(#[reflect(attr(skip))] x: u8);
        assert!(!is_skipped(&field.attrs));
        let field: syn::Field = parse_quote!(#[reflect(skip_me)] x: u8);
        assert!(!is_skipped(&field.attrs));
    }
}
