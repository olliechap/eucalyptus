//! `#[agent_tool]`. Use it through `euc_agent_surface`, which re-exports it.
//!
//! ```ignore
//! use euc_agent_surface::{agent_tool, CallContext, ToolError, ToolOutput};
//!
//! #[derive(euc_reflect::Reflect)]
//! struct ModulesArgs {
//!     /// Only this group, such as `core` or `rendering`.
//!     group: Option<String>,
//! }
//!
//! impl EngineSurface {
//!     /// Lists the engine modules from their specs.
//!     #[agent_tool(name = "engine_modules", title = "List engine modules", permission = CatalogueRead, version = 1)]
//!     fn engine_modules(&self, args: ModulesArgs) -> Result<Value, ToolError> { /* ... */ }
//! }
//! ```
//!
//! keeps the function and adds two beside it:
//!
//! - `engine_modules_tool() -> ToolDesc`: the name, the title (the name when there is none), the
//!   doc comment as the description, the permission, the version, the input schema from the
//!   argument type's reflection (`euc_agent_surface::input_schema`), and an example for each
//!   `example = "<JSON arguments>"` option, which may be given more than once.
//! - `engine_modules_call(&self, args: Args<'_>, ctx: &CallContext) -> Result<ToolOutput,
//!   ToolError>`: reads the call's JSON into the argument type and calls the function. An
//!   `AgentSurface::call` matches the tool name to it.
//!
//! The function takes `self` (any receiver) or none, then optionally `ctx: &CallContext`, then
//! the arguments, a type that derives `euc_reflect::Reflect`. It returns `Result<T, ToolError>`
//! for a `T` that converts into `ToolOutput`, such as `ToolOutput` or a JSON `Value`. A function
//! without `self` must be a free function, since the call names it without `Self::`.
//!
//! Mistakes are compile errors that name the problem: no doc comment, a missing, malformed or
//! unknown option, an unknown permission, a bad tool name, a version of 0, an `async`, `const`
//! or generic function, a wrong parameter list or return type, and an argument type that does
//! not implement `Reflect`.

#![forbid(unsafe_code)]

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Error, Expr, ExprLit, FnArg, ItemFn, Lit, Meta, Result, ReturnType, Token, Type};

/// The permissions of `euc_agent_surface::Permission`.
const PERMISSIONS: [&str; 9] = [
    "CatalogueRead",
    "AssetRead",
    "Capture",
    "SessionManage",
    "WorldRead",
    "WorldWrite",
    "TaskWrite",
    "AssetWrite",
    "EditorDrive",
];

/// Declares an agent tool. See the crate docs.
#[proc_macro_attribute]
pub fn agent_tool(
    attr: proc_macro::TokenStream,
    item: proc_macro::TokenStream,
) -> proc_macro::TokenStream {
    expand(attr.into(), item.into())
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

struct Options {
    name: String,
    title: Option<String>,
    permission: syn::Ident,
    version: u32,
    /// Example arguments as JSON text, in order.
    examples: Vec<String>,
}

fn string(expr: &Expr, key: &str) -> Result<String> {
    match expr {
        Expr::Lit(ExprLit {
            lit: Lit::Str(s), ..
        }) => Ok(s.value()),
        _ => Err(Error::new_spanned(
            expr,
            format!("`{key}` takes a string: {key} = \"...\""),
        )),
    }
}

/// Whether `name` is `<namespace>_<verb>`: lower-case ASCII letters, digits and `_`, starting
/// with a letter, with at least one `_` and no empty part.
fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.contains('_')
        && name.split('_').all(|part| !part.is_empty())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn options(attr: TokenStream) -> Result<Options> {
    let metas = Punctuated::<Meta, Token![,]>::parse_terminated.parse2(attr)?;
    let mut name = None;
    let mut title = None;
    let mut permission = None;
    let mut version = None;
    let mut examples = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for meta in &metas {
        let key = meta
            .path()
            .get_ident()
            .map(ToString::to_string)
            .unwrap_or_default();
        if seen.contains(&key) && key != "example" {
            return Err(Error::new_spanned(meta, format!("`{key}` is given twice")));
        }
        let Meta::NameValue(nv) = meta else {
            return Err(Error::new_spanned(
                meta,
                format!("`{key}` takes a value: {key} = ..."),
            ));
        };
        match key.as_str() {
            "name" => {
                let value = string(&nv.value, "name")?;
                if !valid_name(&value) {
                    return Err(Error::new_spanned(
                        &nv.value,
                        format!(
                            "tool name `{value}` must be `<namespace>_<verb>` in lower case, \
                             such as `asset_inspect`"
                        ),
                    ));
                }
                name = Some(value);
            }
            "title" => title = Some(string(&nv.value, "title")?),
            "example" => examples.push(string(&nv.value, "example")?),
            "permission" => {
                let ident = match &nv.value {
                    Expr::Path(path) => path.path.get_ident().cloned(),
                    _ => None,
                };
                let Some(ident) = ident.filter(|i| PERMISSIONS.contains(&i.to_string().as_str()))
                else {
                    return Err(Error::new_spanned(
                        &nv.value,
                        format!(
                            "unknown permission; expected one of {}",
                            PERMISSIONS.join(", ")
                        ),
                    ));
                };
                permission = Some(ident);
            }
            "version" => {
                let parsed = match &nv.value {
                    Expr::Lit(ExprLit {
                        lit: Lit::Int(n), ..
                    }) => n.base10_parse::<u32>().ok(),
                    _ => None,
                };
                match parsed {
                    Some(n) if n > 0 => version = Some(n),
                    _ => {
                        return Err(Error::new_spanned(
                            &nv.value,
                            "`version` takes a whole number from 1: version = 1",
                        ))
                    }
                }
            }
            _ => {
                return Err(Error::new_spanned(
                    meta.path(),
                    format!(
                        "unknown option `{key}`; #[agent_tool] takes name, title, permission, \
                         version and example"
                    ),
                ))
            }
        }
        seen.push(key);
    }
    let missing = |key: &str| Error::new(Span::call_site(), format!("#[agent_tool] needs `{key}`"));
    Ok(Options {
        name: name.ok_or_else(|| missing("name = \"<namespace>_<verb>\""))?,
        title,
        permission: permission.ok_or_else(|| missing("permission = <Permission>"))?,
        version: version.ok_or_else(|| missing("version = <n>"))?,
        examples,
    })
}

/// The `///` lines, trimmed and joined by spaces.
fn doc_text(item: &ItemFn) -> String {
    let lines: Vec<String> = item
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("doc"))
        .filter_map(|a| match &a.meta {
            Meta::NameValue(nv) => match &nv.value {
                Expr::Lit(ExprLit {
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

fn is_result(ty: &Type) -> bool {
    match ty {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "Result"),
        _ => false,
    }
}

fn expand(attr: TokenStream, item: TokenStream) -> Result<TokenStream> {
    let options = options(attr)?;
    let item: ItemFn = syn::parse2(item)?;
    let sig = &item.sig;
    let ident = &sig.ident;
    let doc = doc_text(&item);
    if doc.is_empty() {
        return Err(Error::new_spanned(
            ident,
            format!(
                "tool `{}` needs a doc comment: it is the tool's description for the model",
                options.name
            ),
        ));
    }
    if let Some(token) = &sig.asyncness {
        return Err(Error::new_spanned(token, "a tool cannot be `async`"));
    }
    if let Some(token) = &sig.constness {
        return Err(Error::new_spanned(token, "a tool cannot be `const`"));
    }
    if !sig.generics.params.is_empty() {
        return Err(Error::new_spanned(
            &sig.generics,
            "a tool cannot be generic: its schema comes from one argument type",
        ));
    }
    let mut inputs = sig.inputs.iter().peekable();
    let receiver = match inputs.peek() {
        Some(FnArg::Receiver(_)) => inputs.next().is_some(),
        _ => false,
    };
    let rest: Vec<&FnArg> = inputs.collect();
    let typed = |arg: &FnArg| match arg {
        FnArg::Typed(pat) => Some((*pat.ty).clone()),
        FnArg::Receiver(_) => None,
    };
    let (ctx, args_ty) = match rest.as_slice() {
        [args] => (false, typed(args)),
        [ctx, args] if matches!(typed(ctx), Some(Type::Reference(_))) => (true, typed(args)),
        _ => (false, None),
    };
    let Some(args_ty) = args_ty else {
        return Err(Error::new_spanned(
            &sig.inputs,
            "a tool takes `self` or not, then optionally `ctx: &CallContext`, then its arguments: \
             fn tool(&self, ctx: &CallContext, args: Args)",
        ));
    };
    match &sig.output {
        ReturnType::Type(_, ty) if is_result(ty) => {}
        output => {
            return Err(Error::new(
                if matches!(output, ReturnType::Default) {
                    ident.span()
                } else {
                    output.span()
                },
                "a tool returns Result<ToolOutput, ToolError> (or Result<Value, ToolError>)",
            ))
        }
    }

    let vis = &item.vis;
    let name = &options.name;
    let title = options.title.as_deref().unwrap_or(name);
    let permission = &options.permission;
    let version = options.version;
    let examples = options.examples.iter();
    let tool_fn = format_ident!("{}_tool", ident);
    let call_fn = format_ident!("{}_call", ident);
    let reflect = quote_spanned!(args_ty.span()=>
        <#args_ty as ::euc_agent_surface::__private::Reflect>::type_info()
    );
    let (self_param, target) = if receiver {
        let receiver = sig.inputs.first();
        (quote!(#receiver,), quote!(self.#ident))
    } else {
        (quote!(), quote!(#ident))
    };
    let pass_ctx = if ctx { quote!(ctx,) } else { quote!() };
    let tool_doc = format!("The `ToolDesc` of `{name}`, from `#[agent_tool]`.");
    let call_doc = format!("Runs `{name}` on a call's arguments, from `#[agent_tool]`.");
    Ok(quote! {
        #item

        #[doc = #tool_doc]
        #vis fn #tool_fn() -> ::euc_agent_surface::ToolDesc {
            ::euc_agent_surface::ToolDesc::new(
                #name,
                #title,
                #doc,
                ::euc_agent_surface::Permission::#permission,
            )
            .input(::euc_agent_surface::input_schema(#reflect))
            .version(#version)
            #(.example_json("Example", #examples))*
        }

        #[doc = #call_doc]
        #[allow(unused_variables)]
        #vis fn #call_fn(
            #self_param
            args: ::euc_agent_surface::Args<'_>,
            ctx: &::euc_agent_surface::CallContext,
        ) -> ::core::result::Result<::euc_agent_surface::ToolOutput, ::euc_agent_surface::ToolError> {
            let args: #args_ty = ::euc_agent_surface::args_from_json(args.0)?;
            #target(#pass_ctx args).map(::core::convert::Into::into)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The message of the error `#[agent_tool(attr)]` on `item` gives.
    fn error(attr: &str, item: &str) -> String {
        expand(attr.parse().unwrap(), item.parse().unwrap())
            .unwrap_err()
            .to_string()
    }

    const OK_ATTR: &str = r#"name = "demo_list", permission = CatalogueRead, version = 1"#;
    const OK_ITEM: &str =
        "/// Lists.\nfn demo_list(args: A) -> Result<Value, ToolError> { todo!() }";

    #[test]
    fn a_good_tool_expands() {
        let out = expand(OK_ATTR.parse().unwrap(), OK_ITEM.parse().unwrap())
            .unwrap()
            .to_string();
        assert!(out.contains("fn demo_list_tool"), "{out}");
        assert!(out.contains("fn demo_list_call"), "{out}");
        assert!(out.contains("\"Lists.\""), "{out}");
    }

    #[test]
    fn mistakes_name_the_problem() {
        let item = |sig: &str| format!("/// Lists.\n{sig} {{ todo!() }}");
        let cases: Vec<(String, String, &str)> = vec![
            (
                OK_ATTR.into(),
                "fn demo_list(args: A) -> Result<Value, ToolError> { todo!() }".into(),
                "needs a doc comment",
            ),
            (
                r#"permission = CatalogueRead, version = 1"#.into(),
                OK_ITEM.into(),
                "needs `name",
            ),
            (
                r#"name = "DemoList", permission = CatalogueRead, version = 1"#.into(),
                OK_ITEM.into(),
                "must be `<namespace>_<verb>`",
            ),
            (
                r#"name = "demo_list", permission = Everything, version = 1"#.into(),
                OK_ITEM.into(),
                "unknown permission; expected one of CatalogueRead",
            ),
            (
                r#"name = "demo_list", version = 1"#.into(),
                OK_ITEM.into(),
                "needs `permission",
            ),
            (
                r#"name = "demo_list", permission = CatalogueRead, version = 0"#.into(),
                OK_ITEM.into(),
                "whole number from 1",
            ),
            (
                format!("{OK_ATTR}, colour = \"red\""),
                OK_ITEM.into(),
                "unknown option `colour`",
            ),
            (
                format!("{OK_ATTR}, name = \"demo_other\""),
                OK_ITEM.into(),
                "`name` is given twice",
            ),
            (
                OK_ATTR.into(),
                item("async fn demo_list(args: A) -> Result<Value, ToolError>"),
                "cannot be `async`",
            ),
            (
                OK_ATTR.into(),
                item("fn demo_list<T>(args: T) -> Result<Value, ToolError>"),
                "cannot be generic",
            ),
            (
                OK_ATTR.into(),
                item("fn demo_list(&self) -> Result<Value, ToolError>"),
                "then its arguments",
            ),
            (
                OK_ATTR.into(),
                item("fn demo_list(args: A) -> Value"),
                "returns Result<ToolOutput, ToolError>",
            ),
        ];
        for (attr, item, expected) in cases {
            let message = error(&attr, &item);
            assert!(
                message.contains(expected),
                "{attr} / {item}: {message:?} lacks {expected:?}"
            );
        }
    }

    #[test]
    fn names() {
        for good in ["engine_modules", "asset_inspect", "ui2_press_key"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["engine", "Engine_x", "engine__x", "_x", "x_", "x-y", "1x_y"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
