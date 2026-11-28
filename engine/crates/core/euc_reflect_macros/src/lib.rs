//! `#[derive(Reflect)]`. Use it through `euc_reflect`, which re-exports it.
//!
//! ```ignore
//! use euc_reflect::Reflect;
//!
//! #[derive(Reflect)]
//! #[reflect(attr(save))]
//! struct Health {
//!     #[reflect(attr(range = "0..=1000"), attr(unit = "hp"))]
//!     current: u32,
//!     #[reflect(skip)] // not reflected; Default on load
//!     cached: f32,
//!     #[reflect(default)] // Default when the input has no such field
//!     regen: f32,
//!     #[reflect(hint(range(min = 0, max = 1000), step = 10, unit = "hp", tooltip = "Hit points"))]
//!     #[reflect(rename = "max")]
//!     maximum: u32,
//! }
//! ```
//!
//! A struct becomes a `Value::Struct` named after the type, with a field per reflected field
//! (`0`, `1`... for a tuple struct). An enum becomes a `Value::Enum` whose payload is `Unit` for
//! a unit variant and a `Value::Struct` named after the variant otherwise. Every type parameter
//! gets a `Reflect` bound.
//!
//! Two foreign attributes are stored for the modules that own them, without interpretation
//! (REFL-04): `#[net(k = v, ...)]` on a field becomes `net.<k>` attrs, and `#[replicated(...)]` on
//! a type becomes a `replicated` marker and `replicated.<k>` attrs, all in source order with
//! values as canonical text. See `foreign.rs` for the grammar.

#![forbid(unsafe_code)]

mod foreign;
mod script_api;

use foreign::Place;
use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{
    parse_macro_input, Attribute, Data, DeriveInput, Error, Fields, GenericParam, Lit, LitStr,
    Result,
};

/// Implements `euc_reflect::Reflect` and its `TypeInfo`. See the crate docs.
#[proc_macro_derive(Reflect, attributes(reflect, net))]
pub fn derive_reflect(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    expand(input)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// Marks a public function, or the public methods of an inherent `impl` block, as part of the
/// script API and records an `euc_reflect::FnInfo` for each (REFL-07). See
/// `euc_reflect::script_api` for the arguments and the rules.
#[proc_macro_attribute]
pub fn script_api(
    args: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    script_api::expand(args.into(), item.into())
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// `fn_info!(path::to::function)`: the `&'static euc_reflect::FnInfo` that `#[script_api]`
/// wrote beside a free function.
#[proc_macro]
pub fn fn_info(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    script_api::fn_info(input.into())
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

/// An opaque `attr(key)` or `attr(key = "value")`.
struct AttrArg {
    key: String,
    value: Option<String>,
}

fn attr_tokens(attrs: &[AttrArg]) -> TokenStream {
    let items = attrs.iter().map(|attr| {
        let key = &attr.key;
        let value = match &attr.value {
            Some(value) => quote!(::core::option::Option::Some(#value)),
            None => quote!(::core::option::Option::None),
        };
        quote!(::euc_reflect::Attr { key: #key, value: #value })
    });
    quote!(&[#(#items),*])
}

/// Reads `attr(...)`'s contents: keys, each with an optional literal value.
fn parse_attr_list(meta: &syn::meta::ParseNestedMeta, out: &mut Vec<AttrArg>) -> Result<()> {
    meta.parse_nested_meta(|inner| {
        let ident = inner
            .path
            .get_ident()
            .ok_or_else(|| inner.error("an attr key is one word, such as `save` or `unit`"))?;
        let key = ident.to_string();
        // The foreign namespaces own their keys: `attr(replicated)` would pass for a marker.
        if let Some((ns, _)) = foreign::NAMESPACES.iter().find(|(ns, _)| *ns == key) {
            return Err(Error::new_spanned(
                ident,
                format!("`{ns}` is reserved for `#[{ns}]`; reflect `attr` keys cannot use it"),
            ));
        }
        let value = if inner.input.peek(syn::Token![=]) {
            let lit: Lit = inner.value()?.parse()?;
            Some(match lit {
                Lit::Str(s) => s.value(),
                Lit::Int(i) => i.base10_digits().to_string(),
                Lit::Float(f) => f.base10_digits().to_string(),
                Lit::Bool(b) => b.value.to_string(),
                other => {
                    return Err(Error::new_spanned(
                        other,
                        format!("attr `{key}` takes a string, number or bool"),
                    ))
                }
            })
        } else {
            None
        };
        out.push(AttrArg { key, value });
        Ok(())
    })
}

/// A number literal, negative or not, as an `f64`. A literal too large for an `f64`, such as
/// `1e400`, parses as infinite; it is an error naming `field`, since `f64_suffixed` panics on a
/// value that is not finite.
fn parse_number(input: syn::parse::ParseStream, field: &str) -> Result<f64> {
    let negative = input.peek(syn::Token![-]);
    if negative {
        input.parse::<syn::Token![-]>()?;
    }
    let lit: Lit = input.parse()?;
    let value = match &lit {
        Lit::Int(i) => i.base10_parse::<f64>()?,
        Lit::Float(f) => f.base10_parse::<f64>()?,
        other => return Err(Error::new_spanned(other, "expected a number")),
    };
    if !value.is_finite() {
        return Err(Error::new_spanned(
            &lit,
            format!("the hint on field `{field}` has a number too large for an f64"),
        ));
    }
    Ok(if negative { -value } else { value })
}

/// Reads `hint(...)`: `range(min = 0, max = 10)` (or one end, `range(min = 0)`, leaving the
/// other infinite), `step = 0.5`, `unit = "m"`,
/// `tooltip = "..."`, `hidden` and `read_only`.
fn parse_hints(
    meta: &syn::meta::ParseNestedMeta,
    field: &str,
    out: &mut Vec<TokenStream>,
) -> Result<()> {
    meta.parse_nested_meta(|hint| {
        let hint_name = path_text(&hint.path);
        let tokens = match hint_name.as_str() {
            "range" => {
                let (mut min, mut max) = (None, None);
                hint.parse_nested_meta(|bound| {
                    let value = parse_number(bound.value()?, field)?;
                    if bound.path.is_ident("min") {
                        min = Some(value);
                    } else if bound.path.is_ident("max") {
                        max = Some(value);
                    } else {
                        return Err(bound.error("a range takes `min = ...` and `max = ...`"));
                    }
                    Ok(())
                })?;
                if min.is_none() && max.is_none() {
                    return Err(hint.error(format!(
                        "the range on field `{field}` needs `min`, `max` or both"
                    )));
                }
                if let (Some(min), Some(max)) = (min, max)
                    && min > max
                {
                    return Err(hint.error(format!(
                        "the range on field `{field}` has min {min} above max {max}"
                    )));
                }
                // An open end is infinite.
                let min = match min {
                    Some(min) => {
                        let min = proc_macro2::Literal::f64_suffixed(min);
                        quote!(#min)
                    }
                    None => quote!(::core::primitive::f64::NEG_INFINITY),
                };
                let max = match max {
                    Some(max) => {
                        let max = proc_macro2::Literal::f64_suffixed(max);
                        quote!(#max)
                    }
                    None => quote!(::core::primitive::f64::INFINITY),
                };
                quote!(::euc_reflect::EditorHint::Range { min: #min, max: #max })
            }
            "step" => {
                let step = parse_number(hint.value()?, field)?;
                if step <= 0.0 {
                    return Err(hint.error(format!("the step on field `{field}` must be above 0")));
                }
                let step = proc_macro2::Literal::f64_suffixed(step);
                quote!(::euc_reflect::EditorHint::Step(#step))
            }
            "unit" => {
                let unit = hint.value()?.parse::<LitStr>()?;
                quote!(::euc_reflect::EditorHint::Unit(#unit))
            }
            "tooltip" => {
                let text = hint.value()?.parse::<LitStr>()?;
                quote!(::euc_reflect::EditorHint::Tooltip(#text))
            }
            "hidden" => quote!(::euc_reflect::EditorHint::Hidden),
            "read_only" => quote!(::euc_reflect::EditorHint::ReadOnly),
            other => {
                return Err(hint.error(format!(
                    "unknown hint `{other}` on field `{field}`; a hint is `range(min, max)`, \
                     `step`, `unit`, `tooltip`, `hidden` or `read_only`"
                )))
            }
        };
        out.push(tokens);
        Ok(())
    })
}

/// Moves foreign entries into `out` as attrs.
fn push_foreign(entries: Vec<foreign::Entry>, out: &mut Vec<AttrArg>) {
    out.extend(
        entries
            .into_iter()
            .map(|(key, value)| AttrArg { key, value }),
    );
}

/// Whether `segment` is an ASCII Rust identifier without `r#`: a letter or `_` then letters,
/// digits and `_`, and not `_` alone.
fn is_path_segment(segment: &str) -> bool {
    let mut chars = segment.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    segment != "_" && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Checks a `#[reflect(path = "...")]` pin (ECS-22) against the type's unraw ident.
fn check_path(pin: &LitStr, ident: &str) -> Result<()> {
    check_path_of(pin, ident, "the type's name", "reflect")
}

/// [`check_path`] for any item: `noun` names what the path must end in, and `which` names the
/// attribute in messages.
fn check_path_of(pin: &LitStr, ident: &str, noun: &str, which: &str) -> Result<()> {
    let text = pin.value();
    let segments: Vec<&str> = text.split("::").collect();
    if segments.len() < 2 {
        return Err(Error::new_spanned(
            pin,
            format!(
                "the {which} path `{text}` needs two or more `::`-separated segments, such as \
                 `my_game::{ident}`"
            ),
        ));
    }
    if let Some(at) = segments.iter().position(|s| s.is_empty()) {
        return Err(Error::new_spanned(
            pin,
            format!(
                "the {which} path `{text}` has an empty segment at position {}",
                at + 1
            ),
        ));
    }
    if let Some(bad) = segments.iter().find(|s| !is_path_segment(s)) {
        return Err(Error::new_spanned(
            pin,
            format!(
                "the {which} path `{text}` has segment `{bad}`, which is not an ASCII Rust \
                 identifier (without `r#`)"
            ),
        ));
    }
    let last = segments[segments.len() - 1];
    if last != ident {
        return Err(Error::new_spanned(
            pin,
            format!("the {which} path `{text}` must end in {noun} `{ident}`, not `{last}`"),
        ));
    }
    Ok(())
}

/// What `#[reflect(...)]` and `#[replicated(...)]` say on the type itself.
struct TypeAttrs {
    /// In source order.
    attrs: Vec<AttrArg>,
    /// `path = "..."`, checked.
    path: Option<LitStr>,
    /// `version = N`; 1 without it.
    version: u16,
}

/// The `#[reflect(...)]` and `#[replicated(...)]` on the type itself, in source order. `ident` is
/// the unraw type ident a `path` pin must end in.
fn type_attrs(attrs: &[Attribute], type_name: &str, ident: &str) -> Result<TypeAttrs> {
    let mut out = Vec::new();
    let mut path: Option<LitStr> = None;
    let mut version: Option<u16> = None;
    let mut foreign = foreign::Reader::new(Place::Type(type_name));
    for attr in attrs {
        if let Some(entries) = foreign.read(attr)? {
            push_foreign(entries, &mut out);
            continue;
        }
        if !attr.path().is_ident("reflect") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("attr") {
                parse_attr_list(&meta, &mut out)
            } else if meta.path.is_ident("path") {
                let pin = meta.value()?.parse::<LitStr>()?;
                if path.is_some() {
                    return Err(Error::new_spanned(
                        &pin,
                        format!("`{type_name}` has `path` twice; a type takes one reflect path"),
                    ));
                }
                check_path(&pin, ident)?;
                path = Some(pin);
                Ok(())
            } else if meta.path.is_ident("version") {
                let lit = meta.value()?.parse::<syn::LitInt>()?;
                let parsed = lit.base10_parse::<u16>()?;
                if parsed == 0 {
                    return Err(Error::new_spanned(
                        &lit,
                        format!("`{type_name}` has `version = 0`; versions start at 1"),
                    ));
                }
                if version.is_some() {
                    return Err(Error::new_spanned(
                        &lit,
                        format!("`{type_name}` has `version` twice; a type has one version"),
                    ));
                }
                version = Some(parsed);
                Ok(())
            } else {
                Err(meta.error(format!(
                    "unknown reflect attribute `{}` on a type; a type takes `attr(...)`, \
                     `path = \"...\"` and `version = N`",
                    path_text(&meta.path)
                )))
            }
        })?;
    }
    Ok(TypeAttrs {
        attrs: out,
        path,
        version: version.unwrap_or(1),
    })
}

fn path_text(path: &syn::Path) -> String {
    quote!(#path).to_string().replace(' ', "")
}

/// One field and its `#[reflect(...)]`.
struct Field {
    /// `self.name` or a tuple index.
    member: syn::Member,
    ty: syn::Type,
    /// The name in a `Value`.
    name: String,
    skip: bool,
    default: bool,
    attrs: Vec<AttrArg>,
    /// `euc_reflect::EditorHint` expressions.
    hints: Vec<TokenStream>,
    /// The doc comment.
    doc: String,
}

/// The `///` lines of `attrs`, trimmed and joined by spaces.
fn doc_text(attrs: &[Attribute]) -> String {
    let lines: Vec<String> = attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) => match &nv.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: Lit::Str(s), ..
                }) => Some(s.value().trim().to_string()),
                _ => None,
            },
            _ => None,
        })
        .filter(|line| !line.is_empty())
        .collect();
    lines.join(" ")
}

fn fields(fields: &Fields) -> Result<Vec<Field>> {
    let mut out: Vec<Field> = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let (member, mut name) = match &field.ident {
            Some(ident) => (syn::Member::Named(ident.clone()), ident.to_string()),
            None => (syn::Member::Unnamed(index.into()), index.to_string()),
        };
        let field_name = name.clone();
        let mut parsed = Field {
            member,
            ty: field.ty.clone(),
            name: String::new(),
            skip: false,
            default: false,
            attrs: Vec::new(),
            hints: Vec::new(),
            doc: doc_text(&field.attrs),
        };
        let mut foreign = foreign::Reader::new(Place::Field(&field_name));
        for attr in &field.attrs {
            if let Some(entries) = foreign.read(attr)? {
                push_foreign(entries, &mut parsed.attrs);
                continue;
            }
            if !attr.path().is_ident("reflect") {
                continue;
            }
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("skip") {
                    parsed.skip = true;
                } else if meta.path.is_ident("default") {
                    parsed.default = true;
                } else if meta.path.is_ident("rename") {
                    name = meta.value()?.parse::<LitStr>()?.value();
                } else if meta.path.is_ident("attr") {
                    parse_attr_list(&meta, &mut parsed.attrs)?;
                } else if meta.path.is_ident("hint") {
                    parse_hints(&meta, &field_name, &mut parsed.hints)?;
                } else if meta.path.is_ident("path") {
                    return Err(meta.error(format!(
                        "`path` goes on the type, not on field `{field_name}`"
                    )));
                } else {
                    return Err(meta.error(format!(
                        "unknown reflect attribute `{}` on field `{field_name}`; a field takes \
                         `skip`, `default`, `rename = \"...\"`, `attr(...)` or `hint(...)`",
                        path_text(&meta.path)
                    )));
                }
                Ok(())
            })?;
        }
        if parsed.skip && (parsed.default || !parsed.attrs.is_empty() || !parsed.hints.is_empty()) {
            return Err(Error::new_spanned(
                field,
                format!(
                    "field `{field_name}` is `skip`, so it takes no other reflect or net attribute"
                ),
            ));
        }
        // Two fields that reflect under one name would write two entries with it, and
        // `from_value` would read the first for both (REFL-12).
        if !parsed.skip
            && let Some(other) = out.iter().find(|f| !f.skip && f.name == name)
        {
            let other = match &other.member {
                syn::Member::Named(ident) => ident.to_string(),
                syn::Member::Unnamed(index) => index.index.to_string(),
            };
            return Err(Error::new_spanned(
                field,
                format!(
                    "field `{field_name}` reflects as `{name}`, the same name as field \
                     `{other}`; rename one"
                ),
            ));
        }
        parsed.name = name;
        out.push(parsed);
    }
    Ok(out)
}

/// Whether `tokens` holds `Self`, a lifetime, or one of the holder's generic parameters. The
/// type's description is a `static`, which can name none of them.
fn names_outer_item(tokens: TokenStream, params: &[String]) -> bool {
    tokens.into_iter().any(|token| match token {
        proc_macro2::TokenTree::Ident(ident) => {
            let ident = ident.to_string();
            ident == "Self" || params.contains(&ident)
        }
        proc_macro2::TokenTree::Punct(punct) => punct.as_char() == '\'',
        proc_macro2::TokenTree::Group(group) => names_outer_item(group.stream(), params),
        proc_macro2::TokenTree::Literal(_) => false,
    })
}

/// `tokens` with every `Self` replaced by `holder`.
fn replace_self(tokens: TokenStream, holder: &syn::Ident) -> TokenStream {
    tokens
        .into_iter()
        .map(|token| match token {
            proc_macro2::TokenTree::Ident(ident) if ident == "Self" => {
                proc_macro2::TokenTree::Ident(syn::Ident::new(&holder.to_string(), ident.span()))
            }
            proc_macro2::TokenTree::Group(group) => {
                let mut replaced = proc_macro2::Group::new(
                    group.delimiter(),
                    replace_self(group.stream(), holder),
                );
                replaced.set_span(group.span());
                proc_macro2::TokenTree::Group(replaced)
            }
            other => other,
        })
        .collect()
}

/// The holder a field's type is recorded for: its name, whether it has any generic parameter
/// (lifetimes included), and its type and const parameters by name.
struct Holder<'a> {
    ident: &'a syn::Ident,
    generic: bool,
    params: Vec<String>,
}

/// The `FieldInfo`s of the fields that are not skipped. Each records its type (REFL-05). In a
/// holder with no generic parameter, `Self` stands for the holder and is recorded as it. A
/// field whose type still names something the description's `static` cannot (a generic
/// parameter, a lifetime, `Self` of a generic holder) is marked unrecorded instead.
fn field_infos(fields: &[Field], holder: &Holder) -> TokenStream {
    let items = fields.iter().filter(|f| !f.skip).map(|field| {
        let name = &field.name;
        let ty = &field.ty;
        let type_name = quote!(#ty).to_string().replace(' ', "");
        // The field's type itself, so nothing has to find it again from `type_name`, which
        // is only how the source spelt it (REFL-05).
        let recorded = if holder.generic {
            quote!(#ty)
        } else {
            replace_self(quote!(#ty), holder.ident)
        };
        let type_info = if names_outer_item(recorded.clone(), &holder.params) {
            quote!(.with_type_unrecorded())
        } else {
            quote_spanned! {ty.span()=>
                .with_type_info(<#recorded as ::euc_reflect::Reflect>::type_info)
            }
        };
        let attrs = attr_tokens(&field.attrs);
        let hints = &field.hints;
        let optional = field.default;
        let doc = &field.doc;
        quote! {
            ::euc_reflect::FieldInfo::new(#name, #type_name)
                .with_attrs(#attrs)
                .with_hints(&[#(#hints),*])
                .with_optional(#optional)
                .with_doc(#doc)
                #type_info
        }
    });
    quote!(&[#(#items),*])
}

/// `Value` fields from bindings `bind(field)`.
fn to_fields(fields: &[Field], bind: impl Fn(&Field) -> TokenStream) -> TokenStream {
    let items = fields.iter().filter(|f| !f.skip).map(|field| {
        let name = &field.name;
        let value = bind(field);
        quote!((::std::string::String::from(#name), ::euc_reflect::Reflect::to_value(#value)))
    });
    quote!(::std::vec![#(#items),*])
}

/// A constructor body (`{ a: ..., b: ... }` or `( ..., ... )`) reading from `fields`, a slice
/// of `(String, Value)`.
fn from_fields(shape: &Fields, fields: &[Field]) -> TokenStream {
    let values = fields.iter().map(|field| {
        let ty = &field.ty;
        let default = quote_spanned!(ty.span()=> <#ty as ::core::default::Default>::default());
        if field.skip {
            return default;
        }
        let name = &field.name;
        let missing = if field.default {
            default
        } else {
            quote!(return ::core::result::Result::Err(::euc_reflect::__derive::missing(#name)))
        };
        quote! {
            match ::euc_reflect::__derive::field(fields, #name) {
                ::core::option::Option::Some(value) => ::euc_reflect::FromReflect::from_value(value)?,
                ::core::option::Option::None => #missing,
            }
        }
    });
    match shape {
        Fields::Named(_) => {
            let members = fields.iter().map(|f| &f.member);
            quote!({ #(#members: #values),* })
        }
        Fields::Unnamed(_) => quote!(( #(#values),* )),
        Fields::Unit => quote!(),
    }
}

fn variant_name(variant: &syn::Variant) -> Result<String> {
    foreign::reject_all(&variant.attrs, Place::Variant(&variant.ident.to_string()))?;
    let mut name = variant.ident.to_string();
    for attr in variant
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("reflect"))
    {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                name = meta.value()?.parse::<LitStr>()?.value();
                Ok(())
            } else if meta.path.is_ident("path") {
                Err(meta.error(format!(
                    "`path` goes on the type, not on variant `{}`",
                    variant.ident
                )))
            } else {
                Err(meta.error(format!(
                    "unknown reflect attribute `{}` on variant `{}`; a variant takes \
                     `rename = \"...\"`",
                    path_text(&meta.path),
                    variant.ident
                )))
            }
        })?;
    }
    Ok(name)
}

/// The binding a variant's field takes in a pattern, with `prefix` before its name. Two
/// patterns matched together use prefixes neither of which starts the other (`__m_`, `__b_`), so
/// fields `a` and `new_a` cannot bind one name twice.
fn binding(prefix: &str, field: &Field) -> syn::Ident {
    match &field.member {
        syn::Member::Named(ident) => format_ident!("{}{}", prefix, ident),
        syn::Member::Unnamed(index) => format_ident!("{}{}", prefix, index.index),
    }
}

/// A pattern for a variant that binds its reflected fields to `prefix`-named bindings.
fn variant_pattern(shape: &Fields, fields: &[Field], prefix: &str) -> TokenStream {
    match shape {
        Fields::Named(_) => {
            let binds = fields.iter().filter(|f| !f.skip).map(|field| {
                let member = &field.member;
                let b = binding(prefix, field);
                quote!(#member: #b)
            });
            quote!({ #(#binds,)* .. })
        }
        Fields::Unnamed(_) => {
            let binds = fields.iter().map(|field| {
                if field.skip {
                    quote!(_)
                } else {
                    let b = binding(prefix, field);
                    quote!(#b)
                }
            });
            quote!(( #(#binds),* ))
        }
        Fields::Unit => quote!(),
    }
}

/// `match name { "a" => Some(a), .. }` over reflected fields, each reached by `reach(field)`.
fn field_match(fields: &[Field], reach: impl Fn(&Field) -> TokenStream) -> TokenStream {
    let arms = fields.iter().filter(|f| !f.skip).map(|field| {
        let name = &field.name;
        let reached = reach(field);
        quote!(#name => ::core::option::Option::Some(#reached))
    });
    quote! {
        match name {
            #(#arms,)*
            _ => ::core::option::Option::None,
        }
    }
}

/// Writes each reflected field in place from `fields` (a slice of `(String, Value)`), with the
/// checked build's field as the fallback (REFL-15).
fn assign_fields(
    fields: &[Field],
    slot: impl Fn(&Field) -> TokenStream,
    built: impl Fn(&Field) -> TokenStream,
) -> TokenStream {
    let steps = fields.iter().filter(|f| !f.skip).map(|field| {
        let name = &field.name;
        let slot = slot(field);
        let built = built(field);
        quote! {
            ::euc_reflect::__derive::assign(
                #slot,
                #built,
                ::euc_reflect::__derive::field(fields, #name),
            )?;
        }
    });
    quote!(#(#steps)*)
}

fn expand(input: DeriveInput) -> Result<TokenStream> {
    let ident = &input.ident;
    let type_name = ident.to_string();
    let unraw = syn::ext::IdentExt::unraw(ident).to_string();
    let type_attrs = type_attrs(&input.attrs, &type_name, &unraw)?;
    let attrs = attr_tokens(&type_attrs.attrs);
    // The one path (ECS-22): the pin, or the module path and the unraw ident. `TypeInfo::path`
    // and `TypePath::PATH` are these same tokens.
    let version = type_attrs.version;
    let path = match &type_attrs.path {
        Some(pin) => quote!(#pin),
        None => quote!(::core::concat!(::core::module_path!(), "::", #unraw)),
    };

    let mut generics = input.generics.clone();
    for param in &mut generics.params {
        if let GenericParam::Type(param) = param {
            param.bounds.push(syn::parse_quote!(::euc_reflect::Reflect));
        }
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    // Building the type builds its parameters, so they are `FromReflect` there (REFL-11), and
    // in `Reflect` too, whose `set_value` builds the new value before writing it (REFL-15).
    let mut from_generics = input.generics.clone();
    for param in &mut from_generics.params {
        if let GenericParam::Type(param) = param {
            param
                .bounds
                .push(syn::parse_quote!(::euc_reflect::FromReflect));
        }
    }
    let (from_impl_generics, _, from_where_clause) = from_generics.split_for_impl();
    let holder = Holder {
        ident,
        generic: !input.generics.params.is_empty(),
        params: input
            .generics
            .params
            .iter()
            .filter_map(|param| match param {
                GenericParam::Type(param) => Some(param.ident.to_string()),
                GenericParam::Const(param) => Some(param.ident.to_string()),
                GenericParam::Lifetime(_) => None,
            })
            .collect(),
    };

    let (kind, info_fields, info_variants, to_value, from_value, access) = match &input.data {
        Data::Struct(data) => {
            let parsed = fields(&data.fields)?;
            let kind = match data.fields {
                Fields::Unnamed(_) => quote!(TupleStruct),
                _ => quote!(Struct),
            };
            let to = to_fields(&parsed, |field| {
                let member = &field.member;
                quote!(&self.#member)
            });
            let build = from_fields(&data.fields, &parsed);
            let get = field_match(&parsed, |field| {
                let member = &field.member;
                quote!(&self.#member as &dyn ::euc_reflect::Reflect)
            });
            let get_mut = field_match(&parsed, |field| {
                let member = &field.member;
                quote!(&mut self.#member as &mut dyn ::euc_reflect::Reflect)
            });
            let assign = assign_fields(
                &parsed,
                |field| {
                    let member = &field.member;
                    quote!(&mut self.#member)
                },
                |field| {
                    let member = &field.member;
                    quote!(&mut built.#member)
                },
            );
            let access = quote! {
                #[allow(unused_variables)]
                fn reflect_field(&self, name: &str) -> ::core::option::Option<&dyn ::euc_reflect::Reflect> {
                    #get
                }

                #[allow(unused_variables)]
                fn reflect_field_mut(
                    &mut self,
                    name: &str,
                ) -> ::core::option::Option<&mut dyn ::euc_reflect::Reflect> {
                    #get_mut
                }

                #[allow(unused_variables, unused_mut)]
                fn set_value(
                    &mut self,
                    value: &::euc_reflect::Value,
                ) -> ::core::result::Result<(), ::euc_reflect::ReflectError> {
                    let mut built = <Self as ::euc_reflect::FromReflect>::from_value(value)?;
                    let fields = ::euc_reflect::__derive::struct_fields(value, #type_name)?;
                    #assign
                    ::core::result::Result::Ok(())
                }
            };
            (
                kind,
                field_infos(&parsed, &holder),
                quote!(&[]),
                quote! {
                    ::euc_reflect::Value::Struct {
                        name: ::std::string::String::from(#type_name),
                        fields: #to,
                    }
                },
                quote! {
                    let fields = ::euc_reflect::__derive::struct_fields(value, #type_name)?;
                    ::core::result::Result::Ok(Self #build)
                },
                access,
            )
        }
        Data::Enum(data) => {
            let mut infos = Vec::new();
            let mut to_arms = Vec::new();
            let mut from_arms = Vec::new();
            let mut get_arms = Vec::new();
            let mut get_mut_arms = Vec::new();
            let mut set_arms = Vec::new();
            let mut v_names: Vec<(String, String)> = Vec::new();
            for variant in &data.variants {
                let v_ident = &variant.ident;
                let v_name = variant_name(variant)?;
                if let Some((_, other)) = v_names.iter().find(|(n, _)| *n == v_name) {
                    return Err(Error::new_spanned(
                        variant,
                        format!(
                            "variant `{v_ident}` reflects as `{v_name}`, the same name as \
                             variant `{other}`; rename one"
                        ),
                    ));
                }
                v_names.push((v_name.clone(), v_ident.to_string()));
                let parsed = fields(&variant.fields)?;
                let v_fields = field_infos(&parsed, &holder);
                infos.push(quote!(::euc_reflect::VariantInfo::new(#v_name, #v_fields)));
                let pattern = match &variant.fields {
                    Fields::Named(_) => {
                        let binds = parsed.iter().map(|field| {
                            let member = &field.member;
                            if field.skip {
                                quote!(#member: _)
                            } else {
                                let b = binding("__", field);
                                quote!(#member: #b)
                            }
                        });
                        quote!({ #(#binds),* })
                    }
                    Fields::Unnamed(_) => {
                        let binds = parsed.iter().map(|field| {
                            if field.skip {
                                quote!(_)
                            } else {
                                let b = binding("__", field);
                                quote!(#b)
                            }
                        });
                        quote!(( #(#binds),* ))
                    }
                    Fields::Unit => quote!(),
                };
                let payload = if matches!(variant.fields, Fields::Unit) {
                    quote!(::euc_reflect::Value::Unit)
                } else {
                    let to = to_fields(&parsed, |field| {
                        let b = binding("__", field);
                        quote!(#b)
                    });
                    quote! {
                        ::euc_reflect::Value::Struct {
                            name: ::std::string::String::from(#v_name),
                            fields: #to,
                        }
                    }
                };
                to_arms.push(quote! {
                    Self::#v_ident #pattern => ::euc_reflect::Value::Enum {
                        variant: ::std::string::String::from(#v_name),
                        payload: ::std::boxed::Box::new(#payload),
                    }
                });
                let mine = variant_pattern(&variant.fields, &parsed, "__m_");
                let theirs = variant_pattern(&variant.fields, &parsed, "__b_");
                let get = field_match(&parsed, |field| {
                    let b = binding("__m_", field);
                    quote!(#b as &dyn ::euc_reflect::Reflect)
                });
                let get_mut = field_match(&parsed, |field| {
                    let b = binding("__m_", field);
                    quote!(#b as &mut dyn ::euc_reflect::Reflect)
                });
                get_arms.push(quote!(Self::#v_ident #mine => #get));
                get_mut_arms.push(quote!(Self::#v_ident #mine => #get_mut));
                let assign = assign_fields(
                    &parsed,
                    |field| {
                        let b = binding("__m_", field);
                        quote!(#b)
                    },
                    |field| {
                        let b = binding("__b_", field);
                        quote!(#b)
                    },
                );
                set_arms.push(if parsed.iter().all(|f| f.skip) {
                    quote!((Self::#v_ident #mine, Self::#v_ident #theirs) => {})
                } else {
                    quote! {
                        (Self::#v_ident #mine, Self::#v_ident #theirs) => {
                            let fields = ::euc_reflect::__derive::struct_fields(payload, #v_name)?;
                            #assign
                        }
                    }
                });
                let build = from_fields(&variant.fields, &parsed);
                from_arms.push(if matches!(variant.fields, Fields::Unit) {
                    quote!(#v_name => ::core::result::Result::Ok(Self::#v_ident))
                } else {
                    quote! {
                        #v_name => {
                            let fields = ::euc_reflect::__derive::struct_fields(payload, #v_name)?;
                            ::core::result::Result::Ok(Self::#v_ident #build)
                        }
                    }
                });
            }
            let access = if data.variants.is_empty() {
                quote! {
                    #[allow(unused_variables)]
                    fn reflect_field(&self, name: &str) -> ::core::option::Option<&dyn ::euc_reflect::Reflect> {
                        match *self {}
                    }

                    #[allow(unused_variables)]
                    fn reflect_field_mut(
                        &mut self,
                        name: &str,
                    ) -> ::core::option::Option<&mut dyn ::euc_reflect::Reflect> {
                        match *self {}
                    }

                    fn set_value(
                        &mut self,
                        value: &::euc_reflect::Value,
                    ) -> ::core::result::Result<(), ::euc_reflect::ReflectError> {
                        *self = <Self as ::euc_reflect::FromReflect>::from_value(value)?;
                        ::core::result::Result::Ok(())
                    }
                }
            } else {
                quote! {
                    #[allow(unused_variables)]
                    fn reflect_field(&self, name: &str) -> ::core::option::Option<&dyn ::euc_reflect::Reflect> {
                        match self { #(#get_arms,)* }
                    }

                    #[allow(unused_variables)]
                    fn reflect_field_mut(
                        &mut self,
                        name: &str,
                    ) -> ::core::option::Option<&mut dyn ::euc_reflect::Reflect> {
                        match self { #(#get_mut_arms,)* }
                    }

                    #[allow(unused_variables, unreachable_patterns)]
                    fn set_value(
                        &mut self,
                        value: &::euc_reflect::Value,
                    ) -> ::core::result::Result<(), ::euc_reflect::ReflectError> {
                        let mut built = <Self as ::euc_reflect::FromReflect>::from_value(value)?;
                        // Another variant is taken whole; the same one is written field by
                        // field, so its skipped fields keep their values.
                        if ::core::mem::discriminant(self) != ::core::mem::discriminant(&built) {
                            *self = built;
                            return ::core::result::Result::Ok(());
                        }
                        let (_, payload) = ::euc_reflect::__derive::enum_parts(value, #type_name)?;
                        match (self, &mut built) {
                            #(#set_arms,)*
                            _ => {}
                        }
                        ::core::result::Result::Ok(())
                    }
                }
            };
            (
                quote!(Enum),
                quote!(&[]),
                quote!(&[#(#infos),*]),
                if data.variants.is_empty() {
                    quote!(match *self {})
                } else {
                    quote!(match self { #(#to_arms,)* })
                },
                quote! {
                    let (variant, payload) = ::euc_reflect::__derive::enum_parts(value, #type_name)?;
                    match variant {
                        #(#from_arms,)*
                        other => ::core::result::Result::Err(
                            ::euc_reflect::__derive::unknown_variant(#type_name, other),
                        ),
                    }
                },
                access,
            )
        }
        Data::Union(data) => {
            return Err(Error::new(
                data.union_token.span,
                format!("`{type_name}` is a union; Reflect derives for structs and enums"),
            ))
        }
    };

    // A deprecated type still reflects; its own impls should not warn.
    Ok(quote! {
        #[allow(deprecated)]
        impl #from_impl_generics ::euc_reflect::Reflect for #ident #ty_generics #from_where_clause {
            fn type_name(&self) -> &'static str {
                #type_name
            }

            fn type_info() -> &'static ::euc_reflect::TypeInfo {
                static INFO: ::euc_reflect::TypeInfo =
                    ::euc_reflect::TypeInfo::leaf(#type_name, ::euc_reflect::TypeKind::#kind)
                        .with_path(#path)
                        .with_fields(#info_fields)
                        .with_variants(#info_variants)
                        .with_attrs(#attrs)
                        .with_version(#version);
                &INFO
            }

            fn to_value(&self) -> ::euc_reflect::Value {
                #to_value
            }

            #access
        }

        #[allow(deprecated)]
        impl #from_impl_generics ::euc_reflect::FromReflect for #ident #ty_generics #from_where_clause {
            #[allow(unused_variables)]
            fn from_value(
                value: &::euc_reflect::Value,
            ) -> ::core::result::Result<Self, ::euc_reflect::ReflectError> {
                #from_value
            }
        }

        #[allow(deprecated)]
        impl #impl_generics ::euc_reflect::__derive::TypePath for #ident #ty_generics #where_clause {
            const PATH: &'static str = #path;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    fn keys(attrs: &[AttrArg]) -> Vec<(&str, Option<&str>)> {
        attrs
            .iter()
            .map(|a| (a.key.as_str(), a.value.as_deref()))
            .collect()
    }

    #[test]
    fn type_attrs_keep_source_order_across_reflect_and_replicated() {
        let attrs: Vec<Attribute> = vec![
            parse_quote!(#[reflect(attr(a))]),
            parse_quote!(#[replicated(channel = snapshot)]),
            parse_quote!(#[reflect(attr(b = "x"))]),
        ];
        let out = type_attrs(&attrs, "Health", "Health").unwrap().attrs;
        assert_eq!(
            keys(&out),
            vec![
                ("a", None),
                ("replicated", None),
                ("replicated.channel", Some("snapshot")),
                ("b", Some("x")),
            ]
        );
    }

    #[test]
    fn reflect_attr_keys_cannot_take_a_foreign_namespace() {
        for (ns, attr) in [
            ("replicated", parse_quote!(#[reflect(attr(replicated))])),
            ("net", parse_quote!(#[reflect(attr(net = "x"))])),
        ] {
            let attr: Attribute = attr;
            let message = type_attrs(&[attr], "Health", "Health")
                .err()
                .expect("reserved key accepted")
                .to_string();
            assert_eq!(
                message,
                format!("`{ns}` is reserved for `#[{ns}]`; reflect `attr` keys cannot use it")
            );
        }
    }

    #[test]
    fn a_type_takes_one_version_starting_at_one() {
        let none: Attribute = parse_quote!(#[reflect(attr(a))]);
        assert_eq!(type_attrs(&[none], "Health", "Health").unwrap().version, 1);
        let three: Attribute = parse_quote!(#[reflect(version = 3)]);
        assert_eq!(type_attrs(&[three], "Health", "Health").unwrap().version, 3);
        for (attr, expected) in [
            (
                parse_quote!(#[reflect(version = 0)]),
                "`Health` has `version = 0`; versions start at 1",
            ),
            (
                parse_quote!(#[reflect(version = 2, version = 3)]),
                "`Health` has `version` twice; a type has one version",
            ),
        ] {
            let attr: Attribute = attr;
            let message = type_attrs(&[attr], "Health", "Health")
                .err()
                .expect("bad version accepted")
                .to_string();
            assert_eq!(message, expected);
        }
        let big: Attribute = parse_quote!(#[reflect(version = 70000)]);
        assert!(type_attrs(&[big], "Health", "Health").is_err());
    }

    #[test]
    fn path_pins_say_which_rule_failed() {
        for (input, expected) in [
            (
                parse_quote! { #[reflect(path = "Health")] struct Health; },
                "needs two or more `::`-separated segments",
            ),
            (
                parse_quote! { #[reflect(path = "my_game::Hp")] struct Health; },
                "must end in the type's name `Health`, not `Hp`",
            ),
            (
                parse_quote! { #[reflect(path = "my_game::::Health")] struct Health; },
                "has an empty segment at position 2",
            ),
            (
                parse_quote! { #[reflect(path = "my-game::Health")] struct Health; },
                "has segment `my-game`, which is not an ASCII Rust identifier",
            ),
            (
                parse_quote! { #[reflect(path = "r#a::Health")] struct Health; },
                "has segment `r#a`, which is not an ASCII Rust identifier",
            ),
            (
                parse_quote! { #[reflect(path = "a::Health", path = "b::Health")] struct Health; },
                "`Health` has `path` twice",
            ),
            (
                parse_quote! { struct Health { #[reflect(path = "a::Health")] x: u32 } },
                "`path` goes on the type, not on field `x`",
            ),
            (
                parse_quote! { enum E { #[reflect(path = "a::E")] A } },
                "`path` goes on the type, not on variant `A`",
            ),
        ] {
            let input: DeriveInput = input;
            let message = expand(input).expect_err("bad pin accepted").to_string();
            assert!(message.contains(expected), "{message:?} lacks {expected:?}");
        }
        // A raw ident pins its unraw name.
        let input: DeriveInput = parse_quote! { #[reflect(path = "a::r#loop")] struct r#loop; };
        assert!(expand(input).is_err());
        let input: DeriveInput = parse_quote! { #[reflect(path = "a::loop")] struct r#loop; };
        assert!(expand(input).is_ok());
    }

    #[test]
    fn a_hint_number_too_large_for_an_f64_is_an_error() {
        // `f64` parsing gives infinity for these; `f64_suffixed` panicked on it.
        for input in [
            parse_quote! { struct S { #[reflect(hint(range(max = 1e400)))] speed: f32 } },
            parse_quote! { struct S { #[reflect(hint(range(min = -1e400, max = 0)))] speed: f32 } },
            parse_quote! { struct S { #[reflect(hint(step = 1e309))] speed: f32 } },
            parse_quote! {
                struct S {
                    #[reflect(hint(range(max = 1000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000)))]
                    speed: f32
                }
            },
        ] {
            let input: DeriveInput = input;
            let message = expand(input)
                .expect_err("an infinite hint accepted")
                .to_string();
            assert!(message.contains("field `speed`"), "{message:?}");
        }
    }

    #[test]
    fn an_enum_carries_its_replicated_attrs() {
        let input: DeriveInput = parse_quote! {
            #[replicated(channel = event)]
            enum Stance {
                Idle,
                Moving { #[net(bits = 4)] speed: u8 },
            }
        };
        let out = expand(input).unwrap().to_string();
        for key in [
            "\"replicated\"",
            "\"replicated.channel\"",
            "\"event\"",
            "\"net.bits\"",
        ] {
            assert!(out.contains(key), "{key} missing from {out}");
        }
    }
}
