//! Graph host calls through reflected functions (SCRIPT-18): a `#[script_api(call)]` function
//! added to [`HostBindings`](crate::HostBindings) becomes a `host.call` item whose pins come from
//! its [`FnInfo`], and the interpreter runs it through [`FnInfo::call`] with the host's values
//! lent as [`ContextSlot`]s.
//!
//! Which reflected types a graph can carry is decided here, in [`reflected_pin_type`], and
//! checked when a function is added: a function a graph cannot call is refused then, never at
//! call time. Each parameter's conversion is chosen once, so a call does no lookups. The
//! arguments are written over values the interpreter keeps between calls, and the result into a
//! result slot it keeps too (REFL-19), so a call with number, vector, `Quat` or `Transform`
//! arguments and results allocates nothing once warm (SCRIPT-20).

use std::any::Any;

use euc_ecs::Entity;
use euc_math::{Quat, Transform, Vec2, Vec3, Vec4, WorldPos};
use euc_reflect::{
    CallError, CallFrame, ContextSlot, FnInfo, FromReflect, Pass, Receiver, Reflect, ReflectError,
    TypeInfo, TypeKind, Value as RValue,
};

use crate::api::{ApiItem, ApiItemKind, Stability};
use crate::graph::{PinType, Value};
use crate::ScriptError;

/// Lends the host's values to one reflected call: it calls `call` once with the slots it lends
/// (a world, resources, parts of the host's context). [`lend_self`] lends the context itself.
pub type LendContext<C> = fn(&mut C, &mut dyn FnMut(&mut [ContextSlot<'_>]));

/// The default [`LendContext`]: the host context `C` as the one slot, for reading and writing.
pub fn lend_self<C: Any>(ctx: &mut C, call: &mut dyn FnMut(&mut [ContextSlot<'_>])) {
    call(&mut [ContextSlot::new(ctx)]);
}

/// How one parameter or return crosses between a pin [`Value`] and a reflection value. Chosen
/// once from the type's [`TypeInfo`] when the function is added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Conv {
    Bool,
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    F32,
    F64,
    Vec2,
    Vec3,
    Vec4,
    Quat,
    Transform,
    Entity,
    OptionEntity,
}

/// Whether `info` is the reflected math type `T`, by its pinned path.
fn is<T: Reflect>(info: &TypeInfo) -> bool {
    info.path == T::type_info().path
}

impl Conv {
    /// The one map from reflected types to pin types.
    fn of(info: &TypeInfo) -> Option<Conv> {
        match info.kind {
            TypeKind::Primitive => Some(match info.path {
                "bool" => Conv::Bool,
                "i8" => Conv::I8,
                "i16" => Conv::I16,
                "i32" => Conv::I32,
                "i64" => Conv::I64,
                "u8" => Conv::U8,
                "u16" => Conv::U16,
                "u32" => Conv::U32,
                "f32" => Conv::F32,
                "f64" => Conv::F64,
                "Entity" => Conv::Entity,
                _ => return None,
            }),
            TypeKind::Struct if is::<Vec3>(info) => Some(Conv::Vec3),
            TypeKind::Struct if is::<Vec2>(info) => Some(Conv::Vec2),
            TypeKind::Struct if is::<Vec4>(info) => Some(Conv::Vec4),
            TypeKind::Struct if is::<Quat>(info) => Some(Conv::Quat),
            TypeKind::Struct if is::<Transform>(info) => Some(Conv::Transform),
            TypeKind::Option => match info.element_type() {
                Some(element) if Conv::of(element) == Some(Conv::Entity) => {
                    Some(Conv::OptionEntity)
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn pin_type(self) -> PinType {
        match self {
            Conv::Bool => PinType::Bool,
            Conv::I8 | Conv::I16 | Conv::I32 | Conv::I64 | Conv::U8 | Conv::U16 | Conv::U32 => {
                PinType::Int
            }
            Conv::F32 | Conv::F64 => PinType::Float,
            Conv::Vec2 => PinType::Vec2,
            Conv::Vec3 => PinType::Vec3,
            Conv::Vec4 => PinType::Vec4,
            Conv::Quat => PinType::Quat,
            Conv::Transform => PinType::Transform,
            Conv::Entity | Conv::OptionEntity => PinType::Entity,
        }
    }

    /// Writes the argument a pin value makes over `slot`. Only an `Entity` allocates (its id is
    /// text); a math value written over one of its type a slot already holds changes only its
    /// numbers.
    fn write_reflect(self, value: Value, slot: &mut RValue) -> Result<(), String> {
        let wrong = || {
            format!(
                "is a {}, not a {}",
                value.ty().name(),
                self.pin_type().name()
            )
        };
        let int = |name: &str, lo: i64, hi: i64| {
            let n = value.as_int().ok_or_else(wrong)?;
            if (lo..=hi).contains(&n) {
                Ok(n)
            } else {
                Err(format!("{n} does not fit a {name}"))
            }
        };
        *slot = match self {
            Conv::Vec2 => {
                value.as_vec2().ok_or_else(wrong)?.to_value_in(slot);
                return Ok(());
            }
            Conv::Vec3 => {
                value.as_vec3().ok_or_else(wrong)?.to_value_in(slot);
                return Ok(());
            }
            Conv::Vec4 => {
                value.as_vec4().ok_or_else(wrong)?.to_value_in(slot);
                return Ok(());
            }
            Conv::Quat => {
                value.as_quat().ok_or_else(wrong)?.to_value_in(slot);
                return Ok(());
            }
            Conv::Transform => {
                value.as_transform().ok_or_else(wrong)?.to_value_in(slot);
                return Ok(());
            }
            Conv::Bool => RValue::Bool(value.as_bool().ok_or_else(wrong)?),
            Conv::I64 => RValue::I64(value.as_int().ok_or_else(wrong)?),
            Conv::I8 => RValue::I32(int("i8", i8::MIN.into(), i8::MAX.into())? as i32),
            Conv::I16 => RValue::I32(int("i16", i16::MIN.into(), i16::MAX.into())? as i32),
            Conv::I32 => RValue::I32(int("i32", i32::MIN.into(), i32::MAX.into())? as i32),
            Conv::U8 => RValue::I64(int("u8", 0, u8::MAX.into())?),
            Conv::U16 => RValue::I64(int("u16", 0, u16::MAX.into())?),
            Conv::U32 => RValue::I64(int("u32", 0, u32::MAX.into())?),
            Conv::F32 => RValue::F32(value.as_float().ok_or_else(wrong)? as f32),
            Conv::F64 => RValue::F64(value.as_float().ok_or_else(wrong)?),
            Conv::Entity => match value.as_entity().ok_or_else(wrong)? {
                Some(entity) => RValue::Str(entity.agent_id()),
                None => return Err("is no entity, and the function needs one".into()),
            },
            Conv::OptionEntity => match value.as_entity().ok_or_else(wrong)? {
                Some(entity) => RValue::Enum {
                    variant: "Some".into(),
                    payload: Box::new(RValue::Str(entity.agent_id())),
                },
                None => RValue::Enum {
                    variant: "None".into(),
                    payload: Box::new(RValue::Unit),
                },
            },
        };
        Ok(())
    }

    /// The pin value a returned reflection value makes.
    fn to_pin(self, value: &RValue) -> Result<Value, String> {
        let wrong = || {
            format!(
                "returned {}, not a {}",
                value.kind_name(),
                self.pin_type().name()
            )
        };
        Ok(match (self, value) {
            (Conv::Bool, RValue::Bool(v)) => Value::Bool(*v),
            (
                Conv::I8 | Conv::I16 | Conv::I32 | Conv::I64 | Conv::U8 | Conv::U16 | Conv::U32,
                RValue::I32(v),
            ) => Value::Int(i64::from(*v)),
            (
                Conv::I8 | Conv::I16 | Conv::I32 | Conv::I64 | Conv::U8 | Conv::U16 | Conv::U32,
                RValue::I64(v),
            ) => Value::Int(*v),
            (Conv::F32 | Conv::F64, RValue::F32(v)) => Value::Float(f64::from(*v)),
            (Conv::F32 | Conv::F64, RValue::F64(v)) => Value::Float(*v),
            (Conv::Vec2, _) => Value::Vec2(math(value, wrong)?),
            (Conv::Vec3, _) => Value::Vec3(math(value, wrong)?),
            (Conv::Vec4, _) => Value::Vec4(math(value, wrong)?),
            (Conv::Quat, _) => Value::Quat(math(value, wrong)?),
            (Conv::Transform, _) => Value::Transform(math(value, wrong)?),
            (Conv::Entity, _) => Value::Entity(Some(
                Entity::from_value(value).map_err(|err| format!("{}: {err}", wrong()))?,
            )),
            (Conv::OptionEntity, _) => Value::Entity(
                Option::<Entity>::from_value(value).map_err(|err| format!("{}: {err}", wrong()))?,
            ),
            _ => return Err(wrong()),
        })
    }
}

/// A math value read from a reflection value, or the conversion's message.
fn math<T: FromReflect>(value: &RValue, wrong: impl Fn() -> String) -> Result<T, String> {
    T::from_value(value).map_err(|err| format!("{}: {err}", wrong()))
}

/// The pin type a reflected type is carried on in a graph; `None` for a type no graph can carry.
///
/// `bool` is `Bool`; `i32`, `i64`, `u8`, `u16` and `u32` are `Int` (an `Int` that does not fit
/// the parameter faults the call before it runs); `f32` and `f64` are `Float`; `Entity` and
/// `Option<Entity>` are `Entity`; `euc_math`'s `Vec2`, `Vec3`, `Vec4`, `Quat` and `Transform`
/// are the pins of those names. Text, lists, maps, other structs (`WorldPos`, which stays
/// host-side, and `DVec3` among them), enums and every other type are not carried.
pub fn reflected_pin_type(info: &TypeInfo) -> Option<PinType> {
    Conv::of(info).map(Conv::pin_type)
}

/// Why no pin carries `ty`, for a refusal.
fn no_pin(ty: &TypeInfo) -> String {
    if is::<WorldPos>(ty) {
        "a WorldPos, which stays host-side: a graph works in local f32, so take a Vec3 relative \
         to an origin the host chooses"
            .to_string()
    } else {
        format!(
            "a {}, which no pin carries",
            euc_reflect::signature_type(ty)
        )
    }
}

fn refuse(info: &FnInfo, why: String) -> ScriptError {
    ScriptError::Binding(format!("reflected function {}: {why}", info.path()))
}

fn stability(info: &FnInfo) -> Stability {
    match info.stability() {
        euc_reflect::Stability::Stable => Stability::Stable,
        euc_reflect::Stability::Experimental => Stability::Experimental,
        euc_reflect::Stability::Internal => Stability::Internal,
    }
}

/// A reflected function's catalogue item and the conversions its calls use.
pub(crate) struct Plan {
    pub item: ApiItem,
    pub params: Box<[Conv]>,
    pub ret: Option<Conv>,
}

/// Checks `info` against what a graph can call, and builds its item.
pub(crate) fn plan(info: &'static FnInfo) -> Result<Plan, ScriptError> {
    if !info.is_callable() {
        return Err(refuse(
            info,
            "is not marked `#[script_api(call)]`, so it cannot be called through values".into(),
        ));
    }
    if info.receiver != Receiver::None {
        return Err(refuse(
            info,
            "is a method with `self`, and a graph has no pin for a receiver".into(),
        ));
    }
    let mut params = Vec::with_capacity(info.params.len());
    let mut pins = Vec::with_capacity(info.params.len());
    for param in info.params {
        if param.pass == Pass::Mut {
            return Err(refuse(
                info,
                format!(
                    "parameter `{}` is `&mut`, and a graph has no pin that writes back",
                    param.name
                ),
            ));
        }
        if param.name == "in" {
            return Err(refuse(
                info,
                "parameter `in` would share its name with the exec pin".into(),
            ));
        }
        let ty = param.param_type();
        let conv = Conv::of(ty).ok_or_else(|| {
            refuse(
                info,
                format!("parameter `{}` is {}", param.name, no_pin(ty)),
            )
        })?;
        params.push(conv);
        pins.push((param.name.to_string(), conv.pin_type()));
    }
    let ret = match &info.ret {
        None => None,
        Some(ret) => {
            let ty = ret.param_type();
            Some(Conv::of(ty).ok_or_else(|| refuse(info, format!("returns {}", no_pin(ty))))?)
        }
    };
    let pure = info.attr("pure").is_some();
    if pure && ret.is_none() {
        return Err(refuse(
            info,
            "is marked `pure` and returns nothing, so no graph could read it".into(),
        ));
    }
    Ok(Plan {
        item: ApiItem {
            name: info.path(),
            kind: ApiItemKind::Function {
                params: pins,
                ret: ret.map(Conv::pin_type),
                pure,
            },
            stability: stability(info),
            docs: info.doc.to_string(),
        },
        params: params.into_boxed_slice(),
        ret,
    })
}

/// A reflected function bound for calls: its info, its conversions and the host's lender.
pub(crate) struct ReflectedFn<C> {
    pub info: &'static FnInfo,
    pub params: Box<[Conv]>,
    pub ret: Option<Conv>,
    pub lend: LendContext<C>,
}

impl<C> ReflectedFn<C> {
    /// Calls the function with `args` (in parameter order), writing the reflection arguments
    /// over `buf` and the result into `ret`, both of which the caller keeps between calls so
    /// their storage is reused. Every failure is an `Err` with a message; the conversions are
    /// checked before the function runs.
    pub(crate) fn call(
        &self,
        ctx: &mut C,
        args: &[Value],
        buf: &mut Vec<RValue>,
        ret: &mut RValue,
    ) -> Result<Option<Value>, String> {
        if args.len() != self.params.len() {
            return Err(format!(
                "was given {} arguments and takes {}",
                args.len(),
                self.params.len()
            ));
        }
        // Keep the values already there: writing over them reuses their storage.
        buf.resize(self.params.len(), RValue::Unit);
        for (index, ((conv, value), slot)) in
            self.params.iter().zip(args).zip(buf.iter_mut()).enumerate()
        {
            if let Err(message) = conv.write_reflect(*value, slot) {
                let name = self.info.params.get(index).map_or("?", |p| p.name);
                return Err(format!("argument `{name}` {message}"));
            }
        }
        let info = self.info;
        let mut outcome = None;
        (self.lend)(ctx, &mut |slots| {
            let mut frame = CallFrame::new(buf.as_mut_slice())
                .with_context(slots)
                .with_result(ret);
            outcome = Some(info.call(&mut frame));
        });
        match outcome {
            None => return Err("the host's context lender did not make the call".into()),
            Some(Ok(_)) => {}
            Some(Err(ReflectError::Call(CallError::Failed { message, .. }))) => {
                return Err(message);
            }
            Some(Err(ReflectError::Call(err))) => return Err(err.to_string()),
            Some(Err(err)) => return Err(err.to_string()),
        }
        match self.ret {
            None => Ok(None),
            Some(conv) => conv.to_pin(ret).map(Some),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VOX-10 (the #859 review's N1): `i8` and `i16` parameters are `Int` pins, checked to their
    /// range on the way in and widened on the way out.
    #[test]
    fn small_signed_integers_are_int_pins() {
        for (info, conv, lo, hi) in [
            (
                i8::type_info(),
                Conv::I8,
                i64::from(i8::MIN),
                i64::from(i8::MAX),
            ),
            (
                i16::type_info(),
                Conv::I16,
                i64::from(i16::MIN),
                i64::from(i16::MAX),
            ),
        ] {
            assert_eq!(Conv::of(info), Some(conv));
            assert_eq!(conv.pin_type(), PinType::Int);
            let mut slot = RValue::Bool(false);
            conv.write_reflect(Value::Int(lo), &mut slot).unwrap();
            assert_eq!(slot, RValue::I32(lo as i32));
            conv.write_reflect(Value::Int(hi), &mut slot).unwrap();
            assert_eq!(slot, RValue::I32(hi as i32));
            let err = conv
                .write_reflect(Value::Int(hi + 1), &mut slot)
                .unwrap_err();
            assert!(err.contains("does not fit"), "{err}");
            assert_eq!(conv.to_pin(&RValue::I32(lo as i32)), Ok(Value::Int(lo)));
        }
    }
}
