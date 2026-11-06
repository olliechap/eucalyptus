//! Foreign attributes (REFL-04): `#[replicated(...)]` and `#[predicted(...)]` on a type, and
//! `#[net(...)]` and `#[predict(...)]` on a field, stored as opaque attrs for the modules that
//! own them (replication, transport and netcode; `predicted` and `predict` since NETC-12).
//! Reflection checks only their syntax and placement; it never knows which keys exist or what a
//! value means.
//!
//! A type's `#[replicated(k = v, ...)]` becomes `replicated` (a marker with no value) followed by
//! `replicated.<k>` for each argument, and `#[predicted(..)]` likewise; a field's
//! `#[net(k = v, ...)]` becomes `net.<k>`, and `#[predict(..)]` `predict.<k>`. Values
//! are canonical text in the attribute value grammar of the reflection spec:
//!
//! ```text
//! value   := string | number | bool | word | range
//! string  := a string literal, no suffix    -> its contents, without quotes
//! number  := ["-"] int | ["-"] float        -> base-10 digits, no underscores, no suffix
//!                                              (a Rust number suffix is allowed and dropped)
//! bool    := true | false
//! word    := identifier ("::" identifier)*  -> joined with "::", raw identifiers without `r#`
//! range   := [number] (".." | "..=") [number], at least one end, `..=` always with one,
//!            no spaces
//! ```
//!
//! `derive(Reflect)` declares `net` as a helper but not `replicated`: replication's
//! `derive(Replicated)` declares that one, so `#[replicated]` without it does not compile.
//! Netcode's `derive(PredictedComponent)` declares `predicted` and `predict` the same way.

use proc_macro2::Span;
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser};
use syn::{Attribute, Error, Lit, Result, Token};

/// Where an attribute was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place<'a> {
    /// The struct or enum itself, named.
    Type(&'a str),
    /// An enum variant, named.
    Variant(&'a str),
    /// A field, named (or its tuple index).
    Field(&'a str),
}

impl Place<'_> {
    fn describe(self) -> String {
        match self {
            Place::Type(name) => format!("type `{name}`"),
            Place::Variant(name) => format!("variant `{name}`"),
            Place::Field(name) => format!("field `{name}`"),
        }
    }
}

/// The foreign namespaces reflection stores, and where each may be written.
pub(crate) const NAMESPACES: &[(&str, &str)] = &[
    ("replicated", "a struct or enum"),
    ("predicted", "a struct or enum"),
    ("net", "a field"),
    ("predict", "a field"),
];

/// The type namespaces: a marker entry, at most once per type, and keys optional.
fn is_marker(ns: &str) -> bool {
    matches!(ns, "replicated" | "predicted")
}

/// The namespace `attr` belongs to, if it is a foreign one.
fn namespace(attr: &Attribute) -> Option<&'static str> {
    NAMESPACES
        .iter()
        .map(|(ns, _)| *ns)
        .find(|ns| attr.path().is_ident(ns))
}

fn allowed(ns: &str, place: Place) -> bool {
    matches!(
        (ns, place),
        ("replicated" | "predicted", Place::Type(_)) | ("net" | "predict", Place::Field(_))
    )
}

/// One stored entry: `(key, value)`.
pub(crate) type Entry = (String, Option<String>);

/// Reads the foreign attributes at one place in one pass, keeping state across them: at most
/// one `#[replicated]` and one `#[predicted]` per type, and a key at most once per namespace at a
/// type or field.
pub(crate) struct Reader<'a> {
    place: Place<'a>,
    keys: Vec<String>,
    markers_seen: Vec<&'static str>,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(place: Place<'a>) -> Self {
        Self {
            place,
            keys: Vec::new(),
            markers_seen: Vec::new(),
        }
    }

    /// The entries `attr` adds, `None` when it is not a foreign attribute, or an error spanned on
    /// what is wrong.
    pub(crate) fn read(&mut self, attr: &Attribute) -> Result<Option<Vec<Entry>>> {
        let Some(ns) = namespace(attr) else {
            return Ok(None);
        };
        if !allowed(ns, self.place) {
            let wants = NAMESPACES
                .iter()
                .find(|(n, _)| *n == ns)
                .map(|(_, w)| *w)
                .unwrap_or("");
            return Err(Error::new_spanned(
                attr,
                format!(
                    "`#[{ns}]` is not allowed on {}; it goes on {wants}",
                    self.place.describe()
                ),
            ));
        }
        let mut out = Vec::new();
        if is_marker(ns) {
            if self.markers_seen.contains(&ns) {
                return Err(Error::new_spanned(
                    attr,
                    format!(
                        "{} has more than one `#[{ns}]`; put every key in one",
                        self.place.describe()
                    ),
                ));
            }
            self.markers_seen.push(ns);
            out.push((ns.to_string(), None));
        }
        let args = match &attr.meta {
            syn::Meta::Path(_) if is_marker(ns) => Vec::new(),
            syn::Meta::List(list) => {
                let args =
                    (|input: ParseStream| parse_args(input, ns)).parse2(list.tokens.clone())?;
                if args.is_empty() && is_marker(ns) {
                    return Err(Error::new_spanned(
                        attr,
                        format!("`#[{ns}()]` is empty; write `#[{ns}]` for no keys"),
                    ));
                }
                if args.is_empty() {
                    return Err(Error::new_spanned(
                        attr,
                        format!(
                            "`#[{ns}()]` on {} is empty; give it a key",
                            self.place.describe()
                        ),
                    ));
                }
                args
            }
            _ => {
                return Err(Error::new_spanned(
                    attr,
                    format!("write `#[{ns}(key = value, ...)]`"),
                ))
            }
        };
        for (key, span, value) in args {
            let key_in_ns = format!("{ns}.{key}");
            if self.keys.contains(&key_in_ns) {
                return Err(Error::new(
                    span,
                    format!(
                        "`{ns}` key `{key}` appears twice on {}",
                        self.place.describe()
                    ),
                ));
            }
            self.keys.push(key_in_ns.clone());
            out.push((key_in_ns, value));
        }
        Ok(Some(out))
    }
}

/// The foreign entries of `attrs` at `place`, in source order. Other attributes are ignored.
#[cfg(test)]
pub(crate) fn read_all(attrs: &[Attribute], place: Place) -> Result<Vec<Entry>> {
    let mut reader = Reader::new(place);
    let mut out = Vec::new();
    for attr in attrs {
        if let Some(entries) = reader.read(attr)? {
            out.extend(entries);
        }
    }
    Ok(out)
}

/// Rejects every foreign attribute in `attrs`: used where none may go (enum variants).
pub(crate) fn reject_all(attrs: &[Attribute], place: Place) -> Result<()> {
    let mut reader = Reader::new(place);
    for attr in attrs {
        reader.read(attr)?;
    }
    Ok(())
}

/// `key`, `key = value`, ... with each key one plain word.
fn parse_args(input: ParseStream, ns: &str) -> Result<Vec<(String, Span, Option<String>)>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let path: syn::Path = input.call(syn::Path::parse_mod_style)?;
        let ident = match path.get_ident() {
            Some(ident) if !ident.to_string().starts_with("r#") => ident.clone(),
            _ => {
                return Err(Error::new_spanned(
                    &path,
                    format!("a `{ns}` key is one plain word, such as `bits`"),
                ))
            }
        };
        let key = ident.to_string();
        let value = if input.peek(Token![=]) {
            input.parse::<Token![=]>()?;
            Some(parse_value(input, ns, &key)?)
        } else if input.peek(syn::token::Paren) {
            return Err(Error::new(
                input.span(),
                format!("`{ns}` key `{key}` takes `{key} = value`, not a nested list"),
            ));
        } else {
            None
        };
        out.push((key, ident.span(), value));
        if input.is_empty() {
            break;
        }
        input.parse::<Token![,]>()?;
    }
    Ok(out)
}

fn grammar_error(span: Span, ns: &str, key: &str) -> Error {
    Error::new(
        span,
        format!(
            "`{ns}` value of `{key}` is not a literal, a name or a range such as `0..=200`; \
             see the attribute value grammar in the reflection spec"
        ),
    )
}

/// One value in the grammar, as canonical text. It must end at a `,` or the end of the list.
fn parse_value(input: ParseStream, ns: &str, key: &str) -> Result<String> {
    let start = input.span();
    let text = if input.peek(Token![..=]) || input.peek(Token![..]) {
        let op = parse_range_op(input)?;
        let end = parse_number(input, ns, key)?
            .ok_or_else(|| Error::new(start, format!("the range of `{key}` needs an end")))?;
        format!("{op}{end}")
    } else if input.peek(Lit) && !input.peek(syn::LitInt) && !input.peek(syn::LitFloat) {
        match input.parse::<Lit>()? {
            Lit::Str(s) if s.suffix().is_empty() => s.value(),
            Lit::Bool(b) => b.value.to_string(),
            _ => return Err(grammar_error(start, ns, key)),
        }
    } else if input.peek(Token![-]) || input.peek(syn::LitInt) || input.peek(syn::LitFloat) {
        let number = parse_number(input, ns, key)?.ok_or_else(|| grammar_error(start, ns, key))?;
        if input.peek(Token![..=]) || input.peek(Token![..]) {
            let op = parse_range_op(input)?;
            let end = match parse_number(input, ns, key)? {
                Some(end) => end,
                // `5..` is open above; `5..=` is not a range at all.
                None if op == ".." => String::new(),
                None => {
                    return Err(Error::new(
                        start,
                        format!("the range of `{key}` needs an end after `..=`"),
                    ))
                }
            };
            format!("{number}{op}{end}")
        } else {
            number
        }
    } else if input.peek(syn::Ident) && !input.peek(Token![_]) {
        let path: syn::Path = input.call(syn::Path::parse_mod_style)?;
        if path.leading_colon.is_some() {
            return Err(grammar_error(start, ns, key));
        }
        path.segments
            .iter()
            .map(|s| s.ident.unraw().to_string())
            .collect::<Vec<_>>()
            .join("::")
    } else {
        return Err(grammar_error(start, ns, key));
    };
    if !input.is_empty() && !input.peek(Token![,]) {
        return Err(grammar_error(input.span(), ns, key));
    }
    Ok(text)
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

/// The suffixes Rust gives number literals; the stored text drops them.
const NUMERIC_SUFFIXES: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32",
    "f64",
];

/// An optional number: `None` when the next token cannot start one.
fn parse_number(input: ParseStream, ns: &str, key: &str) -> Result<Option<String>> {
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
        return Err(grammar_error(start, ns, key));
    } else {
        return Ok(None);
    };
    if !suffix.is_empty() && !NUMERIC_SUFFIXES.contains(&suffix.as_str()) {
        return Err(Error::new(
            span,
            format!(
                "`{ns}` value of `{key}` has suffix `{suffix}`, which is not a Rust number type"
            ),
        ));
    }
    Ok(Some(if negative {
        format!("-{digits}")
    } else {
        digits
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    fn entries(list: &[(&str, Option<&str>)]) -> Vec<Entry> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
            .collect()
    }

    fn error(attrs: &[Attribute], place: Place) -> String {
        read_all(attrs, place).unwrap_err().to_string()
    }

    #[test]
    fn replicated_keys_follow_the_marker_in_source_order() {
        let attrs: Vec<Attribute> = vec![parse_quote!(
            #[replicated(channel = snapshot, condition = OwnerOnly, priority = 1.0, max_hz = 60,
                profile = "pawn")]
        )];
        assert_eq!(
            read_all(&attrs, Place::Type("Health")).unwrap(),
            entries(&[
                ("replicated", None),
                ("replicated.channel", Some("snapshot")),
                ("replicated.condition", Some("OwnerOnly")),
                ("replicated.priority", Some("1.0")),
                ("replicated.max_hz", Some("60")),
                ("replicated.profile", Some("pawn")),
            ])
        );
    }

    #[test]
    fn a_bare_replicated_is_only_the_marker() {
        let attrs: Vec<Attribute> = vec![parse_quote!(#[replicated]), parse_quote!(#[doc = "x"])];
        assert_eq!(
            read_all(&attrs, Place::Type("Ammo")).unwrap(),
            entries(&[("replicated", None)])
        );
    }

    #[test]
    fn replicated_twice_or_off_a_type_is_an_error_naming_where() {
        let twice: Vec<Attribute> = vec![
            parse_quote!(#[replicated(channel = snapshot)]),
            parse_quote!(#[replicated]),
        ];
        let message = error(&twice, Place::Type("Health"));
        assert!(message.contains("`#[replicated]`"), "{message}");
        assert!(message.contains("type `Health`"), "{message}");

        let one: Vec<Attribute> = vec![parse_quote!(#[replicated])];
        let message = error(&one, Place::Field("current"));
        assert!(message.contains("`#[replicated]`"), "{message}");
        assert!(message.contains("field `current`"), "{message}");
        let message = reject_all(&one, Place::Variant("Idle"))
            .unwrap_err()
            .to_string();
        assert!(message.contains("variant `Idle`"), "{message}");
    }

    /// Netcode's namespaces (NETC-12): `predicted` beside `replicated` on a type, each a marker
    /// once, and `predict` beside `net` on a field, keys checked per namespace.
    #[test]
    fn predicted_and_predict_are_stored_beside_replication() {
        let ty: Vec<Attribute> = vec![
            parse_quote!(#[replicated(condition = All)]),
            parse_quote!(#[predicted(pose)]),
        ];
        assert_eq!(
            read_all(&ty, Place::Type("Pawn")).unwrap(),
            entries(&[
                ("replicated", None),
                ("replicated.condition", Some("All")),
                ("predicted", None),
                ("predicted.pose", None),
            ])
        );
        let field: Vec<Attribute> = vec![
            parse_quote!(#[net(range = -1.0..=1.0, precision = 0.01)]),
            parse_quote!(#[predict(tolerance = 0.02f32)]),
        ];
        assert_eq!(
            read_all(&field, Place::Field("x")).unwrap(),
            entries(&[
                ("net.range", Some("-1.0..=1.0")),
                ("net.precision", Some("0.01")),
                ("predict.tolerance", Some("0.02")),
            ])
        );
        let twice: Vec<Attribute> = vec![parse_quote!(#[predicted]), parse_quote!(#[predicted])];
        assert!(error(&twice, Place::Type("Pawn")).contains("more than one `#[predicted]`"));
        let misplaced: Vec<Attribute> = vec![parse_quote!(#[predict(tolerance = 1.0)])];
        let message = error(&misplaced, Place::Type("Pawn"));
        assert!(message.contains("it goes on a field"), "{message}");
        let misplaced: Vec<Attribute> = vec![parse_quote!(#[predicted])];
        let message = error(&misplaced, Place::Field("x"));
        assert!(message.contains("it goes on a struct or enum"), "{message}");
        let empty: Vec<Attribute> = vec![parse_quote!(#[predict()])];
        assert!(error(&empty, Place::Field("x")).contains("is empty"));
    }

    #[test]
    fn net_is_only_for_fields() {
        let attrs: Vec<Attribute> = vec![parse_quote!(#[net(bits = 8)])];
        let message = error(&attrs, Place::Type("Health"));
        assert!(
            message.contains("`#[net]`") && message.contains("type `Health`"),
            "{message}"
        );
        let message = reject_all(&attrs, Place::Variant("Idle"))
            .unwrap_err()
            .to_string();
        assert!(message.contains("variant `Idle`"), "{message}");
        assert_eq!(
            read_all(&attrs, Place::Field("x")).unwrap(),
            entries(&[("net.bits", Some("8"))])
        );
    }

    #[test]
    fn values_are_canonical_text() {
        let attrs: Vec<Attribute> = vec![parse_quote!(
            #[net(a = 0 ..= 200, b = 200u16, c = 1_000, d = 0x10, e = -1.0f32..=1.0,
                f = ..=10, g = 5.., h = a::b, i = true, j = 1e3, k = -3, l = "x y", m,
                n = r#type, o = r#mod::r#fn, p = 7usize, q = 2.5f64)]
        )];
        assert_eq!(
            read_all(&attrs, Place::Field("x")).unwrap(),
            entries(&[
                ("net.a", Some("0..=200")),
                ("net.b", Some("200")),
                ("net.c", Some("1000")),
                ("net.d", Some("16")),
                ("net.e", Some("-1.0..=1.0")),
                ("net.f", Some("..=10")),
                ("net.g", Some("5..")),
                ("net.h", Some("a::b")),
                ("net.i", Some("true")),
                ("net.j", Some("1e3")),
                ("net.k", Some("-3")),
                ("net.l", Some("x y")),
                ("net.m", None),
                ("net.n", Some("type")),
                ("net.o", Some("mod::fn")),
                ("net.p", Some("7")),
                ("net.q", Some("2.5")),
            ])
        );
    }

    #[test]
    fn out_of_grammar_and_structural_errors() {
        let cases: Vec<(Attribute, &str)> = vec![
            (
                parse_quote!(#[net(range = foo(1))]),
                "attribute value grammar",
            ),
            (
                parse_quote!(#[net(range = 1 + 2)]),
                "attribute value grammar",
            ),
            (
                parse_quote!(#[net(range = b'x')]),
                "attribute value grammar",
            ),
            (
                parse_quote!(#[net(range = { 1 })]),
                "attribute value grammar",
            ),
            (parse_quote!(#[net(range = ..)]), "needs an end"),
            (
                parse_quote!(#[net(range = 5..=)]),
                "needs an end after `..=`",
            ),
            (
                parse_quote!(#[net(range = -5..=)]),
                "needs an end after `..=`",
            ),
            (parse_quote!(#[net(bits = 8u7)]), "suffix `u7`"),
            (parse_quote!(#[net(precision = 1.0px)]), "suffix `px`"),
            (parse_quote!(#[net(range = 0..=10abc)]), "suffix `abc`"),
            (
                parse_quote!(#[net(label = "x"y)]),
                "attribute value grammar",
            ),
            (parse_quote!(#[net(range(min = 0))]), "not a nested list"),
            (parse_quote!(#[net()]), "is empty"),
            (parse_quote!(#[net]), "write `#[net(key = value, ...)]`"),
            (parse_quote!(#[net(a::b = 1)]), "one plain word"),
            (parse_quote!(#[net(r#type = 1)]), "one plain word"),
            (parse_quote!(#[net(range = -x)]), "attribute value grammar"),
        ];
        for (attr, expected) in cases {
            let message = error(std::slice::from_ref(&attr), Place::Field("x"));
            assert!(
                message.contains(expected),
                "{}: {message}",
                quote::quote!(#attr)
            );
        }
        let duplicate: Vec<Attribute> = vec![
            parse_quote!(#[net(bits = 8)]),
            parse_quote!(#[net(bits = 9)]),
        ];
        let message = error(&duplicate, Place::Field("x"));
        assert!(
            message.contains("key `bits` appears twice on field `x`"),
            "{message}"
        );
        let empty: Vec<Attribute> = vec![parse_quote!(#[replicated()])];
        assert!(error(&empty, Place::Type("T")).contains("write `#[replicated]` for no keys"));
        let same_attr: Vec<Attribute> = vec![parse_quote!(#[net(bits = 8, bits = 8)])];
        assert!(error(&same_attr, Place::Field("x")).contains("appears twice"));
    }
}
