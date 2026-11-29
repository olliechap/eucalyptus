//! Baked values: element sets as `.procset.ron` and fields as `.procfield`.
//!
//! These are procgen's own source formats. They hold every bit of what the graph made (and the
//! overrides changed), so a baked file reads back to the pin value it came from.

use std::fmt;
use std::sync::Arc;

use euc_procgen::{
    Field, GenSpline, GridRect, OutputElementId, PinData, Placement, PlacementSet, PointSet,
    ScatterPoint, SplineClass, SplineSet, SplineVertex,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::BakeError;

/// The file ending of a baked element set.
pub const SET_EXTENSION: &str = "procset.ron";
/// The file ending of a baked height field or mask.
pub const FIELD_EXTENSION: &str = "procfield";

/// RON text in this crate's one layout: an element per line in a set, a field per line
/// elsewhere. Equal values give equal text.
pub(crate) fn pretty<T: Serialize>(value: &T) -> String {
    let config = ron::ser::PrettyConfig::new()
        .depth_limit(3)
        .new_line("\n".to_string())
        .indentor("    ".to_string());
    let mut text = ron::ser::to_string_pretty(value, config)
        .expect("baked values are plain data that always serialise");
    text.push('\n');
    text
}

/// An [`OutputElementId`] in a file: 16 hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ElementId(pub u64);

impl From<OutputElementId> for ElementId {
    fn from(id: OutputElementId) -> Self {
        Self(id.0)
    }
}

impl From<ElementId> for OutputElementId {
    fn from(id: ElementId) -> Self {
        OutputElementId(id.0)
    }
}

impl fmt::Display for ElementId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl fmt::Debug for ElementId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ElementId({self})")
    }
}

impl ElementId {
    /// Reads 16 hex digits.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 16 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u64::from_str_radix(text, 16).ok().map(Self)
    }
}

impl Serialize for ElementId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ElementId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| {
            serde::de::Error::custom(format!("`{text}` is not an element id (16 hex digits)"))
        })
    }
}

/// A scattered point.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakedPoint {
    pub id: ElementId,
    pub x: f64,
    pub z: f64,
    pub yaw: f32,
    pub scale: f32,
    pub variant: u32,
}

/// A thing to place.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakedPlacement {
    pub id: ElementId,
    pub template: String,
    pub pos: [f64; 3],
    pub yaw: f32,
    pub scale: f32,
    pub up: [f32; 3],
}

/// What a spline is: [`SplineClass`] in a file.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum BakedSplineClass {
    Road,
    River,
    Path,
    Rail,
}

/// One control point of a spline.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakedVertex {
    pub pos: [f64; 3],
    pub width_m: f32,
    pub bank_rad: f32,
}

/// A road, river, path or rail line.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakedSpline {
    pub id: ElementId,
    pub class: BakedSplineClass,
    pub tag: String,
    pub lanes_each_way: u8,
    pub speed_limit_mps: f32,
    pub points: Vec<BakedVertex>,
}

/// The elements of a set, of one kind.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum BakedElements {
    Points(Vec<BakedPoint>),
    Placements(Vec<BakedPlacement>),
    Splines(Vec<BakedSpline>),
}

impl BakedElements {
    pub fn len(&self) -> usize {
        match self {
            BakedElements::Points(items) => items.len(),
            BakedElements::Placements(items) => items.len(),
            BakedElements::Splines(items) => items.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The kind's name, for reports.
    pub fn kind(&self) -> &'static str {
        match self {
            BakedElements::Points(_) => "points",
            BakedElements::Placements(_) => "placements",
            BakedElements::Splines(_) => "splines",
        }
    }
}

/// A baked element set: `<output>.procset.ron`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakedSet {
    pub version: u32,
    pub rect: GridRect,
    pub resolution_m: f32,
    pub elements: BakedElements,
}

impl From<&ScatterPoint> for BakedPoint {
    fn from(p: &ScatterPoint) -> Self {
        Self {
            id: p.id.into(),
            x: p.x,
            z: p.z,
            yaw: p.yaw,
            scale: p.scale,
            variant: p.variant,
        }
    }
}

impl From<&BakedPoint> for ScatterPoint {
    fn from(p: &BakedPoint) -> Self {
        Self {
            id: p.id.into(),
            x: p.x,
            z: p.z,
            yaw: p.yaw,
            scale: p.scale,
            variant: p.variant,
        }
    }
}

impl From<&Placement> for BakedPlacement {
    fn from(p: &Placement) -> Self {
        Self {
            id: p.id.into(),
            template: p.template.clone(),
            pos: p.pos,
            yaw: p.yaw,
            scale: p.scale,
            up: p.up,
        }
    }
}

impl From<&BakedPlacement> for Placement {
    fn from(p: &BakedPlacement) -> Self {
        Self {
            id: p.id.into(),
            template: p.template.clone(),
            pos: p.pos,
            yaw: p.yaw,
            scale: p.scale,
            up: p.up,
        }
    }
}

impl From<&GenSpline> for BakedSpline {
    fn from(s: &GenSpline) -> Self {
        Self {
            id: s.id.into(),
            class: match s.class {
                SplineClass::Road => BakedSplineClass::Road,
                SplineClass::River => BakedSplineClass::River,
                SplineClass::Path => BakedSplineClass::Path,
                SplineClass::Rail => BakedSplineClass::Rail,
            },
            tag: s.tag.clone(),
            lanes_each_way: s.lanes_each_way,
            speed_limit_mps: s.speed_limit_mps,
            points: s
                .points
                .iter()
                .map(|v| BakedVertex {
                    pos: v.pos,
                    width_m: v.width_m,
                    bank_rad: v.bank_rad,
                })
                .collect(),
        }
    }
}

impl From<&BakedSpline> for GenSpline {
    fn from(s: &BakedSpline) -> Self {
        Self {
            id: s.id.into(),
            class: match s.class {
                BakedSplineClass::Road => SplineClass::Road,
                BakedSplineClass::River => SplineClass::River,
                BakedSplineClass::Path => SplineClass::Path,
                BakedSplineClass::Rail => SplineClass::Rail,
            },
            tag: s.tag.clone(),
            lanes_each_way: s.lanes_each_way,
            speed_limit_mps: s.speed_limit_mps,
            points: s
                .points
                .iter()
                .map(|v| SplineVertex {
                    pos: v.pos,
                    width_m: v.width_m,
                    bank_rad: v.bank_rad,
                })
                .collect(),
        }
    }
}

impl BakedSet {
    pub const FORMAT_VERSION: u32 = 1;

    /// The set a pin holds; `None` for a pin that is not an element set.
    pub fn from_pin(pin: &PinData) -> Option<Self> {
        let (rect, resolution_m, elements) = match pin {
            PinData::PointSet(set) => (
                set.rect(),
                set.resolution_m(),
                BakedElements::Points(set.items().iter().map(BakedPoint::from).collect()),
            ),
            PinData::Placements(set) => (
                set.rect(),
                set.resolution_m(),
                BakedElements::Placements(set.items().iter().map(BakedPlacement::from).collect()),
            ),
            PinData::SplineSet(set) => (
                set.rect(),
                set.resolution_m(),
                BakedElements::Splines(set.splines().iter().map(BakedSpline::from).collect()),
            ),
            _ => return None,
        };
        Some(Self {
            version: Self::FORMAT_VERSION,
            rect,
            resolution_m,
            elements,
        })
    }

    /// The pin value: the set checked again (bounds, unique ids, canonical order).
    pub fn to_pin(&self) -> Result<PinData, BakeError> {
        let (rect, res) = (self.rect, self.resolution_m);
        let pin =
            match &self.elements {
                BakedElements::Points(items) => PinData::PointSet(Arc::new(PointSet::new(
                    rect,
                    res,
                    items.iter().map(ScatterPoint::from).collect(),
                )?)),
                BakedElements::Placements(items) => PinData::Placements(Arc::new(
                    PlacementSet::new(rect, res, items.iter().map(Placement::from).collect())?,
                )),
                BakedElements::Splines(items) => PinData::SplineSet(Arc::new(SplineSet::new(
                    rect,
                    res,
                    items.iter().map(GenSpline::from).collect(),
                )?)),
            };
        Ok(pin)
    }

    pub fn to_ron(&self) -> String {
        pretty(self)
    }

    pub fn from_ron(text: &str) -> Result<Self, BakeError> {
        let set: Self = ron::from_str(text).map_err(|e| BakeError::Format(e.to_string()))?;
        if set.version > Self::FORMAT_VERSION {
            return Err(BakeError::Format(format!(
                "element set format {} is newer than this engine's {}",
                set.version,
                Self::FORMAT_VERSION
            )));
        }
        Ok(set)
    }
}

/// Which kind of field a `.procfield` holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum FieldKind {
    /// Heights in metres.
    Height,
    /// Weights, by convention 0 to 1.
    Mask,
}

/// A baked height field or mask: `<output>.procfield`.
///
/// A 40-byte little-endian header (`EPFD`, the format version, the kind and three zero bytes,
/// the resolution as `f32`, the rectangle as `x: i64, z: i64, w: u32, h: u32`) and then the
/// `w × h` samples as `f32`, row by row (`z` outer).
#[derive(Clone, PartialEq, Debug)]
pub struct BakedField {
    pub kind: FieldKind,
    pub resolution_m: f32,
    pub field: Field,
}

const FIELD_MAGIC: [u8; 4] = *b"EPFD";
const FIELD_HEADER: usize = 40;

impl BakedField {
    pub const FORMAT_VERSION: u32 = 1;

    /// The field a pin holds; `None` for a pin that is not a height field or mask.
    pub fn from_pin(pin: &PinData, resolution_m: f32) -> Option<Self> {
        let (kind, field) = match pin {
            PinData::Heightfield(field) => (FieldKind::Height, field),
            PinData::Mask(field) => (FieldKind::Mask, field),
            _ => return None,
        };
        Some(Self {
            kind,
            resolution_m,
            field: (**field).clone(),
        })
    }

    /// The samples in `rect`, as a field of the same kind and resolution; `None` unless
    /// `rect` is a non-empty part of this field. What a lock region on a field holds.
    pub fn crop(&self, rect: GridRect) -> Option<Self> {
        let sane = crate::layers::sane_rect;
        if rect.is_empty()
            || !sane(rect)
            || !sane(self.field.rect())
            || !self.field.rect().contains_rect(rect)
        {
            return None;
        }
        let field = Field::from_fn(rect, |x, z| self.field.get(x, z).expect("inside"));
        Some(Self {
            kind: self.kind,
            resolution_m: self.resolution_m,
            field,
        })
    }

    pub fn to_pin(&self) -> PinData {
        let field = Arc::new(self.field.clone());
        match self.kind {
            FieldKind::Height => PinData::Heightfield(field),
            FieldKind::Mask => PinData::Mask(field),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let rect = self.field.rect();
        let mut out = Vec::with_capacity(FIELD_HEADER + self.field.data().len() * 4);
        out.extend(FIELD_MAGIC);
        out.extend(Self::FORMAT_VERSION.to_le_bytes());
        out.push(match self.kind {
            FieldKind::Height => 0,
            FieldKind::Mask => 1,
        });
        out.extend([0; 3]);
        out.extend(self.resolution_m.to_bits().to_le_bytes());
        out.extend(rect.x.to_le_bytes());
        out.extend(rect.z.to_le_bytes());
        out.extend(rect.w.to_le_bytes());
        out.extend(rect.h.to_le_bytes());
        for sample in self.field.data() {
            out.extend(sample.to_bits().to_le_bytes());
        }
        out
    }

    /// Reads a `.procfield`. Anything but a whole, well-formed file is refused.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let bad = |reason: &str| Err(BakeError::Format(format!("field: {reason}")));
        if bytes.len() < FIELD_HEADER || bytes[..4] != FIELD_MAGIC {
            return bad("not a .procfield file");
        }
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4"));
        let i64_at = |at: usize| i64::from_le_bytes(bytes[at..at + 8].try_into().expect("8"));
        let version = u32_at(4);
        if version == 0 || version > Self::FORMAT_VERSION {
            return bad(&format!("format {version} is not one this engine reads"));
        }
        let kind = match (bytes[8], &bytes[9..12]) {
            (0, [0, 0, 0]) => FieldKind::Height,
            (1, [0, 0, 0]) => FieldKind::Mask,
            _ => return bad("unknown field kind"),
        };
        let resolution_m = f32::from_bits(u32_at(12));
        if !(resolution_m.is_finite() && resolution_m > 0.0) {
            return bad("the resolution is not a positive number");
        }
        let rect = GridRect::new(i64_at(16), i64_at(24), u32_at(32), u32_at(36));
        // In u64 `w × h` fits but four bytes a sample may not: such a rectangle fills no file.
        let samples = u64::from(rect.w) * u64::from(rect.h);
        if Some((bytes.len() - FIELD_HEADER) as u64) != samples.checked_mul(4) {
            return bad("the samples do not fill the rectangle");
        }
        let data = bytes[FIELD_HEADER..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_bits(u32::from_le_bytes(*c)))
            .collect();
        Ok(Self {
            kind,
            resolution_m,
            field: Field::from_data(rect, data)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn element_ids_are_sixteen_hex_digits() {
        let id = ElementId(0x00ab_cdef_0123_4567);
        assert_eq!(id.to_string(), "00abcdef01234567");
        assert_eq!(ElementId::parse("00abcdef01234567"), Some(id));
        assert_eq!(ElementId::parse("abc"), None);
        assert_eq!(ElementId::parse("00abcdef0123456g"), None);
        assert_eq!(ElementId::parse("+0abcdef01234567"), None);
    }

    fn awkward() -> [f64; 6] {
        [
            0.1,
            -0.0,
            1e-300,
            123_456_789.123_456_78,
            f64::MIN_POSITIVE,
            2.5,
        ]
    }

    #[test]
    fn every_element_kind_round_trips_to_the_bit() {
        let rect = GridRect::new(-4, -4, 1 << 20, 1 << 20);
        let floats = awkward();
        let points: Vec<BakedPoint> = floats
            .iter()
            .enumerate()
            .map(|(i, &v)| BakedPoint {
                id: ElementId(i as u64 * 0x1234_5678_9abc),
                x: v,
                z: v + i as f64,
                yaw: (v as f32) * 0.3,
                scale: 1.0 / 3.0,
                variant: i as u32,
            })
            .collect();
        let placements: Vec<BakedPlacement> = floats
            .iter()
            .enumerate()
            .map(|(i, &v)| BakedPlacement {
                id: ElementId(i as u64 + 1),
                template: format!("rock \"{i}\""),
                pos: [v, -v * 7.1, v + i as f64],
                yaw: 0.7,
                scale: 1.1,
                up: [0.1, 0.99, -0.0],
            })
            .collect();
        let splines = vec![BakedSpline {
            id: ElementId(u64::MAX),
            class: BakedSplineClass::Rail,
            tag: "line".into(),
            lanes_each_way: 0,
            speed_limit_mps: 33.3,
            points: floats
                .iter()
                .map(|&v| BakedVertex {
                    pos: [v, v * 3.0, -v],
                    width_m: 4.1,
                    bank_rad: -0.01,
                })
                .collect(),
        }];
        for elements in [
            BakedElements::Points(points),
            BakedElements::Placements(placements),
            BakedElements::Splines(splines),
        ] {
            let set = BakedSet {
                version: 1,
                rect,
                resolution_m: 0.5,
                elements,
            };
            let text = set.to_ron();
            let back = BakedSet::from_ron(&text).expect("reads");
            // PartialEq on floats would let -0.0 equal 0.0; compare the text written again.
            assert_eq!(back.to_ron(), text);
            assert_eq!(back, set);
        }
    }

    #[test]
    fn a_field_round_trips_to_the_bit_and_damage_is_refused() {
        let rect = GridRect::new(-3, 5, 4, 3);
        let field = Field::from_fn(rect, |x, z| (x as f32) * 0.1 - (z as f32) / 3.0);
        let baked = BakedField {
            kind: FieldKind::Mask,
            resolution_m: 0.25,
            field,
        };
        let bytes = baked.encode();
        assert_eq!(bytes.len(), 40 + 12 * 4);
        let back = BakedField::decode(&bytes).expect("reads");
        assert_eq!(back.encode(), bytes);
        assert!(back.field.same_bits(&baked.field));
        assert_eq!(back.kind, FieldKind::Mask);
        assert!(BakedField::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut damaged = bytes.clone();
        damaged[0] = b'X';
        assert!(BakedField::decode(&damaged).is_err());
        let mut damaged = bytes.clone();
        damaged[8] = 7;
        assert!(BakedField::decode(&damaged).is_err());
        let mut damaged = bytes.clone();
        damaged[4] = 9;
        assert!(BakedField::decode(&damaged).is_err());
        assert!(BakedField::decode(&[]).is_err());
    }

    /// VER-07: a rectangle whose sample count times four overflows `u64` panicked the length
    /// check (`w = 2^32 - 1`, `h = 2^31 - 1`) instead of being refused.
    #[test]
    fn a_field_too_large_for_any_file_is_refused() {
        let mut bytes = BakedField {
            kind: FieldKind::Height,
            resolution_m: 0.5,
            field: Field::from_fn(GridRect::new(0, 0, 1, 1), |_, _| 1.0),
        }
        .encode();
        bytes[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        bytes[36..40].copy_from_slice(&(i32::MAX as u32).to_le_bytes());
        assert!(BakedField::decode(&bytes).is_err());
    }

    #[test]
    fn a_field_crops_to_a_part_of_itself() {
        let rect = GridRect::new(-4, 2, 8, 6);
        let field = BakedField {
            kind: FieldKind::Mask,
            resolution_m: 0.5,
            field: Field::from_fn(rect, |x, z| (x * 10 + z) as f32),
        };
        let part = field.crop(GridRect::new(-2, 3, 3, 2)).expect("inside");
        assert_eq!(part.kind, FieldKind::Mask);
        assert_eq!(part.resolution_m, 0.5);
        assert_eq!(part.field.data(), [-17.0, -7.0, 3.0, -16.0, -6.0, 4.0]);
        assert_eq!(field.crop(rect), Some(field.clone()));
        assert!(field.crop(GridRect::new(-5, 2, 2, 2)).is_none());
        assert!(field.crop(GridRect::new(0, 3, 0, 2)).is_none());
        assert!(field.crop(GridRect::new(i64::MAX - 1, 0, 4, 4)).is_none());
    }
}
