//! The runtime side of `#[derive(NetCodec)]`: reads a type's `net.*` attrs from reflection with
//! the same key table the derive checks at compile time (`euc_transport_attrs`), so a data-defined
//! type gets the codecs a derived one would, and [`check_net_plan`] can show the two agree.

use std::fmt;

use euc_reflect::{FieldInfo, Reflect, TypeInfo, TypeKind};
pub use euc_transport_attrs::{FieldCodec, KeyError, NetPlan, ScalarKind};

use crate::NetCodec;

/// A `net` attribute problem found at run time, or a derived plan that disagrees with
/// reflection.
#[derive(Clone, Debug, PartialEq)]
pub enum CodecError {
    /// A field's keys are wrong: names `Type.field` and the key.
    Key {
        type_name: String,
        field: String,
        error: KeyError,
    },
    /// The derived plan and the plan read from `TypeInfo` differ.
    Mismatch { type_name: String, detail: String },
    /// The type's `NetCodec` is written by hand, so there is no plan to compare.
    NoPlan { type_name: String },
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key {
                type_name,
                field,
                error,
            } => write!(f, "`{type_name}.{field}`: `{}`: {error}", error.key()),
            Self::Mismatch { type_name, detail } => {
                write!(
                    f,
                    "`{type_name}`'s derived NetCodec disagrees with its TypeInfo: {detail}"
                )
            }
            Self::NoPlan { type_name } => {
                write!(f, "`{type_name}` has a hand-written NetCodec with no plan")
            }
        }
    }
}

impl std::error::Error for CodecError {}

/// The codec a reflected field's `net.*` attrs give. Other attrs (reflection's own one-word
/// keys, `replicated.*`) are ignored; a field without `net.*` attrs is [`FieldCodec::Inner`].
/// A [`CodecError::Key`] from here has an empty `type_name`, since a `FieldInfo` does not name
/// its type; [`net_plan`] fills it in.
pub fn net_field_codec(field: &FieldInfo) -> Result<FieldCodec, CodecError> {
    let keys = field
        .attrs
        .iter()
        .filter_map(|attr| Some((attr.key.strip_prefix("net.")?, attr.value)));
    euc_transport_attrs::field_codec(keys, field.type_name).map_err(|error| CodecError::Key {
        type_name: String::new(),
        field: field.name.to_string(),
        error,
    })
}

/// A type's plan read from reflection: the fields of a struct, or of each enum variant.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedNetPlan {
    pub is_enum: bool,
    pub variants: Vec<Vec<FieldCodec>>,
}

fn fields_plan(type_name: &str, fields: &[FieldInfo]) -> Result<Vec<FieldCodec>, CodecError> {
    fields
        .iter()
        .map(|field| {
            net_field_codec(field).map_err(|error| match error {
                CodecError::Key { field, error, .. } => CodecError::Key {
                    type_name: type_name.to_string(),
                    field,
                    error,
                },
                other => other,
            })
        })
        .collect()
}

/// The plan reflection describes for `info`.
pub fn net_plan(info: &TypeInfo) -> Result<OwnedNetPlan, CodecError> {
    let is_enum = info.kind == TypeKind::Enum;
    let variants = if is_enum {
        info.variants
            .iter()
            .map(|variant| fields_plan(info.name, variant.fields))
            .collect::<Result<_, _>>()?
    } else {
        vec![fields_plan(info.name, info.fields)?]
    };
    Ok(OwnedNetPlan { is_enum, variants })
}

/// Checks that `T`'s derived `NetCodec` uses the codecs its `TypeInfo` describes, field by
/// field in order (names may differ under `#[reflect(rename)]`; skipped fields are in neither).
pub fn check_net_plan<T: NetCodec + Reflect>() -> Result<(), CodecError> {
    let info = T::type_info();
    let type_name = info.name.to_string();
    let Some(derived) = T::NET_PLAN else {
        return Err(CodecError::NoPlan { type_name });
    };
    let reflected = net_plan(info)?;
    if derived.is_enum != reflected.is_enum || derived.variants.len() != reflected.variants.len() {
        return Err(CodecError::Mismatch {
            type_name,
            detail: format!(
                "{} shapes against {} in TypeInfo",
                derived.variants.len(),
                reflected.variants.len()
            ),
        });
    }
    for (index, (derived, reflected)) in
        derived.variants.iter().zip(&reflected.variants).enumerate()
    {
        if *derived != reflected.as_slice() {
            return Err(CodecError::Mismatch {
                type_name,
                detail: format!("shape {index}: derived {derived:?}, reflected {reflected:?}"),
            });
        }
    }
    Ok(())
}
