//! `#[mer_test]`, the test attribute of `mer_verify_harness`. Use it through that crate.
//!
//! ```ignore
//! use mer_verify_harness::mer_test;
//!
//! #[mer_test(tags = ["storage"], invariant = "ECS-INV-3", deterministic, timeout_ms = 2000)]
//! fn entity_generation_never_reused() { /* ... */ }
//! ```
//!
//! becomes a `#[test]` whose body runs through `mer_verify_harness::run_test` (or
//! `run_deterministic` when `deterministic` is set) with those options. Every option is
//! optional. The body keeps its own tokens, so failures point at the test's own lines.
//!
//! A test returns what a `#[test]` may return. A `deterministic` test instead returns a summary
//! of its result (a hash, a list of values) that is `PartialEq + Debug`; it runs twice, the two
//! summaries must be equal, and it fails by panicking.
//!
//! It is written on `proc_macro` alone, without a parser crate, so any crate can take the
//! harness as a dev-dependency without building one.

#![forbid(unsafe_code)]

use proc_macro::{Delimiter, Group, Literal, Span, TokenStream, TokenTree};

#[derive(Default)]
struct Options {
    tags: Vec<String>,
    invariant: Option<String>,
    deterministic: bool,
    timeout_ms: Option<u64>,
}

type Error = (Span, String);

/// Marks a test of the verification harness. See the crate docs.
#[proc_macro_attribute]
pub fn mer_test(attr: TokenStream, item: TokenStream) -> TokenStream {
    match options(attr).and_then(|options| expand(&options, item)) {
        Ok(tokens) => tokens,
        Err((span, message)) => compile_error(span, &message),
    }
}

const OPTIONS: &str =
    "expected tags = [\"..\"], invariant = \"..\", deterministic or timeout_ms = N";

fn is_punct(token: &TokenTree, c: char) -> bool {
    matches!(token, TokenTree::Punct(p) if p.as_char() == c)
}

fn options(attr: TokenStream) -> Result<Options, Error> {
    let mut options = Options::default();
    let tokens: Vec<TokenTree> = attr.into_iter().collect();
    for part in tokens.split(|token| is_punct(token, ',')) {
        let Some(first) = part.first() else {
            continue;
        };
        let TokenTree::Ident(name) = first else {
            return Err((first.span(), OPTIONS.into()));
        };
        let key = name.to_string();
        let value = match &part[1..] {
            [] => None,
            [eq, rest @ ..] if is_punct(eq, '=') && !rest.is_empty() => Some(rest),
            [other, ..] => return Err((other.span(), format!("expected `=` after `{key}`"))),
        };
        match (key.as_str(), value) {
            ("deterministic", None) => options.deterministic = true,
            ("tags", Some([TokenTree::Group(group)]))
                if group.delimiter() == Delimiter::Bracket =>
            {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                for tag in inner.split(|token| is_punct(token, ',')) {
                    match tag {
                        [] => {}
                        [TokenTree::Literal(literal)] => options.tags.push(string(literal)?),
                        [other, ..] => {
                            return Err((other.span(), "a tag is a string literal".into()))
                        }
                    }
                }
            }
            ("invariant", Some([TokenTree::Literal(literal)])) => {
                options.invariant = Some(string(literal)?)
            }
            ("timeout_ms", Some([TokenTree::Literal(literal)])) => {
                let text = literal.to_string().replace('_', "");
                let digits = text.trim_end_matches("u64").trim_end_matches("u32");
                let ms = digits
                    .parse::<u64>()
                    .map_err(|_| (literal.span(), "timeout_ms is a whole number".to_string()))?;
                options.timeout_ms = Some(ms);
            }
            _ => return Err((name.span(), format!("unknown option `{key}`; {OPTIONS}"))),
        }
    }
    Ok(options)
}

/// The text of a plain `"..."` literal. Escapes and raw strings are refused.
fn string(literal: &Literal) -> Result<String, Error> {
    let text = literal.to_string();
    match text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    {
        Some(inner) if !inner.contains('\\') && !inner.contains('"') => Ok(inner.to_string()),
        _ => Err((
            literal.span(),
            "expected a plain string literal without escapes".into(),
        )),
    }
}

fn expand(options: &Options, item: TokenStream) -> Result<TokenStream, Error> {
    let tokens: Vec<TokenTree> = item.into_iter().collect();
    // Outer attributes: `#` and a bracket group, kept on the generated test.
    let mut start = 0;
    while let (Some(hash), Some(TokenTree::Group(group))) =
        (tokens.get(start), tokens.get(start + 1))
    {
        if !is_punct(hash, '#') || group.delimiter() != Delimiter::Bracket {
            break;
        }
        start += 2;
    }
    let (attrs, rest) = tokens.split_at(start);
    let fn_at = rest
        .iter()
        .position(|token| matches!(token, TokenTree::Ident(ident) if ident.to_string() == "fn"))
        .ok_or_else(|| {
            (
                Span::call_site(),
                "#[mer_test] goes on a function".to_string(),
            )
        })?;
    let visibility = &rest[..fn_at];
    for token in visibility {
        if let TokenTree::Ident(ident) = token {
            let word = ident.to_string();
            if matches!(word.as_str(), "async" | "unsafe" | "const" | "extern") {
                return Err((
                    ident.span(),
                    format!("#[mer_test] does not take `{word}` functions"),
                ));
            }
        }
    }
    let name = match rest.get(fn_at + 1) {
        Some(TokenTree::Ident(name)) => name.clone(),
        _ => return Err((Span::call_site(), "expected the test's name".into())),
    };
    match rest.get(fn_at + 2) {
        Some(TokenTree::Group(args))
            if args.delimiter() == Delimiter::Parenthesis && args.stream().is_empty() => {}
        Some(other) => {
            return Err((
                other.span(),
                "a #[mer_test] takes no arguments or generics".into(),
            ))
        }
        None => return Err((name.span(), "expected `()`".into())),
    }
    let Some(TokenTree::Group(body)) = rest.last() else {
        return Err((name.span(), "expected the test's body".into()));
    };
    if body.delimiter() != Delimiter::Brace || rest.len() < fn_at + 4 {
        return Err((body.span(), "expected the test's body".into()));
    }
    // `-> T` and any where clause, between the arguments and the body.
    let tail = &rest[fn_at + 3..rest.len() - 1];
    let header = |out: &mut Vec<TokenTree>, returns: bool| {
        out.push(rest[fn_at].clone());
        out.push(TokenTree::Ident(name.clone()));
        out.push(rest[fn_at + 2].clone());
        if returns {
            out.extend(tail.iter().cloned());
        }
    };

    let mut inner: Vec<TokenTree> = Vec::new();
    header(&mut inner, true);
    inner.push(TokenTree::Group(body.clone()));
    let runner = if options.deterministic {
        "run_deterministic"
    } else {
        "run_test"
    };
    let tags: Vec<String> = options
        .tags
        .iter()
        .map(|tag| Literal::string(tag).to_string())
        .collect();
    let invariant = match &options.invariant {
        Some(id) => format!("::core::option::Option::Some({})", Literal::string(id)),
        None => "::core::option::Option::None".into(),
    };
    let timeout = match options.timeout_ms {
        Some(ms) => format!("::core::option::Option::Some({ms}u64)"),
        None => "::core::option::Option::None".into(),
    };
    let meta = format!(
        "&::mer_verify_harness::TestMeta {{ \
             name: ::core::concat!(::core::module_path!(), \"::\", {name}), \
             tags: &[{tags}], invariant: {invariant}, deterministic: {deterministic}, \
             timeout_ms: {timeout} }}, ",
        name = Literal::string(&name.to_string()),
        tags = tags.join(", "),
        deterministic = options.deterministic,
    );
    let mut args = parse(&meta)?;
    args.push(TokenTree::Ident(name.clone()));
    inner.extend(parse(&format!("::mer_verify_harness::{runner}"))?);
    inner.push(TokenTree::Group(Group::new(
        Delimiter::Parenthesis,
        args.into_iter().collect(),
    )));
    if options.deterministic {
        inner.extend(parse(";")?);
    }

    let mut out: Vec<TokenTree> = Vec::new();
    out.extend(parse("#[test]")?);
    out.extend(attrs.iter().cloned());
    out.extend(visibility.iter().cloned());
    // A deterministic body returns a summary to compare, which a test cannot return.
    header(&mut out, !options.deterministic);
    out.push(TokenTree::Group(Group::new(
        Delimiter::Brace,
        inner.into_iter().collect(),
    )));
    Ok(out.into_iter().collect())
}

fn parse(text: &str) -> Result<Vec<TokenTree>, Error> {
    text.parse::<TokenStream>()
        .map(|stream| stream.into_iter().collect())
        .map_err(|err| (Span::call_site(), err.to_string()))
}

fn compile_error(span: Span, message: &str) -> TokenStream {
    let text = format!("::core::compile_error!({});", Literal::string(message));
    let stream: TokenStream = text.parse().unwrap_or_default();
    stream
        .into_iter()
        .map(|mut token| {
            token.set_span(span);
            token
        })
        .collect()
}
