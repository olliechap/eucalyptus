//! The canonical ABI for the types a host function can take and return: how a reflected type is
//! flattened into core WASM values, laid out in guest memory, and moved between the two and a
//! [`Value`]. The mapping from Rust types is bindgen's (`euc_script_bindgen/src/wit.rs`), so what
//! a guest was built against is what the host reads. `euc_script_engine_api`'s `wasm_abi` test
//! holds both to `wit-parser`.
//!
//! This file is the guest-memory boundary: `guest_range` is the only place a guest's pointer
//! becomes a range of its memory.

use std::ops::Range;

use euc_ecs::Entity;
use euc_reflect::{TypeInfo, TypeKind, Value};
use wasmi::Val;

use crate::WasmFault;

/// The most flat values a function may take (the canonical ABI's limit for passing them as core
/// parameters).
pub const MAX_FLAT_PARAMS: usize = 16;

/// A core WASM value type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatType {
    I32,
    I64,
    F32,
    F64,
}

impl FlatType {
    pub(crate) fn val_type(self) -> wasmi::ValType {
        match self {
            FlatType::I32 => wasmi::ValType::I32,
            FlatType::I64 => wasmi::ValType::I64,
            FlatType::F32 => wasmi::ValType::F32,
            FlatType::F64 => wasmi::ValType::F64,
        }
    }
}

/// A function's core signature, with the return pointer last when its result is written to
/// memory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatSignature {
    pub params: Vec<FlatType>,
    pub results: Vec<FlatType>,
}

/// A primitive the ABI carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    Bool,
    S8,
    S16,
    S32,
    S64,
    U8,
    U16,
    U32,
    F32,
    F64,
    /// The ECS `Entity`: a `u64` of its bits.
    Entity,
}

/// A type as the ABI sees it.
#[derive(Clone, Debug, PartialEq)]
pub enum AbiType {
    Primitive(Primitive),
    /// A struct (a WIT `record`), or a tuple struct (an alias or a `tuple`), which have one
    /// layout.
    Record {
        name: String,
        fields: Vec<(String, AbiType)>,
    },
    /// An enum whose variants hold nothing.
    Enum {
        name: String,
        variants: Vec<String>,
    },
    Option(Box<AbiType>),
}

/// Why an argument is not a value of its type.
pub(crate) enum Bad {
    /// The guest broke the ABI (a case an enum does not have): it traps.
    Abi(String),
    /// A well-formed value the function cannot take (an entity's bits that no entity has): the
    /// function cannot be called.
    Argument(String),
}

pub(crate) fn align_up(at: usize, align: usize) -> usize {
    at.next_multiple_of(align)
}

/// NaN has many bit patterns and the one an operation gives depends on the machine, so one is
/// chosen: the canonical quiet NaN.
fn canonical_f32(v: f32) -> f32 {
    if v.is_nan() {
        f32::from_bits(0x7fc0_0000)
    } else {
        v
    }
}

/// As [`canonical_f32`].
pub(crate) fn canonical_f64(v: f64) -> f64 {
    if v.is_nan() {
        f64::from_bits(0x7ff8_0000_0000_0000)
    } else {
        v
    }
}

/// The range of guest memory `len` bytes at `ptr` name, checked for alignment, overflow and the
/// memory's size now. Every host access to guest memory goes through here, and callers check
/// again after anything that runs guest code, which can change the size.
pub(crate) fn guest_range(
    ptr: u32,
    len: usize,
    align: usize,
    memory_len: usize,
    what: &'static str,
) -> Result<Range<usize>, WasmFault> {
    let bad = WasmFault::GuestMemory { what };
    let start = ptr as usize;
    if !start.is_multiple_of(align) {
        return Err(bad);
    }
    match start.checked_add(len) {
        Some(end) if end <= memory_len => Ok(start..end),
        _ => Err(bad),
    }
}

impl AbiType {
    /// The ABI's view of a reflected type, or why no guest can be given one.
    pub fn of(info: &'static TypeInfo) -> Result<AbiType, String> {
        Self::resolve(info, &mut Vec::new())
    }

    fn resolve(info: &'static TypeInfo, inside: &mut Vec<&'static str>) -> Result<AbiType, String> {
        let path = info.path;
        match info.kind {
            TypeKind::Primitive => Ok(AbiType::Primitive(match path {
                "bool" => Primitive::Bool,
                "i8" => Primitive::S8,
                "i16" => Primitive::S16,
                "i32" => Primitive::S32,
                "i64" => Primitive::S64,
                "u8" => Primitive::U8,
                "u16" => Primitive::U16,
                "u32" => Primitive::U32,
                "f32" => Primitive::F32,
                "f64" => Primitive::F64,
                "Entity" => Primitive::Entity,
                "String" => return Err("text crosses only as an error (SCRIPT-34)".into()),
                _ => return Err(format!("`{path}` cannot cross to a guest")),
            })),
            TypeKind::List => Err("a list cannot cross to a guest yet (SCRIPT-34)".into()),
            TypeKind::Map | TypeKind::Opaque => {
                Err(format!("`{path}` has no form a guest can be given"))
            }
            TypeKind::Option => {
                let element = info
                    .element_type()
                    .ok_or_else(|| format!("`{path}` does not say what it holds"))?;
                Ok(AbiType::Option(Box::new(Self::resolve(element, inside)?)))
            }
            TypeKind::Struct | TypeKind::TupleStruct => {
                if inside.contains(&path) {
                    return Err(format!("`{path}` holds itself"));
                }
                if info.fields.is_empty() {
                    return Err(format!("`{path}` has no fields"));
                }
                inside.push(path);
                let mut fields = Vec::with_capacity(info.fields.len());
                for field in info.fields {
                    let ty = field.field_type().ok_or_else(|| {
                        format!("field `{}` of `{path}` does not say its type", field.name)
                    })?;
                    let ty = Self::resolve(ty, inside)
                        .map_err(|why| format!("field `{}` of `{path}`: {why}", field.name))?;
                    fields.push((field.name.to_string(), ty));
                }
                inside.pop();
                Ok(AbiType::Record {
                    name: info.name.to_string(),
                    fields,
                })
            }
            TypeKind::Enum => {
                if info.variants.is_empty() {
                    return Err(format!("`{path}` has no variants"));
                }
                if let Some(variant) = info.variants.iter().find(|v| !v.fields.is_empty()) {
                    return Err(format!(
                        "variant `{}` of `{path}` holds data, which cannot cross to a guest yet",
                        variant.name
                    ));
                }
                Ok(AbiType::Enum {
                    name: info.name.to_string(),
                    variants: info.variants.iter().map(|v| v.name.to_string()).collect(),
                })
            }
        }
    }

    /// Its alignment in guest memory.
    pub fn align(&self) -> usize {
        match self {
            AbiType::Primitive(p) => p.size(),
            AbiType::Record { fields, .. } => {
                fields.iter().map(|(_, ty)| ty.align()).max().unwrap_or(1)
            }
            AbiType::Enum { variants, .. } => discriminant_size(variants.len()),
            AbiType::Option(inner) => inner.align(),
        }
    }

    /// Its size in guest memory, padding at the end included.
    pub fn size(&self) -> usize {
        match self {
            AbiType::Primitive(p) => p.size(),
            AbiType::Record { fields, .. } => {
                let end = fields
                    .iter()
                    .fold(0, |at, (_, ty)| align_up(at, ty.align()) + ty.size());
                align_up(end, self.align())
            }
            AbiType::Enum { variants, .. } => discriminant_size(variants.len()),
            AbiType::Option(inner) => align_up(inner.align() + inner.size(), self.align()),
        }
    }

    /// Where each part starts: a record's fields, or an option's payload.
    pub fn offsets(&self) -> Vec<usize> {
        match self {
            AbiType::Primitive(_) | AbiType::Enum { .. } => Vec::new(),
            AbiType::Record { fields, .. } => {
                let mut at = 0;
                fields
                    .iter()
                    .map(|(_, ty)| {
                        let start = align_up(at, ty.align());
                        at = start + ty.size();
                        start
                    })
                    .collect()
            }
            AbiType::Option(inner) => vec![inner.align()],
        }
    }

    /// The core values it is passed as.
    pub fn flat(&self) -> Vec<FlatType> {
        let mut out = Vec::new();
        self.push_flat(&mut out);
        out
    }

    fn push_flat(&self, out: &mut Vec<FlatType>) {
        match self {
            AbiType::Primitive(p) => out.push(p.flat()),
            AbiType::Record { fields, .. } => fields.iter().for_each(|(_, ty)| ty.push_flat(out)),
            AbiType::Enum { .. } => out.push(FlatType::I32),
            AbiType::Option(inner) => {
                out.push(FlatType::I32);
                inner.push_flat(out);
            }
        }
    }

    /// Reads one value from the core values a guest passed, taking exactly its own.
    pub(crate) fn lift<'v>(&self, vals: &mut impl Iterator<Item = &'v Val>) -> Result<Value, Bad> {
        match self {
            AbiType::Primitive(p) => p.lift(next(vals)?),
            AbiType::Record { name, fields } => {
                let mut out = Vec::with_capacity(fields.len());
                for (field, ty) in fields {
                    out.push((field.clone(), ty.lift(vals)?));
                }
                Ok(Value::Struct {
                    name: name.clone(),
                    fields: out,
                })
            }
            AbiType::Enum { name, variants } => {
                let case = next_u32(vals)?;
                let variant = variants
                    .get(case as usize)
                    .ok_or_else(|| Bad::Abi(format!("{case} is no case of `{name}`")))?;
                Ok(unit_case(variant))
            }
            AbiType::Option(inner) => match next_u32(vals)? {
                0 => {
                    // The payload's values are still passed, and mean nothing.
                    for _ in inner.flat() {
                        next(vals)?;
                    }
                    Ok(unit_case("None"))
                }
                1 => Ok(Value::Enum {
                    variant: "Some".into(),
                    payload: Box::new(inner.lift(vals)?),
                }),
                case => Err(Bad::Abi(format!("{case} is no case of an option"))),
            },
        }
    }

    /// A value whose type is one core value, as that value.
    pub(crate) fn lower(&self, value: &Value) -> Result<Val, String> {
        match (self, value) {
            (AbiType::Primitive(p), _) => p.lower(value),
            (AbiType::Record { fields, .. }, Value::Struct { fields: values, .. }) => {
                match (fields.as_slice(), values.as_slice()) {
                    ([(_, ty)], [(_, value)]) => ty.lower(value),
                    _ => Err(format!("{} is not one value", self.describe())),
                }
            }
            (AbiType::Enum { .. }, _) => Ok(Val::I32(self.case(value)? as i32)),
            _ => Err(self.mismatch(value)),
        }
    }

    /// Writes a value's bytes into `out`, which is this type's size, all zero.
    pub(crate) fn store(&self, value: &Value, out: &mut [u8]) -> Result<(), String> {
        match (self, value) {
            (AbiType::Primitive(p), _) => p.store(value, out),
            (AbiType::Record { fields, .. }, Value::Struct { fields: values, .. })
                if fields.len() == values.len() =>
            {
                let parts = fields.iter().zip(values).zip(self.offsets());
                for (((_, ty), (_, value)), at) in parts {
                    ty.store(value, part(out, at, ty.size())?)?;
                }
                Ok(())
            }
            (AbiType::Enum { variants, .. }, _) => {
                let size = discriminant_size(variants.len());
                let case = (self.case(value)? as u32).to_le_bytes();
                part(out, 0, size)?.copy_from_slice(&case[..size]);
                Ok(())
            }
            (AbiType::Option(inner), Value::Enum { variant, payload }) => match variant.as_str() {
                "None" => Ok(()),
                "Some" => {
                    part(out, 0, 1)?[0] = 1;
                    inner.store(payload, part(out, inner.align(), inner.size())?)
                }
                _ => Err(self.mismatch(value)),
            },
            _ => Err(self.mismatch(value)),
        }
    }

    /// Which of an enum's variants `value` is.
    fn case(&self, value: &Value) -> Result<usize, String> {
        match (self, value) {
            (AbiType::Enum { variants, .. }, Value::Enum { variant, .. }) => variants
                .iter()
                .position(|name| name == variant)
                .ok_or_else(|| self.mismatch(value)),
            _ => Err(self.mismatch(value)),
        }
    }

    fn describe(&self) -> String {
        match self {
            AbiType::Primitive(p) => format!("{p:?}"),
            AbiType::Record { name, .. } | AbiType::Enum { name, .. } => format!("`{name}`"),
            AbiType::Option(inner) => format!("option of {}", inner.describe()),
        }
    }

    fn mismatch(&self, value: &Value) -> String {
        format!("returned {}, not {}", value.kind_name(), self.describe())
    }
}

impl Primitive {
    /// Its size, which is also its alignment.
    fn size(self) -> usize {
        match self {
            Primitive::Bool | Primitive::S8 | Primitive::U8 => 1,
            Primitive::S16 | Primitive::U16 => 2,
            Primitive::S32 | Primitive::U32 | Primitive::F32 => 4,
            Primitive::S64 | Primitive::F64 | Primitive::Entity => 8,
        }
    }

    fn flat(self) -> FlatType {
        match self {
            Primitive::F32 => FlatType::F32,
            Primitive::F64 => FlatType::F64,
            Primitive::S64 | Primitive::Entity => FlatType::I64,
            _ => FlatType::I32,
        }
    }

    /// The canonical ABI's lifting: a small integer is its low bits, a bool any non-zero.
    fn lift(self, val: &Val) -> Result<Value, Bad> {
        Ok(match (self, val) {
            (Primitive::Bool, Val::I32(v)) => Value::Bool(*v != 0),
            (Primitive::S8, Val::I32(v)) => Value::I32(i32::from(*v as i8)),
            (Primitive::S16, Val::I32(v)) => Value::I32(i32::from(*v as i16)),
            (Primitive::S32, Val::I32(v)) => Value::I32(*v),
            (Primitive::U8, Val::I32(v)) => Value::I64(i64::from(*v as u8)),
            (Primitive::U16, Val::I32(v)) => Value::I64(i64::from(*v as u16)),
            (Primitive::U32, Val::I32(v)) => Value::I64(i64::from(*v as u32)),
            (Primitive::S64, Val::I64(v)) => Value::I64(*v),
            (Primitive::F32, Val::F32(v)) => Value::F32(canonical_f32(v.to_float())),
            (Primitive::F64, Val::F64(v)) => Value::F64(canonical_f64(v.to_float())),
            (Primitive::Entity, Val::I64(v)) => match Entity::from_bits(*v as u64) {
                Some(entity) => Value::Str(entity.agent_id()),
                None => return Err(Bad::Argument(format!("{v} is no entity's bits"))),
            },
            _ => return Err(wrong_values()),
        })
    }

    /// The bits a returned value is written as: its low [`Primitive::size`] bytes.
    fn bits(self, value: &Value) -> Result<u64, String> {
        let wrong = || format!("returned {}, not {self:?}", value.kind_name());
        let whole = |min: i64, max: i64| {
            let v = match value {
                Value::I32(v) => i64::from(*v),
                Value::I64(v) => *v,
                _ => return Err(wrong()),
            };
            if (min..=max).contains(&v) {
                Ok(v as u64)
            } else {
                Err(format!("returned {v}, which does not fit {self:?}"))
            }
        };
        match self {
            Primitive::Bool => match value {
                Value::Bool(v) => Ok(u64::from(*v)),
                _ => Err(wrong()),
            },
            Primitive::S8 => whole(i8::MIN.into(), i8::MAX.into()),
            Primitive::S16 => whole(i16::MIN.into(), i16::MAX.into()),
            Primitive::S32 => whole(i32::MIN.into(), i32::MAX.into()),
            Primitive::S64 => whole(i64::MIN, i64::MAX),
            Primitive::U8 => whole(0, u8::MAX.into()),
            Primitive::U16 => whole(0, u16::MAX.into()),
            Primitive::U32 => whole(0, u32::MAX.into()),
            Primitive::F32 => match value {
                Value::F32(v) => Ok(u64::from(canonical_f32(*v).to_bits())),
                _ => Err(wrong()),
            },
            Primitive::F64 => match value {
                Value::F64(v) => Ok(canonical_f64(*v).to_bits()),
                _ => Err(wrong()),
            },
            Primitive::Entity => match value {
                Value::Str(id) => Entity::from_agent_id(id)
                    .map(Entity::to_bits)
                    .ok_or_else(wrong),
                _ => Err(wrong()),
            },
        }
    }

    /// A small signed integer is sign-extended to its core value, an unsigned one zero-extended:
    /// both are the low 32 bits of the value.
    fn lower(self, value: &Value) -> Result<Val, String> {
        let bits = self.bits(value)?;
        Ok(match self.flat() {
            FlatType::I32 => Val::I32(bits as i32),
            FlatType::I64 => Val::I64(bits as i64),
            FlatType::F32 => Val::F32(wasmi::F32::from_bits(bits as u32)),
            FlatType::F64 => Val::F64(wasmi::F64::from_bits(bits)),
        })
    }

    fn store(self, value: &Value, out: &mut [u8]) -> Result<(), String> {
        let bits = self.bits(value)?.to_le_bytes();
        part(out, 0, self.size())?.copy_from_slice(&bits[..self.size()]);
        Ok(())
    }
}

/// An enum's discriminant is the smallest unsigned integer that counts its cases.
fn discriminant_size(cases: usize) -> usize {
    match cases {
        0..=0x100 => 1,
        0x101..=0x1_0000 => 2,
        _ => 4,
    }
}

fn unit_case(variant: &str) -> Value {
    Value::Enum {
        variant: variant.to_string(),
        payload: Box::new(Value::Unit),
    }
}

/// `out[at..at + len]`; an error, not a panic, if the layout and the buffer ever disagree.
fn part(out: &mut [u8], at: usize, len: usize) -> Result<&mut [u8], String> {
    out.get_mut(at..at + len)
        .ok_or_else(|| "the result's buffer is too small".to_string())
}

/// The interpreter checked the call against the import's type, so this is a host bug.
fn wrong_values() -> Bad {
    Bad::Abi("the call's values do not match its signature".into())
}

fn next<'v>(vals: &mut impl Iterator<Item = &'v Val>) -> Result<&'v Val, Bad> {
    vals.next().ok_or_else(wrong_values)
}

fn next_u32<'v>(vals: &mut impl Iterator<Item = &'v Val>) -> Result<u32, Bad> {
    match next(vals)? {
        Val::I32(v) => Ok(*v as u32),
        _ => Err(wrong_values()),
    }
}

/// How a function's result crosses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReturnShape {
    /// The value a success returns.
    pub ok: Option<AbiType>,
    /// The function returns `result<ok, string>`.
    pub fallible: bool,
    /// The result is written where the guest's last parameter points: size and alignment.
    pub area: Option<(usize, usize)>,
}

impl ReturnShape {
    pub(crate) fn new(ok: Option<AbiType>, fallible: bool) -> Self {
        let (ok_size, ok_align, ok_flat) = ok
            .as_ref()
            .map_or((0, 1, 0), |ty| (ty.size(), ty.align(), ty.flat().len()));
        let area = if fallible {
            // The error is text: a pointer and a length.
            let align = ok_align.max(4);
            Some((align_up(align + ok_size.max(8), align), align))
        } else {
            (ok_flat > 1).then_some((ok_size, ok_align))
        };
        Self { ok, fallible, area }
    }

    /// Where a `result`'s payload starts.
    pub(crate) fn payload_at(&self) -> usize {
        self.area.map_or(0, |(_, align)| align)
    }

    pub(crate) fn signature(&self, params: &[(String, AbiType)]) -> FlatSignature {
        let mut flat = Vec::new();
        params.iter().for_each(|(_, ty)| ty.push_flat(&mut flat));
        let results = if self.area.is_some() {
            flat.push(FlatType::I32);
            Vec::new()
        } else {
            self.ok.as_ref().map(AbiType::flat).unwrap_or_default()
        };
        FlatSignature {
            params: flat,
            results,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Transform, Vec3};
    use euc_reflect::Reflect;

    #[test]
    fn guest_ranges_are_checked() {
        let range = |ptr, len, align, size| guest_range(ptr, len, align, size, "test").ok();
        assert_eq!(range(8, 8, 8, 16), Some(8..16));
        assert_eq!(range(8, 8, 8, 15), None);
        assert_eq!(range(4, 8, 8, 64), None);
        assert_eq!(range(u32::MAX - 3, 8, 4, 65_536), None);
        assert_eq!(range(65_536, 0, 1, 65_536), Some(65_536..65_536));
        assert_eq!(range(65_537, 0, 1, 65_536), None);
    }

    #[test]
    fn layouts_follow_the_canonical_abi() {
        let vec3 = AbiType::of(Vec3::type_info()).unwrap();
        assert_eq!((vec3.size(), vec3.align()), (12, 4));
        assert_eq!(vec3.offsets(), [0, 4, 8]);
        let transform = AbiType::of(Transform::type_info()).unwrap();
        assert_eq!(transform.offsets(), [0, 12, 28]);
        let some = AbiType::of(<Option<f64>>::type_info()).unwrap();
        assert_eq!((some.size(), some.align()), (16, 8));
        let small = AbiType::of(<Option<u8>>::type_info()).unwrap();
        assert_eq!((small.size(), small.align()), (2, 1));
        // `result<u8, string>`: the text's pointer and length set the size.
        let shape = ReturnShape::new(Some(small), true);
        assert_eq!(shape.area, Some((12, 4)));
        assert_eq!(ReturnShape::new(None, false).area, None);
        assert_eq!(discriminant_size(256), 1);
        assert_eq!(discriminant_size(257), 2);
        assert_eq!(discriminant_size(65_537), 4);
    }

    #[test]
    fn small_integers_wrap_in_and_extend_out() {
        let lift = |p: Primitive, v: i32| p.lift(&Val::I32(v)).ok();
        assert_eq!(lift(Primitive::U8, 0x1ff), Some(Value::I64(255)));
        assert_eq!(lift(Primitive::S8, 0xff), Some(Value::I32(-1)));
        assert_eq!(lift(Primitive::U32, -1), Some(Value::I64(4_294_967_295)));
        assert_eq!(lift(Primitive::Bool, 2), Some(Value::Bool(true)));
        assert!(matches!(
            Primitive::S8.lower(&Value::I32(-1)),
            Ok(Val::I32(-1))
        ));
        assert!(Primitive::U8.lower(&Value::I64(256)).is_err());
    }

    #[test]
    fn a_none_still_takes_its_payloads_values() {
        let ty = AbiType::of(<Option<Vec3>>::type_info()).unwrap();
        let zero = Val::F32(wasmi::F32::from_bits(0));
        let vals = [Val::I32(0), zero.clone(), zero.clone(), zero, Val::I32(7)];
        let mut vals = vals.iter();
        assert_eq!(ty.lift(&mut vals).ok(), Some(unit_case("None")));
        assert!(matches!(vals.next(), Some(Val::I32(7))));
        let bad = [Val::I32(2)];
        assert!(matches!(ty.lift(&mut bad.iter()), Err(Bad::Abi(_))));
    }
}
