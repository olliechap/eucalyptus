//! `#[derive(Interpolated)]` (NETC-17): `Interpolated::interpolate`, `extrapolate` and `pose`,
//! field by field.
//!
//! Each field's rule comes from its type as written (the last path segment, so `Vec3` and
//! `euc_math::Vec3` are one), or from its `#[interpolate(..)]`:
//! - `f32`, `f64`, `Vec3`, `DVec3`, `WorldPos`: linear; `Quat`: shortest-arc slerp (both through
//!   `euc_netcode::Blend`);
//! - `bool`, the integer types and `char`: step (the earlier state's value until the later
//!   state's tick);
//! - any other type is refused unless the field says its rule, so an alias or a nested struct
//!   never steps silently;
//! - `#[interpolate(hermite = v)]`: cubic Hermite with the `f32` velocity field `v`, and run on by
//!   it past the newest state; `#[interpolate(angle)]`: `lerp_angle`; `#[interpolate(phase = N)]`:
//!   an integer phase on a ring of `N` steps, the short way round; `#[interpolate(linear)]` and
//!   `#[interpolate(step)]` force those rules.
//!
//! Past the newest state, Hermite fields run on by their velocity and every other field holds.
//! `#[interpolated(pose)]` on the type takes `pose()` from its `InterpolatedPose` impl; without
//! it the type carries no pose and is drawn through `Drawn<T>`. A field reflection skips
//! (`#[reflect(skip)]`) is not sent: it steps. An enum steps as a whole. The output depends only
//! on the input tokens.

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::{Data, DeriveInput, Error, Fields, Result};

use crate::{attr_args, is_skipped, Value};

const LINEAR: &[&str] = &["f32", "f64", "Vec3", "DVec3", "WorldPos", "Quat"];
const STEP: &[&str] = &[
    "bool", "char", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128",
    "isize",
];
const INTEGER: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

enum Rule {
    Linear,
    Step,
    Angle,
    Hermite(syn::Ident),
    Phase(u64),
}

/// The last path segment of a plain path type (`euc_math::Vec3` is `Vec3`), else `None`.
fn last_segment(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(p) if p.qself.is_none() => {
            let seg = p.path.segments.last()?;
            seg.arguments.is_none().then(|| seg.ident.to_string())
        }
        syn::Type::Group(g) => last_segment(&g.elem),
        syn::Type::Paren(p) => last_segment(&p.elem),
        _ => None,
    }
}

/// The type's `#[interpolated]`: whether it has `pose`.
fn type_attr(input: &DeriveInput) -> Result<bool> {
    let mut pose = false;
    let mut seen = false;
    for attr in input
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("interpolated"))
    {
        if seen {
            return Err(Error::new_spanned(
                attr,
                "more than one `#[interpolated]`; put every key in one",
            ));
        }
        seen = true;
        for arg in attr_args(attr)?.unwrap_or_default() {
            match (arg.key.as_str(), &arg.value) {
                ("pose", Value::Bare) => pose = true,
                ("pose", _) => {
                    return Err(Error::new(
                        arg.value_span,
                        "`pose` takes no value: write `#[interpolated(pose)]` and implement \
                         `InterpolatedPose`",
                    ))
                }
                (key, _) => {
                    return Err(Error::new(
                        arg.key_span,
                        format!("`interpolated` has no key `{key}`; its one key is `pose`"),
                    ))
                }
            }
        }
    }
    if let Some(attr) = input
        .attrs
        .iter()
        .find(|a| a.path().is_ident("interpolate"))
    {
        return Err(Error::new_spanned(
            attr,
            "`#[interpolate]` goes on a field; the type takes `#[interpolated]`",
        ));
    }
    Ok(pose)
}

/// The field's `#[interpolate(..)]` rule, if it has one.
fn field_attr(field: &syn::Field, name: &str) -> Result<Option<(Rule, Span)>> {
    let mut out: Option<(Rule, Span)> = None;
    for attr in field
        .attrs
        .iter()
        .filter(|a| a.path().is_ident("interpolate"))
    {
        let args = attr_args(attr)?.unwrap_or_default();
        if args.is_empty() {
            return Err(Error::new_spanned(
                attr,
                format!(
                    "`#[interpolate]` on field `{name}` needs a rule: `linear`, `step`, `angle`, \
                     `hermite = <velocity field>` or `phase = <steps>`"
                ),
            ));
        }
        for arg in args {
            if out.is_some() {
                return Err(Error::new(
                    arg.key_span,
                    format!("field `{name}` has more than one interpolation rule"),
                ));
            }
            let rule = match (arg.key.as_str(), &arg.value) {
                ("linear", Value::Bare) => Rule::Linear,
                ("step", Value::Bare) => Rule::Step,
                ("angle", Value::Bare) => Rule::Angle,
                ("phase", Value::Text(text)) => match text.parse::<u64>() {
                    Ok(n) if n >= 2 => Rule::Phase(n),
                    _ => {
                        return Err(Error::new(
                            arg.value_span,
                            format!(
                                "field `{name}`: `phase` takes the ring's step count, a whole \
                                 number of at least 2, such as `phase = 65536`"
                            ),
                        ))
                    }
                },
                ("hermite", _) => {
                    // The velocity field's name: the value is an identifier, which the shared
                    // parser does not keep, so read it from the attribute's tokens.
                    let ident = hermite_velocity(attr).ok_or_else(|| {
                        Error::new(
                            arg.value_span,
                            format!(
                                "field `{name}`: write `hermite = <velocity field>`, such as \
                                 `hermite = vx`"
                            ),
                        )
                    })?;
                    Rule::Hermite(ident)
                }
                (key @ ("linear" | "step" | "angle"), _) => {
                    return Err(Error::new(
                        arg.value_span,
                        format!("field `{name}`: `{key}` takes no value"),
                    ))
                }
                (key, _) => {
                    return Err(Error::new(
                        arg.key_span,
                        format!(
                            "field `{name}`: `interpolate` has no rule `{key}`; use `linear`, \
                             `step`, `angle`, `hermite = <velocity field>` or `phase = <steps>`"
                        ),
                    ))
                }
            };
            out = Some((rule, arg.key_span));
        }
    }
    Ok(out)
}

/// `v` in `#[interpolate(hermite = v)]`.
fn hermite_velocity(attr: &syn::Attribute) -> Option<syn::Ident> {
    let syn::Meta::List(list) = &attr.meta else {
        return None;
    };
    let parsed: syn::MetaNameValue = syn::parse2(list.tokens.clone()).ok()?;
    if !parsed.path.is_ident("hermite") {
        return None;
    }
    match parsed.value {
        syn::Expr::Path(p) if p.qself.is_none() => p.path.get_ident().cloned(),
        _ => None,
    }
}

struct Planned {
    member: syn::Member,
    rule: Rule,
}

fn plan(fields: &Fields) -> Result<Vec<Planned>> {
    let names: Vec<(String, Option<String>)> = fields
        .iter()
        .map(|f| {
            (
                f.ident
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
                last_segment(&f.ty),
            )
        })
        .collect();
    let mut out = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let (member, name) = match &field.ident {
            Some(ident) => (syn::Member::Named(ident.clone()), ident.to_string()),
            None => (syn::Member::Unnamed(index.into()), index.to_string()),
        };
        let ty = last_segment(&field.ty);
        let ty_is = |list: &[&str]| ty.as_deref().is_some_and(|t| list.contains(&t));
        let explicit = field_attr(field, &name)?;
        let rule = match explicit {
            Some((rule, span)) => {
                match &rule {
                    Rule::Angle if ty.as_deref() != Some("f32") => {
                        return Err(Error::new(
                            span,
                            format!("field `{name}`: `angle` blends an `f32` in radians"),
                        ))
                    }
                    Rule::Phase(_) if !ty_is(INTEGER) => {
                        return Err(Error::new(
                            span,
                            format!("field `{name}`: `phase` blends an integer"),
                        ))
                    }
                    Rule::Hermite(v) => {
                        if ty.as_deref() != Some("f32") {
                            return Err(Error::new(
                                span,
                                format!("field `{name}`: `hermite` blends an `f32` position"),
                            ));
                        }
                        let v_name = v.to_string();
                        match names.iter().find(|(n, _)| *n == v_name) {
                            Some((_, Some(t))) if t == "f32" => {}
                            Some(_) => {
                                return Err(Error::new_spanned(
                                    v,
                                    format!(
                                        "field `{name}`: its velocity field `{v_name}` is not an \
                                         `f32`"
                                    ),
                                ))
                            }
                            None => {
                                return Err(Error::new_spanned(
                                    v,
                                    format!(
                                        "field `{name}`: there is no velocity field `{v_name}`"
                                    ),
                                ))
                            }
                        }
                    }
                    _ => {}
                }
                rule
            }
            None if is_skipped(&field.attrs) => Rule::Step,
            None if ty_is(LINEAR) => Rule::Linear,
            None if ty_is(STEP) => Rule::Step,
            None => {
                let ty = &field.ty;
                return Err(Error::new_spanned(
                    field,
                    format!(
                        "field `{name}` is a `{}`, which `Interpolated` does not know how to \
                         blend; give it `#[interpolate(..)]`: `step` for a discrete value, \
                         `linear` for a type that implements `Blend`",
                        quote!(#ty).to_string().replace(' ', "")
                    ),
                ));
            }
        };
        out.push(Planned { member, rule });
    }
    Ok(out)
}

pub(crate) fn expand(input: &DeriveInput) -> Result<TokenStream> {
    let pose = type_attr(input)?;
    let n = quote!(::euc_netcode);
    let (interpolate, extrapolate) = match &input.data {
        Data::Struct(data) => {
            let planned = plan(&data.fields)?;
            let blend = planned.iter().map(|p| {
                let m = &p.member;
                let v = match &p.rule {
                    Rule::Linear => quote!(<_ as #n::Blend>::blend(&a.#m, &b.#m, t)),
                    Rule::Step => quote!(::core::clone::Clone::clone(&a.#m)),
                    Rule::Angle => quote!(#n::lerp_angle(a.#m, b.#m, t)),
                    Rule::Hermite(v) => quote!(#n::hermite(a.#m, a.#v, b.#m, b.#v, t, dt_s)),
                    Rule::Phase(wrap) => {
                        quote!(#n::lerp_phase(a.#m as u64, b.#m as u64, #wrap, t) as _)
                    }
                };
                quote!(#m: #v)
            });
            let run_on = planned.iter().map(|p| {
                let m = &p.member;
                let v = match &p.rule {
                    Rule::Hermite(v) => quote!(last.#m + last.#v * dt_s),
                    _ => quote!(::core::clone::Clone::clone(&last.#m)),
                };
                quote!(#m: #v)
            });
            (quote!(Self { #(#blend,)* }), quote!(Self { #(#run_on,)* }))
        }
        Data::Enum(data) => {
            for variant in &data.variants {
                for field in &variant.fields {
                    if let Some(attr) = field
                        .attrs
                        .iter()
                        .find(|a| a.path().is_ident("interpolate"))
                    {
                        return Err(Error::new_spanned(
                            attr,
                            "an enum steps as a whole and takes no `#[interpolate]`; put the \
                             blended fields in a struct",
                        ));
                    }
                }
            }
            (
                quote!(::core::clone::Clone::clone(a)),
                quote!(::core::clone::Clone::clone(last)),
            )
        }
        Data::Union(_) => {
            return Err(Error::new(
                Span::call_site(),
                "`Interpolated` derives on a struct or enum, not a union",
            ))
        }
    };
    let pose_fn = pose.then(|| {
        quote! {
            fn pose(
                &self,
            ) -> ::core::option::Option<(#n::__private::WorldPos, #n::__private::Quat)> {
                ::core::option::Option::Some(
                    <Self as #n::InterpolatedPose>::interpolated_pose(self),
                )
            }
        }
    });
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics #n::Interpolated for #ident #ty_generics #where_clause {
            #[allow(
                unused_variables,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_lossless,
                clippy::clone_on_copy
            )]
            fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self {
                #interpolate
            }
            #[allow(unused_variables, clippy::clone_on_copy)]
            fn extrapolate(last: &Self, dt_s: f32) -> Self {
                #extrapolate
            }
            #pose_fn
        }
    })
}
