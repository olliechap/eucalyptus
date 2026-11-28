//! `Reflect` for the core `euc_math` value types (REFL-19). Math has no dependencies, so its
//! impls live here, as the math and reflection specs both say.
//!
//! Each type is a [`TypeKind::Struct`] with named fields, described as `#[derive(Reflect)]`
//! would describe it, with its path pinned to `euc_math::<Name>` so it never follows a module
//! move inside `euc_math`. `WorldPos` reflects as `{ x, y, z }` in `f64`, not as a newtype around
//! `DVec3`: a position reads the same to agents and patches whatever its Rust layout.
//!
//! Every type overrides [`Reflect::to_value_in`]: written over a value that already has its
//! shape, only the numbers change, so a reused value (a call's argument or result slot) costs
//! no allocation.

use euc_math::{DVec3, Quat, Transform, Vec2, Vec3, Vec4, WorldPos};

use crate::{__derive, FieldInfo, FromReflect, Reflect, ReflectError, TypeInfo, TypeKind, Value};

/// Whether `fields` already holds the names in `names`, in order.
fn same_fields(fields: &[(String, Value)], names: &[&str]) -> bool {
    fields.len() == names.len()
        && fields
            .iter()
            .zip(names)
            .all(|((have, _), want)| have == want)
}

/// A field of a math struct's value, built with `FromReflect`; a missing one names the field.
fn field<T: FromReflect>(fields: &[(String, Value)], name: &str) -> Result<T, ReflectError> {
    let value = __derive::field(fields, name).ok_or_else(|| __derive::missing(name))?;
    T::from_value(value)
}

/// `Reflect` and `FromReflect` for a math struct whose reflected fields are its own named
/// fields, each of a reflected type.
macro_rules! reflect_math {
    ($ty:ident, $path:literal, { $($field:ident: $fty:ty),+ $(,)? }) => {
        impl Reflect for $ty {
            fn type_name(&self) -> &'static str {
                stringify!($ty)
            }

            fn type_info() -> &'static TypeInfo {
                static INFO: TypeInfo = TypeInfo::leaf(stringify!($ty), TypeKind::Struct)
                    .with_path($path)
                    .with_fields(&[$(
                        FieldInfo::new(stringify!($field), stringify!($fty))
                            .with_type_info(<$fty as Reflect>::type_info),
                    )+]);
                &INFO
            }

            fn to_value(&self) -> Value {
                Value::Struct {
                    name: stringify!($ty).into(),
                    fields: vec![$((stringify!($field).into(), self.$field.to_value())),+],
                }
            }

            fn to_value_in(&self, out: &mut Value) {
                if let Value::Struct { name, fields } = out {
                    if name == stringify!($ty) && same_fields(fields, &[$(stringify!($field)),+]) {
                        let mut slots = fields.iter_mut();
                        $(
                            if let Some((_, slot)) = slots.next() {
                                self.$field.to_value_in(slot);
                            }
                        )+
                        return;
                    }
                }
                *out = self.to_value();
            }

            fn reflect_field(&self, name: &str) -> Option<&dyn Reflect> {
                match name {
                    $(stringify!($field) => Some(&self.$field),)+
                    _ => None,
                }
            }

            fn reflect_field_mut(&mut self, name: &str) -> Option<&mut dyn Reflect> {
                match name {
                    $(stringify!($field) => Some(&mut self.$field),)+
                    _ => None,
                }
            }

            /// Builds the whole value first, so one that does not fit writes nothing; a math
            /// type has no skipped fields to keep.
            fn set_value(&mut self, value: &Value) -> Result<(), ReflectError> {
                *self = <Self as FromReflect>::from_value(value)?;
                Ok(())
            }
        }

        impl FromReflect for $ty {
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                let fields = __derive::struct_fields(value, stringify!($ty))?;
                Ok($ty { $($field: field(fields, stringify!($field))?),+ })
            }
        }
    };
}

reflect_math!(Vec2, "euc_math::Vec2", { x: f32, y: f32 });
reflect_math!(Vec3, "euc_math::Vec3", { x: f32, y: f32, z: f32 });
reflect_math!(Vec4, "euc_math::Vec4", { x: f32, y: f32, z: f32, w: f32 });
reflect_math!(Quat, "euc_math::Quat", { x: f32, y: f32, z: f32, w: f32 });
reflect_math!(DVec3, "euc_math::DVec3", { x: f64, y: f64, z: f64 });
reflect_math!(Transform, "euc_math::Transform", {
    translation: Vec3,
    rotation: Quat,
    scale: Vec3,
});

/// `WorldPos` is a newtype around `DVec3` in Rust and `{ x, y, z }` in `f64` when reflected.
impl Reflect for WorldPos {
    fn type_name(&self) -> &'static str {
        "WorldPos"
    }

    fn type_info() -> &'static TypeInfo {
        static INFO: TypeInfo = TypeInfo::leaf("WorldPos", TypeKind::Struct)
            .with_path("euc_math::WorldPos")
            .with_fields(&[
                FieldInfo::new("x", "f64").with_type_info(<f64 as Reflect>::type_info),
                FieldInfo::new("y", "f64").with_type_info(<f64 as Reflect>::type_info),
                FieldInfo::new("z", "f64").with_type_info(<f64 as Reflect>::type_info),
            ]);
        &INFO
    }

    fn to_value(&self) -> Value {
        Value::Struct {
            name: "WorldPos".into(),
            fields: vec![
                ("x".into(), Value::F64(self.0.x)),
                ("y".into(), Value::F64(self.0.y)),
                ("z".into(), Value::F64(self.0.z)),
            ],
        }
    }

    fn to_value_in(&self, out: &mut Value) {
        if let Value::Struct { name, fields } = out {
            if name == "WorldPos" && same_fields(fields, &["x", "y", "z"]) {
                for ((_, slot), v) in fields.iter_mut().zip([self.0.x, self.0.y, self.0.z]) {
                    *slot = Value::F64(v);
                }
                return;
            }
        }
        *out = self.to_value();
    }

    fn reflect_field(&self, name: &str) -> Option<&dyn Reflect> {
        match name {
            "x" => Some(&self.0.x),
            "y" => Some(&self.0.y),
            "z" => Some(&self.0.z),
            _ => None,
        }
    }

    fn reflect_field_mut(&mut self, name: &str) -> Option<&mut dyn Reflect> {
        match name {
            "x" => Some(&mut self.0.x),
            "y" => Some(&mut self.0.y),
            "z" => Some(&mut self.0.z),
            _ => None,
        }
    }

    fn set_value(&mut self, value: &Value) -> Result<(), ReflectError> {
        *self = <Self as FromReflect>::from_value(value)?;
        Ok(())
    }
}

impl FromReflect for WorldPos {
    fn from_value(value: &Value) -> Result<Self, ReflectError> {
        let fields = __derive::struct_fields(value, "WorldPos")?;
        Ok(WorldPos(DVec3::new(
            field(fields, "x")?,
            field(fields, "y")?,
            field(fields, "z")?,
        )))
    }
}
