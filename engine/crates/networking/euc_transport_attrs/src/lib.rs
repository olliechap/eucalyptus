//! The `net` attribute key table: what each `#[net(..)]` key means, how its value text parses,
//! and the codec plan a field's keys resolve to. `#[derive(NetCodec)]` (in
//! `euc_transport_macros`) calls it at compile time and `euc_transport::net_field_codec` at run
//! time over `FieldInfo::attrs`, so the two cannot disagree. Use it through `euc_transport`.
//!
//! The keys:
//!
//! | Key | Value | On |
//! |---|---|---|
//! | `range` | `a..=b`, both ends, `a < b` | integers: sent as `v - a` in `bits_for(b - a)` bits; `f32`: with `precision` or `bits` |
//! | `bits` | `1..=` the type's width | unsigned integers; `f32` with `range` (up to 32) |
//! | `precision` | a number above 0 | `f32` with `range`: the smallest n with `(2^n - 1) * p >= b - a` |
//!
//! `delta` is reserved for replication's integer delta coding and refused. A keyed field's type
//! must be written as one of `u8 u16 u32 u64 i8 i16 i32 i64 f32`; any other spelling (an alias,
//! a path, `bool`, a nested type) cannot carry keys. Values are the reflection spec's canonical
//! text (REFL-04). Nothing here panics on any input.

#![forbid(unsafe_code)]

use std::fmt;

/// A primitive a keyed field may be written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarKind {
    U8,
    U16,
    U32,
    U64,
    I8,
    I16,
    I32,
    I64,
    F32,
}

/// The type spellings that may carry keys.
pub const KEYED_TYPES: &str = "u8, u16, u32, u64, i8, i16, i32, i64 or f32";

impl ScalarKind {
    /// The kind of a type written exactly as a bare primitive name, else `None`.
    pub fn from_type_name(name: &str) -> Option<Self> {
        Some(match name {
            "u8" => Self::U8,
            "u16" => Self::U16,
            "u32" => Self::U32,
            "u64" => Self::U64,
            "i8" => Self::I8,
            "i16" => Self::I16,
            "i32" => Self::I32,
            "i64" => Self::I64,
            "f32" => Self::F32,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::F32 => "f32",
        }
    }

    /// The type's width in bits.
    pub fn width(self) -> u32 {
        match self {
            Self::U8 | Self::I8 => 8,
            Self::U16 | Self::I16 => 16,
            Self::U32 | Self::I32 | Self::F32 => 32,
            Self::U64 | Self::I64 => 64,
        }
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64)
    }

    pub fn is_float(self) -> bool {
        self == Self::F32
    }

    /// The smallest and largest value of an integer kind.
    fn int_bounds(self) -> (i128, i128) {
        let width = self.width();
        if self.is_signed() {
            (-(1i128 << (width - 1)), (1i128 << (width - 1)) - 1)
        } else {
            (0, (1i128 << width) - 1)
        }
    }
}

/// How one field goes on the wire.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldCodec {
    /// No keys: the field type's own `NetCodec`.
    Inner,
    /// An integer in `min..=max`, sent as `v - min` in `bits` bits.
    IntRange { min: i128, max: i128, bits: u32 },
    /// An unsigned integer in `bits` bits.
    UintBits { bits: u32 },
    /// An `f32` clamped to `min..=max` and quantised to `bits` bits.
    FloatRange { min: f32, max: f32, bits: u32 },
}

impl FieldCodec {
    /// The most bits the field takes, or `None` for [`FieldCodec::Inner`] (the type's own).
    pub fn bits(&self) -> Option<u32> {
        match *self {
            Self::Inner => None,
            Self::IntRange { bits, .. }
            | Self::UintBits { bits }
            | Self::FloatRange { bits, .. } => Some(bits),
        }
    }
}

/// A type's codec plan: the sent fields of a struct in order (one entry in `variants`), or of
/// each enum variant in declaration order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetPlan {
    pub is_enum: bool,
    pub variants: &'static [&'static [FieldCodec]],
}

/// Bits needed to hold every integer in `0..=span`.
pub const fn bits_for(span: u128) -> u32 {
    128 - span.leading_zeros()
}

/// The fewest bits n with `(2^n - 1) * precision >= max - min`, using basic IEEE operations in
/// `f64` only, so the host and every target agree; `None` above 32 bits.
pub fn bits_for_precision(min: f32, max: f32, precision: f64) -> Option<u32> {
    let span = f64::from(max) - f64::from(min);
    let mut steps = 1.0f64;
    for bits in 1..=32 {
        if steps * precision >= span {
            return Some(bits);
        }
        steps = steps * 2.0 + 1.0;
    }
    None
}

/// What is wrong with a field's keys. Each names the key at fault.
#[derive(Clone, Debug, PartialEq)]
pub enum KeyError {
    UnknownKey(String),
    ReservedDelta,
    DuplicateKey(String),
    /// The key has no value or a value of the wrong kind.
    WrongValueKind {
        key: &'static str,
        expected: &'static str,
    },
    /// A number that does not parse or does not fit.
    BadNumber {
        key: &'static str,
        text: String,
    },
    /// A range that is not `a..=b` with both ends. `suggest` is the closed form of a half-open
    /// integer range.
    NotClosedRange {
        suggest: Option<String>,
    },
    RangeInverted,
    RangeSingleValue,
    RangeOutsideType {
        kind: ScalarKind,
    },
    FloatRangeOnInt,
    BitsOutOfWidth {
        bits: u128,
        max: u32,
    },
    BitsOnSigned,
    BitsWithRange,
    PrecisionOnInt,
    PrecisionWithoutRange,
    PrecisionWithBits,
    /// An `f32` needs `range` with `precision` or with `bits`.
    FloatNeedsRangeAndWidth,
    PrecisionNotPositive,
    FloatTooWide {
        bits: Option<u128>,
    },
    /// Keys on a field whose type is not written as a keyed primitive.
    NotAPrimitive {
        type_name: String,
    },
}

impl KeyError {
    /// The key at fault.
    pub fn key(&self) -> &str {
        match self {
            Self::UnknownKey(key) | Self::DuplicateKey(key) => key,
            Self::ReservedDelta => "delta",
            Self::WrongValueKind { key, .. } | Self::BadNumber { key, .. } => key,
            Self::NotClosedRange { .. }
            | Self::RangeInverted
            | Self::RangeSingleValue
            | Self::RangeOutsideType { .. }
            | Self::FloatRangeOnInt
            | Self::BitsWithRange
            | Self::FloatNeedsRangeAndWidth => "range",
            Self::BitsOutOfWidth { .. } | Self::BitsOnSigned => "bits",
            Self::FloatTooWide { bits: Some(_) } => "bits",
            Self::FloatTooWide { bits: None } => "precision",
            Self::PrecisionOnInt
            | Self::PrecisionWithoutRange
            | Self::PrecisionWithBits
            | Self::PrecisionNotPositive => "precision",
            Self::NotAPrimitive { .. } => "net",
        }
    }

    /// Whether the key's value (not the key itself) is what is wrong, for error spans.
    pub fn blames_value(&self) -> bool {
        matches!(
            self,
            Self::WrongValueKind { .. }
                | Self::BadNumber { .. }
                | Self::NotClosedRange { .. }
                | Self::RangeInverted
                | Self::RangeSingleValue
                | Self::RangeOutsideType { .. }
                | Self::FloatRangeOnInt
                | Self::BitsOutOfWidth { .. }
                | Self::PrecisionNotPositive
                | Self::FloatTooWide { .. }
        )
    }
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKey(key) => write!(
                f,
                "unknown `net` key `{key}`; the keys are `range`, `bits` and `precision`"
            ),
            Self::ReservedDelta => f.write_str(
                "`delta` is reserved for replication's integer delta coding (REPL-04) and has no \
                 meaning yet; every field already gets its own changed bit in `encode_delta`",
            ),
            Self::DuplicateKey(key) => write!(f, "`net` key `{key}` appears twice"),
            Self::WrongValueKind { key, expected } => {
                write!(f, "`{key}` takes {expected}")
            }
            Self::BadNumber { key, text } => {
                write!(f, "`{key}` value `{text}` is not a number that fits")
            }
            Self::NotClosedRange { suggest } => {
                f.write_str("`range` needs both ends and `..=`, such as `0..=199`")?;
                if let Some(suggest) = suggest {
                    write!(f, "; write `{suggest}`")?;
                }
                Ok(())
            }
            Self::RangeInverted => f.write_str("`range` starts above its end"),
            Self::RangeSingleValue => f.write_str(
                "`range` holds one value, so the field carries nothing; drop the field or \
                 `#[reflect(skip)]` it",
            ),
            Self::RangeOutsideType { kind } => {
                write!(f, "`range` goes outside what `{}` holds", kind.name())
            }
            Self::FloatRangeOnInt => f.write_str("an integer field's `range` needs integer ends"),
            Self::BitsOutOfWidth { bits, max } => {
                write!(f, "`bits = {bits}` is outside 1..={max} for this field")
            }
            Self::BitsOnSigned => {
                f.write_str("`bits` is for unsigned integers; give a signed field a `range`")
            }
            Self::BitsWithRange => f.write_str(
                "an integer field takes `range` or `bits`, not both; the range sets the width",
            ),
            Self::PrecisionOnInt => {
                f.write_str("`precision` is for `f32` fields; an integer is exact")
            }
            Self::PrecisionWithoutRange => f.write_str("`precision` needs a `range`"),
            Self::PrecisionWithBits => f.write_str("give an `f32` `precision` or `bits`, not both"),
            Self::FloatNeedsRangeAndWidth => {
                f.write_str("an `f32` field needs `range` with `precision` or with `bits`")
            }
            Self::PrecisionNotPositive => f.write_str("`precision` must be above 0"),
            Self::FloatTooWide { bits: Some(bits) } => {
                write!(f, "`bits = {bits}` is over 32, the most an `f32` takes")
            }
            Self::FloatTooWide { bits: None } => f.write_str(
                "this `range` and `precision` need more than 32 bits; widen the precision",
            ),
            Self::NotAPrimitive { type_name } => write!(
                f,
                "`#[net]` keys need the field's type written as {KEYED_TYPES}, not `{type_name}`"
            ),
        }
    }
}

impl std::error::Error for KeyError {}

/// A number in canonical text: an integer, or anything else that parses as a float.
#[derive(Clone, Debug, PartialEq)]
pub enum Number<'a> {
    Int(i128),
    Float(&'a str),
}

/// A field's keys, before its type is known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldSpec<'a> {
    pub range: Option<(Number<'a>, Number<'a>)>,
    pub bits: Option<u128>,
    pub precision: Option<Number<'a>>,
}

impl FieldSpec<'_> {
    pub fn is_empty(&self) -> bool {
        self.range.is_none() && self.bits.is_none() && self.precision.is_none()
    }
}

/// Parses an integer in canonical text: an optional `-` and base-10 digits.
fn parse_int(text: &str) -> Option<i128> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_number<'a>(key: &'static str, text: &'a str) -> Result<Number<'a>, KeyError> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        // Integer-shaped text must fit; it never falls back to a float.
        return parse_int(text)
            .map(Number::Int)
            .ok_or_else(|| KeyError::BadNumber {
                key,
                text: text.to_string(),
            });
    }
    let plausible = digits.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'));
    match text.parse::<f64>() {
        Ok(v) if plausible && v.is_finite() => Ok(Number::Float(text)),
        _ => Err(KeyError::BadNumber {
            key,
            text: text.to_string(),
        }),
    }
}

/// The error for a `net` value written as a string, bool or word: each key takes a number or a
/// range of numbers, written as one, so a codec has one spelling. The derive sees the tokens and
/// calls this; data-defined attrs carry only text, so the runtime parser never needs it.
pub fn token_kind_error(key: &str) -> KeyError {
    match key {
        "range" => KeyError::WrongValueKind {
            key: "range",
            expected: "a range such as `0..=200`",
        },
        "bits" => KeyError::WrongValueKind {
            key: "bits",
            expected: "a whole number such as `10`",
        },
        "precision" => KeyError::WrongValueKind {
            key: "precision",
            expected: "a number such as `0.01`",
        },
        "delta" => KeyError::ReservedDelta,
        other => KeyError::UnknownKey(other.to_string()),
    }
}

/// Reads one `key = value` (or bare `key`) into `spec`. `value` is REFL-04's canonical text.
pub fn parse_key<'a>(
    key: &str,
    value: Option<&'a str>,
    spec: &mut FieldSpec<'a>,
) -> Result<(), KeyError> {
    match key {
        "range" => {
            if spec.range.is_some() {
                return Err(KeyError::DuplicateKey(key.to_string()));
            }
            let text = value.ok_or(KeyError::WrongValueKind {
                key: "range",
                expected: "a range such as `0..=200`",
            })?;
            spec.range = Some(parse_range(text)?);
        }
        "bits" => {
            if spec.bits.is_some() {
                return Err(KeyError::DuplicateKey(key.to_string()));
            }
            let wrong = KeyError::WrongValueKind {
                key: "bits",
                expected: "a whole number such as `10`",
            };
            let text = value.ok_or(wrong.clone())?;
            match parse_number("bits", text).map_err(|_| wrong.clone())? {
                Number::Int(n) if n >= 0 => spec.bits = Some(n as u128),
                _ => return Err(wrong),
            }
        }
        "precision" => {
            if spec.precision.is_some() {
                return Err(KeyError::DuplicateKey(key.to_string()));
            }
            let text = value.ok_or(KeyError::WrongValueKind {
                key: "precision",
                expected: "a number such as `0.01`",
            })?;
            if text.contains("..") {
                return Err(KeyError::WrongValueKind {
                    key: "precision",
                    expected: "a number such as `0.01`",
                });
            }
            spec.precision = Some(parse_number("precision", text)?);
        }
        "delta" => return Err(KeyError::ReservedDelta),
        other => return Err(KeyError::UnknownKey(other.to_string())),
    }
    Ok(())
}

fn parse_range(text: &str) -> Result<(Number<'_>, Number<'_>), KeyError> {
    let not_range = || KeyError::WrongValueKind {
        key: "range",
        expected: "a range such as `0..=200`",
    };
    let (start, end, closed) = if let Some((a, b)) = text.split_once("..=") {
        (a, b, true)
    } else if let Some((a, b)) = text.split_once("..") {
        (a, b, false)
    } else {
        return Err(not_range());
    };
    if end.contains("..") {
        return Err(not_range());
    }
    if start.is_empty() || end.is_empty() || !closed {
        let suggest = match (closed, parse_int(start), parse_int(end)) {
            (false, Some(a), Some(b)) => Some(format!("{a}..={}", b - 1)),
            _ => None,
        };
        // Make sure the ends that are there are numbers before suggesting.
        for part in [start, end] {
            if !part.is_empty() {
                parse_number("range", part)?;
            }
        }
        return Err(KeyError::NotClosedRange { suggest });
    }
    Ok((parse_number("range", start)?, parse_number("range", end)?))
}

fn number_f32(key: &'static str, text: &str) -> Result<f32, KeyError> {
    match text.parse::<f32>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => Err(KeyError::BadNumber {
            key,
            text: text.to_string(),
        }),
    }
}

/// Parses an integer end of an `f32` range the way the derive emits it: through the float
/// parser, so both sides round the same.
fn end_f32(n: &Number<'_>) -> Result<f32, KeyError> {
    match n {
        Number::Int(i) => i
            .to_string()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or(KeyError::BadNumber {
                key: "range",
                text: i.to_string(),
            }),
        Number::Float(text) => number_f32("range", text),
    }
}

/// Resolves a field's keys against its type: `kind` is `None` when the type is not written as
/// a keyed primitive.
pub fn resolve(
    spec: &FieldSpec<'_>,
    kind: Option<ScalarKind>,
    type_name: &str,
) -> Result<FieldCodec, KeyError> {
    if spec.is_empty() {
        return Ok(FieldCodec::Inner);
    }
    let Some(kind) = kind else {
        return Err(KeyError::NotAPrimitive {
            type_name: type_name.to_string(),
        });
    };
    if kind.is_float() {
        return resolve_float(spec);
    }
    if spec.precision.is_some() {
        return Err(KeyError::PrecisionOnInt);
    }
    match (&spec.range, spec.bits) {
        (Some(_), Some(_)) => Err(KeyError::BitsWithRange),
        (Some((a, b)), None) => {
            let (Number::Int(min), Number::Int(max)) = (a, b) else {
                return Err(KeyError::FloatRangeOnInt);
            };
            let (min, max) = (*min, *max);
            if min > max {
                return Err(KeyError::RangeInverted);
            }
            if min == max {
                return Err(KeyError::RangeSingleValue);
            }
            let (lo, hi) = kind.int_bounds();
            if min < lo || max > hi {
                return Err(KeyError::RangeOutsideType { kind });
            }
            Ok(FieldCodec::IntRange {
                min,
                max,
                bits: bits_for((max - min) as u128),
            })
        }
        (None, Some(bits)) => {
            if kind.is_signed() {
                return Err(KeyError::BitsOnSigned);
            }
            if bits == 0 || bits > u128::from(kind.width()) {
                return Err(KeyError::BitsOutOfWidth {
                    bits,
                    max: kind.width(),
                });
            }
            Ok(FieldCodec::UintBits { bits: bits as u32 })
        }
        (None, None) => Ok(FieldCodec::Inner),
    }
}

fn resolve_float(spec: &FieldSpec<'_>) -> Result<FieldCodec, KeyError> {
    let Some((a, b)) = &spec.range else {
        return Err(if spec.precision.is_some() {
            KeyError::PrecisionWithoutRange
        } else {
            KeyError::FloatNeedsRangeAndWidth
        });
    };
    let (min, max) = (end_f32(a)?, end_f32(b)?);
    if min > max {
        return Err(KeyError::RangeInverted);
    }
    if min == max {
        return Err(KeyError::RangeSingleValue);
    }
    let bits = match (&spec.precision, spec.bits) {
        (Some(_), Some(_)) => return Err(KeyError::PrecisionWithBits),
        (None, None) => return Err(KeyError::FloatNeedsRangeAndWidth),
        (None, Some(bits)) => {
            if bits == 0 {
                return Err(KeyError::BitsOutOfWidth { bits, max: 32 });
            }
            if bits > 32 {
                return Err(KeyError::FloatTooWide { bits: Some(bits) });
            }
            bits as u32
        }
        (Some(p), None) => {
            let p = match p {
                Number::Int(i) => *i as f64,
                Number::Float(text) => text.parse::<f64>().map_err(|_| KeyError::BadNumber {
                    key: "precision",
                    text: text.to_string(),
                })?,
            };
            if p.is_nan() || p <= 0.0 {
                return Err(KeyError::PrecisionNotPositive);
            }
            bits_for_precision(min, max, p).ok_or(KeyError::FloatTooWide { bits: None })?
        }
    };
    Ok(FieldCodec::FloatRange { min, max, bits })
}

/// Parses every `(key, value)` of one field and resolves them against its type name as written.
pub fn field_codec<'a>(
    keys: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    type_name: &str,
) -> Result<FieldCodec, KeyError> {
    let mut spec = FieldSpec::default();
    for (key, value) in keys {
        parse_key(key, value, &mut spec)?;
    }
    resolve(&spec, ScalarKind::from_type_name(type_name), type_name)
}

/// Whether a float quantised over `min..=max` at `bits` bits can be compared and copied as its
/// bits in a delta (TRAN-22): whether `quantize(dequantize(q)) == q` for every `q` the width
/// holds, so that the value path's test and write equal "bits differ, copy bits".
///
/// `dequantize_f32` rounds its `f64` result to `f32` once, moving it by at most half an `f32`
/// ulp: `2^-24 * max(|v|, 2^-126)`, the second term being the fixed ulp of subnormal values.
/// `quantize_f32` turns that into at most `2^-24 * max(M, 2^-126) * steps / range` of a step,
/// with `M = max(|min|, |max|)`, and the value rounds back to `q` while the shift (plus the
/// `f64` operations' own error, below about `2^-28` of a step at these widths) stays under
/// half a step. The bound asks for an eighth: `max(M, 2^-126) * steps <= 2^21 * range`. It
/// admits at most 22 bits. `M * steps` can carry 56 bits, so rounding it to `f64` is a relative
/// error of `2^-53`, which the margin absorbs; a build host cannot change the answer.
pub fn float_delta_bits(min: f32, max: f32, bits: u32) -> bool {
    if !(1..=32).contains(&bits) || !min.is_finite() || !max.is_finite() || min >= max {
        return false;
    }
    /// 2^-126: below it an `f32`'s ulp no longer shrinks with the value.
    const FLOOR: f64 = f64::from_bits((1023 - 126) << 52);
    /// 2^21: `2^24` over the eighth of a step.
    const MARGIN: f64 = 2_097_152.0;
    let steps = ((1u64 << bits) - 1) as f64;
    let (lo, hi) = (f64::from(min), f64::from(max));
    let range = hi - lo;
    let m = lo.abs().max(hi.abs()).max(FLOOR);
    m * steps <= MARGIN * range
}

#[cfg(test)]
mod tests;
