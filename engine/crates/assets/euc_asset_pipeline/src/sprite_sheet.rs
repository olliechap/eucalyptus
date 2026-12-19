//! Sprite sheets (APIPE-17, APIPE-20): Aseprite's JSON export and its PNG, kept as one packed
//! atlas in an engine-owned sheet ([`SpriteSheetIr`]) with a frame table and clips, and its
//! cooked form (`MSPR`).
//!
//! The texture is the PNG as it is. Each exported frame is a rect in it with its own anchor
//! (the sheet's anchor moved by the frame's trim offset), and frames Aseprite merged share one
//! table index. A tag named `clip` is one direction; tags named `clip/0`, `clip/1`, … are the
//! direction runs of `clip`, in the order their tags first appear. Every clip has every
//! direction, each with the same frame count.
//!
//! Every slice but `anchor` is a mark (APIPE-54) named as the slice, on each frame its keys
//! cover: a key holds from its `frame` until the next key's, and a key `w` or `h` 0 hides the
//! slice from there. A key with a `pivot` is a point at the bounds' corner plus the pivot (as
//! the anchor slice is read); one without is a rect at its bounds, so a 1x1 slice is a 1x1
//! rect. Marks are in pixels from the anchor, in the untrimmed frame, so trimming moves none.
//!
//! Ping-pong clips do not repeat their end frames (0 1 2 1 0 1 2 …). For them `repeat` counts
//! passes in one direction, as Aseprite plays them: `repeat: 2` plays 0 1 2 1 0.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::RangeInclusive;
use std::path::{Component, Path};

use euc_asset_db::ImporterMeta;
use euc_reflect::settings::SettingValue;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;

pub use euc_asset_format::{
    ClipEvent, ClipIr, ClipMode, MarkShape, SheetClip, SheetFrame, SheetLayout, SheetMark,
    SpriteSheetIr, MAX_SHEET_ANCHOR, MAX_SHEET_MARKS, MAX_SHEET_MARK_NAME, MAX_SHEET_RUN_ENTRIES,
    MAX_SHEET_TABLE_FRAMES,
};

use crate::ir::Pixels;
use crate::{decode_texture, AssetError};

/// The sprite sheet importer's version; a change re-cooks every sheet.
pub const SPRITE_SHEET_IMPORTER_VERSION: u32 = 3;
/// The largest sheet description read.
pub const MAX_SHEET_JSON_BYTES: usize = 16 << 20;
/// The most frames a sheet description lists.
pub const MAX_SHEET_FRAMES: usize = 65_536;
// Every frame an export may list fits a cooked table, so every cooked sheet decodes.
const _: () = assert!(MAX_SHEET_FRAMES <= MAX_SHEET_TABLE_FRAMES);
/// The most slices a sheet description lists, and the most keys one slice has (a slice has at
/// most one key per frame).
const MAX_SHEET_SLICES: usize = MAX_SHEET_FRAMES;
/// The largest side of a sheet's image (wgpu's default 2D texture limit).
pub const MAX_SHEET_SIDE: u32 = 8192;

/// The `meta.app` Aseprite writes.
const ASEPRITE_APP: &str = "https://www.aseprite.org/";
/// Directions a sheet may have, as the renderer's `SpriteSheet` accepts.
pub(crate) const DIRECTIONS: [u32; 5] = [1, 2, 4, 8, 16];
/// One past the largest direction row a tag may name.
const MAX_DIRECTIONS: u32 = 16;

/// The per-asset importer settings, from the sheet's `.meta`.
#[derive(Clone, Debug, PartialEq)]
struct SheetSettings {
    directions: Option<u32>,
    first: f32,
    clockwise: bool,
    anchor: Option<[i32; 2]>,
}

impl SheetSettings {
    fn from_importer(path: &str, importer: Option<&ImporterMeta>) -> Result<Self, AssetError> {
        let mut out = Self {
            directions: None,
            first: std::f32::consts::FRAC_PI_2,
            clockwise: false,
            anchor: None,
        };
        let Some(importer) = importer else {
            return Ok(out);
        };
        let bad = |key: &str, value: &SettingValue| {
            sheet_error(path, format!("setting {key}: {value:?} is not allowed"))
        };
        for (key, value) in &importer.settings {
            match key.as_str() {
                "directions" => {
                    out.directions = Some(
                        value
                            .as_f64()
                            .filter(|v| DIRECTIONS.iter().any(|&d| f64::from(d) == *v))
                            .ok_or_else(|| bad(key, value))? as u32,
                    )
                }
                "direction_first" => {
                    // Checked after the cast: 1e39 is a finite f64 but not a finite f32.
                    out.first = value
                        .as_f64()
                        .map(|v| v as f32)
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| bad(key, value))?
                }
                "direction_clockwise" => {
                    out.clockwise = value.as_bool().ok_or_else(|| bad(key, value))?
                }
                "anchor" => {
                    let text = value.as_str().ok_or_else(|| bad(key, value))?;
                    out.anchor = Some(parse_point(text).ok_or_else(|| bad(key, value))?);
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

/// `"x, y"` as whole pixels.
fn parse_point(text: &str) -> Option<[i32; 2]> {
    let (x, y) = text.split_once(',')?;
    Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
}

pub(crate) fn sheet_error(path: &str, why: impl fmt::Display) -> AssetError {
    AssetError::Format(format!("sprite sheet {path}: {why}"))
}

#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    meta: Option<ProbeMeta>,
}

#[derive(Deserialize)]
struct ProbeMeta {
    #[serde(default)]
    app: Option<String>,
}

#[derive(Deserialize)]
struct Doc {
    frames: Frames,
    meta: Meta,
}

#[derive(Deserialize)]
struct Meta {
    image: String,
    #[serde(default, rename = "frameTags")]
    frame_tags: Tags,
    #[serde(default, deserialize_with = "slices")]
    slices: Vec<Slice>,
}

/// A list read from the description with its length checked as the items arrive, so a long
/// list is refused before a vector grows to hold it. Nothing in a description is collected
/// without such a bound: JSON gives no length up front, and a vector that doubles as it
/// grows can ask for far more than the file's own size in one allocation.
pub(crate) fn capped<'de, D, T>(
    deserializer: D,
    max: usize,
    what: &'static str,
) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Visit<T>(usize, &'static str, std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Visit<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "an array of {}", self.1)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut out = Vec::new();
            while let Some(item) = seq.next_element::<T>()? {
                if out.len() == self.0 {
                    return Err(de::Error::custom(format!(
                        "more than {} {}",
                        self.0, self.1
                    )));
                }
                out.push(item);
            }
            Ok(out)
        }
    }
    deserializer.deserialize_seq(Visit(max, what, std::marker::PhantomData))
}

fn slices<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Slice>, D::Error> {
    capped(deserializer, MAX_SHEET_SLICES, "slices")
}

fn slice_keys<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<SliceKey>, D::Error> {
    capped(deserializer, MAX_SHEET_SLICES, "keys in a slice")
}

/// `meta.frameTags`: an array, `null` or absent. Every tag is a run of at least one frame, so
/// the runs' total is summed as the tags arrive and the list stops at
/// [`MAX_SHEET_RUN_ENTRIES`], before the vector can outgrow it.
#[derive(Default)]
struct Tags(Vec<Tag>);

impl<'de> Deserialize<'de> for Tags {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;
        impl<'de> Visitor<'de> for Visit {
            type Value = Tags;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of tags")
            }
            fn visit_none<E: de::Error>(self) -> Result<Tags, E> {
                Ok(Tags::default())
            }
            fn visit_unit<E: de::Error>(self) -> Result<Tags, E> {
                Ok(Tags::default())
            }
            fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Tags, D::Error> {
                deserializer.deserialize_seq(self)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Tags, A::Error> {
                let mut out = Vec::new();
                let mut entries = 0u64;
                while let Some(tag) = seq.next_element::<Tag>()? {
                    // A tag whose span is backwards is refused by name later; here it counts
                    // as one frame, so the bound holds for it too.
                    entries += u64::from(tag.to.saturating_sub(tag.from)) + 1;
                    if entries > MAX_SHEET_RUN_ENTRIES as u64 {
                        return Err(de::Error::custom(format!(
                            "its tags' runs list more than {MAX_SHEET_RUN_ENTRIES} frames"
                        )));
                    }
                    out.push(tag);
                }
                Ok(Tags(out))
            }
        }
        deserializer.deserialize_option(Visit)
    }
}

/// A tag's `repeat`: a count as a number or as text, or nothing. An array or an object is
/// read past without being kept, so it costs no memory, and is refused by the tag's name.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Repeat {
    /// Absent, `null` or blank text.
    #[default]
    Absent,
    Count(u32),
    NotACount,
}

impl<'de> Deserialize<'de> for Repeat {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;
        impl<'de> Visitor<'de> for Visit {
            type Value = Repeat;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a count")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Repeat, E> {
                Ok(Repeat::Absent)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Repeat, E> {
                Ok(Repeat::NotACount)
            }
            fn visit_u64<E: de::Error>(self, n: u64) -> Result<Repeat, E> {
                Ok(u32::try_from(n).map_or(Repeat::NotACount, Repeat::Count))
            }
            fn visit_i64<E: de::Error>(self, n: i64) -> Result<Repeat, E> {
                Ok(u32::try_from(n).map_or(Repeat::NotACount, Repeat::Count))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Repeat, E> {
                Ok(Repeat::NotACount)
            }
            fn visit_str<E: de::Error>(self, text: &str) -> Result<Repeat, E> {
                let text = text.trim();
                Ok(if text.is_empty() {
                    Repeat::Absent
                } else {
                    text.parse().map_or(Repeat::NotACount, Repeat::Count)
                })
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Repeat, A::Error> {
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(Repeat::NotACount)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Repeat, A::Error> {
                while map
                    .next_entry::<de::IgnoredAny, de::IgnoredAny>()?
                    .is_some()
                {}
                Ok(Repeat::NotACount)
            }
        }
        deserializer.deserialize_any(Visit)
    }
}

#[derive(Deserialize)]
struct Tag {
    name: String,
    from: u32,
    to: u32,
    #[serde(default)]
    direction: Option<String>,
    #[serde(default)]
    repeat: Repeat,
    #[serde(default)]
    data: Option<String>,
}

#[derive(Deserialize)]
struct Slice {
    name: String,
    #[serde(default, deserialize_with = "slice_keys")]
    keys: Vec<SliceKey>,
}

#[derive(Deserialize)]
struct SliceKey {
    /// The Aseprite frame it holds from.
    #[serde(default)]
    frame: u32,
    bounds: SliceBounds,
    #[serde(default)]
    pivot: Option<Point>,
}

#[derive(Deserialize, Clone, Copy)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

/// A slice key's bounds, which may lie off the canvas.
#[derive(Deserialize, Clone, Copy)]
struct SliceBounds {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

#[derive(Deserialize, Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[derive(Deserialize, Clone, Copy)]
struct Size {
    w: u32,
    h: u32,
}

#[derive(Deserialize)]
struct Frame {
    frame: Rect,
    #[serde(default)]
    rotated: bool,
    #[serde(default, rename = "spriteSourceSize")]
    sprite_source_size: Option<Rect>,
    #[serde(rename = "sourceSize")]
    source_size: Size,
    #[serde(default = "default_duration")]
    duration: u32,
}

fn default_duration() -> u32 {
    100
}

/// Frames as an array or a hash; a hash keeps document order. At most [`MAX_SHEET_FRAMES`].
struct Frames(Vec<Frame>);

impl<'de> Deserialize<'de> for Frames {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;
        impl<'de> Visitor<'de> for Visit {
            type Value = Frames;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array or a map of frames")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Frames, A::Error> {
                let mut out = Vec::new();
                while let Some(frame) = seq.next_element::<Frame>()? {
                    if out.len() == MAX_SHEET_FRAMES {
                        return Err(de::Error::custom(format!(
                            "more than {MAX_SHEET_FRAMES} frames"
                        )));
                    }
                    out.push(frame);
                }
                Ok(Frames(out))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Frames, A::Error> {
                let mut out = Vec::new();
                while let Some((_, frame)) = map.next_entry::<de::IgnoredAny, Frame>()? {
                    if out.len() == MAX_SHEET_FRAMES {
                        return Err(de::Error::custom(format!(
                            "more than {MAX_SHEET_FRAMES} frames"
                        )));
                    }
                    out.push(frame);
                }
                Ok(Frames(out))
            }
        }
        deserializer.deserialize_any(Visit)
    }
}

/// A sheet's PNG, read through `read` and decoded with the image importer's decoder and
/// limits: its RGBA8 texels and size, at most [`MAX_SHEET_SIDE`] a side. Shared by every sheet
/// importer, so they refuse the same images with the same messages.
pub(crate) fn read_sheet_image(
    path: &str,
    image: &str,
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, AssetError>,
) -> Result<(Vec<u8>, [u32; 2]), AssetError> {
    let png = read(image)?;
    let texture = decode_texture(&png).map_err(|e| sheet_error(path, format!("{image}: {e}")))?;
    let (tw, th) = (texture.width, texture.height);
    if tw > MAX_SHEET_SIDE || th > MAX_SHEET_SIDE {
        return Err(sheet_error(
            path,
            format!("{image} is {tw}x{th}, larger than {MAX_SHEET_SIDE} a side"),
        ));
    }
    let Pixels::Rgba8(rgba) = texture.pixels else {
        return Err(sheet_error(path, format!("{image} is not an 8-bit image")));
    };
    Ok((rgba, [tw, th]))
}

/// The image a description's `field` names, relative to the content root: a file in the
/// description's folder or below. Every sheet importer shares the rule and its messages.
pub(crate) fn image_path(path: &str, field: &str, image: &str) -> Result<String, AssetError> {
    let rel = Path::new(image);
    let safe = !image.is_empty()
        && !image.contains('\\')
        && rel
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !safe {
        return Err(sheet_error(
            path,
            format!("{field} {image:?} must be a file in the sheet's folder or below"),
        ));
    }
    if !image.to_ascii_lowercase().ends_with(".png") {
        return Err(sheet_error(
            path,
            format!("{field} {image:?} is not a PNG; export the sheet as PNG"),
        ));
    }
    let dir = Path::new(path).parent().unwrap_or(Path::new(""));
    let joined = dir.join(rel);
    let parts: Vec<&str> = joined
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    Ok(parts.join("/"))
}

/// A clip being gathered from its tags: its rows by direction.
struct ClipRows<'a> {
    name: String,
    rows: BTreeMap<u32, &'a Tag>,
}

/// Imports an Aseprite sheet description at `path` (relative to the content root), reading
/// its PNG through `read`. Returns the sheet and its warnings.
pub fn import_sprite_sheet(
    path: &str,
    json: &[u8],
    importer: Option<&ImporterMeta>,
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, AssetError>,
) -> Result<(SpriteSheetIr, Vec<String>), AssetError> {
    if json.len() > MAX_SHEET_JSON_BYTES {
        return Err(sheet_error(
            path,
            format!("{} bytes is more than {MAX_SHEET_JSON_BYTES}", json.len()),
        ));
    }
    let settings = SheetSettings::from_importer(path, importer)?;
    let probe: Probe = serde_json::from_slice(json).map_err(|e| sheet_error(path, e))?;
    let app = probe.meta.and_then(|m| m.app);
    if app.as_deref() != Some(ASEPRITE_APP) {
        return Err(sheet_error(
            path,
            format!(
                "meta.app is {}; only Aseprite's export ({ASEPRITE_APP}) is read",
                app.map_or("missing".to_string(), |a| format!("{a:?}"))
            ),
        ));
    }
    let doc: Doc = serde_json::from_slice(json).map_err(|e| sheet_error(path, e))?;
    let frames = doc.frames.0;
    let Some(first) = frames.first() else {
        return Err(sheet_error(path, "no frames"));
    };
    let [fw, fh] = [first.source_size.w, first.source_size.h];
    if fw == 0 || fh == 0 {
        return Err(sheet_error(path, "a frame's sourceSize is empty"));
    }
    if fw > MAX_SHEET_SIDE || fh > MAX_SHEET_SIDE {
        return Err(sheet_error(
            path,
            format!("frames of {fw}x{fh} are larger than {MAX_SHEET_SIDE} a side"),
        ));
    }
    for (i, frame) in frames.iter().enumerate() {
        if frame.rotated {
            return Err(sheet_error(
                path,
                format!("frame {i} is rotated; export without rotation"),
            ));
        }
        if [frame.source_size.w, frame.source_size.h] != [fw, fh] {
            return Err(sheet_error(
                path,
                format!("frame {i}'s sourceSize differs from frame 0's {fw}x{fh}"),
            ));
        }
        let place = frame.sprite_source_size.unwrap_or(Rect {
            x: 0,
            y: 0,
            w: frame.frame.w,
            h: frame.frame.h,
        });
        if place.w != frame.frame.w
            || place.h != frame.frame.h
            || u64::from(place.x) + u64::from(place.w) > u64::from(fw)
            || u64::from(place.y) + u64::from(place.h) > u64::from(fh)
        {
            return Err(sheet_error(
                path,
                format!("frame {i} does not fit its {fw}x{fh} source"),
            ));
        }
    }

    // Clips, in the order their tags first appear. Nothing per frame is allocated until the
    // runs' total is checked against `MAX_SHEET_RUN_ENTRIES`.
    let mut warnings = Vec::new();
    let tags = doc.meta.frame_tags.0;
    let mut gathered: Vec<ClipRows> = Vec::new();
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    // Every tag is one run, so its span alone bounds the runs: summed while gathering, before
    // anything per tag or per frame is kept and before the image is read.
    let mut entries = 0u64;
    for tag in &tags {
        if tag.from > tag.to || tag.to as usize >= frames.len() {
            return Err(sheet_error(
                path,
                format!(
                    "tag {:?} spans frames {} to {}, outside the {} frames",
                    tag.name,
                    tag.from,
                    tag.to,
                    frames.len()
                ),
            ));
        }
        entries += u64::from(tag.to - tag.from) + 1;
        if entries > MAX_SHEET_RUN_ENTRIES as u64 {
            return Err(sheet_error(
                path,
                format!("its tags' runs list more than {MAX_SHEET_RUN_ENTRIES} frames"),
            ));
        }
        let (name, row) = match tag.name.rsplit_once('/') {
            Some((name, row)) if !row.is_empty() && row.bytes().all(|b| b.is_ascii_digit()) => {
                let row = row.parse::<u32>().ok().filter(|&row| row < MAX_DIRECTIONS);
                let Some(row) = row else {
                    return Err(sheet_error(
                        path,
                        format!(
                            "tag {:?}: a direction row is at most {}",
                            tag.name,
                            MAX_DIRECTIONS - 1
                        ),
                    ));
                };
                (name, row)
            }
            _ => (tag.name.as_str(), 0),
        };
        let at = match by_name.get(name) {
            Some(&at) => at,
            None => {
                by_name.insert(name.to_string(), gathered.len());
                gathered.push(ClipRows {
                    name: name.to_string(),
                    rows: BTreeMap::new(),
                });
                gathered.len() - 1
            }
        };
        if gathered[at].rows.insert(row, tag).is_some() {
            return Err(sheet_error(
                path,
                format!("clip {name:?} has row {row} twice"),
            ));
        }
    }
    let found = gathered
        .iter()
        .filter_map(|c| c.rows.keys().next_back())
        .max()
        .map_or(1, |&last| last + 1);
    let directions = settings.directions.unwrap_or(found);
    if !DIRECTIONS.contains(&directions) {
        return Err(sheet_error(
            path,
            format!("{directions} direction rows; a sheet has 1, 2, 4, 8 or 16"),
        ));
    }
    // The layout from the tags' spans alone: each clip's rows as frame ranges.
    let mut layout: Vec<(Option<&Tag>, Vec<RangeInclusive<usize>>)> = Vec::new();
    if tags.is_empty() {
        if directions != 1 {
            return Err(sheet_error(
                path,
                format!("{directions} directions need frame tags naming the rows"),
            ));
        }
        let all = 0..=frames.len() - 1;
        layout.push((None, vec![all]));
    } else {
        for clip in &gathered {
            let mut rows = Vec::with_capacity(directions as usize);
            for row in 0..directions {
                let Some(tag) = clip.rows.get(&row) else {
                    return Err(sheet_error(
                        path,
                        format!(
                            "clip {:?} has no row {row} of its {directions} directions",
                            clip.name
                        ),
                    ));
                };
                rows.push(tag.from as usize..=tag.to as usize);
            }
            if let Some(extra) = clip.rows.keys().find(|&&row| row >= directions) {
                return Err(sheet_error(
                    path,
                    format!(
                        "clip {:?} has row {extra}, past its {directions} directions",
                        clip.name
                    ),
                ));
            }
            let count = rows[0].clone().count();
            if rows.iter().any(|r| r.clone().count() != count) {
                return Err(sheet_error(
                    path,
                    format!("clip {:?}'s rows have different frame counts", clip.name),
                ));
            }
            layout.push((Some(clip.rows[&0]), rows));
        }
    }

    let anchor = doc
        .meta
        .slices
        .iter()
        .find(|s| s.name == "anchor")
        .and_then(|s| s.keys.first())
        .map(|key| {
            let pivot = key.pivot.unwrap_or(Point { x: 0, y: 0 });
            let at = |bound: i32, pivot: i32| i32::try_from(i64::from(bound) + i64::from(pivot));
            match (at(key.bounds.x, pivot.x), at(key.bounds.y, pivot.y)) {
                (Ok(x), Ok(y)) => Ok([x, y]),
                _ => Err(sheet_error(path, "the anchor slice lies outside i32")),
            }
        })
        .transpose()?
        .or(settings.anchor)
        .unwrap_or([(fw / 2) as i32, fh as i32]);
    // The frames some clip plays, and their marks, before the image is read.
    let mut used = vec![false; frames.len()];
    for range in layout.iter().flat_map(|(_, rows)| rows) {
        for i in range.clone() {
            used[i] = true;
        }
    }
    let mut frame_marks = slice_marks(path, &doc.meta.slices, &used, anchor)?;
    let image = image_path(path, "meta.image", &doc.meta.image)?;
    let (rgba, [tw, th]) = read_sheet_image(path, &image, read)?;
    for (i, frame) in frames.iter().enumerate() {
        let r = frame.frame;
        if u64::from(r.x) + u64::from(r.w) > u64::from(tw)
            || u64::from(r.y) + u64::from(r.h) > u64::from(th)
        {
            return Err(sheet_error(
                path,
                format!("frame {i} lies outside the {tw}x{th} image"),
            ));
        }
    }

    // The clips, now that their sizes are known to fit.
    let mut clips: Vec<(ClipIr, Vec<RangeInclusive<usize>>)> = Vec::new();
    for (tag, rows) in layout {
        let durations_ms = rows[0].clone().map(|i| frames[i].duration).collect();
        let clip = match tag {
            None => ClipIr {
                name: "default".into(),
                durations_ms,
                mode: ClipMode::Forward,
                repeat: None,
                events: Vec::new(),
            },
            Some(tag) => {
                let count = rows[0].clone().count() as u32;
                ClipIr {
                    name: gathered[clips.len()].name.clone(),
                    durations_ms,
                    mode: clip_mode(path, tag)?,
                    repeat: clip_repeat(path, tag)?,
                    events: clip_events(path, tag, count)?,
                }
            }
        };
        clips.push((clip, rows));
    }
    if !tags.is_empty() {
        // Frames no row covers, counted by marking each range's ends.
        let mut edges = vec![0i64; frames.len() + 1];
        for range in clips.iter().flat_map(|(_, rows)| rows) {
            edges[*range.start()] += 1;
            edges[*range.end() + 1] -= 1;
        }
        let mut covering = 0;
        let left = edges[..frames.len()]
            .iter()
            .filter(|&&e| {
                covering += e;
                covering == 0
            })
            .count();
        if left > 0 {
            warnings.push(format!(
                "sprite sheet {path}: {left} frames outside every tag are left out"
            ));
        }
    }

    // The table: each frame where the image has it, its anchor moved by its trim offset, in
    // the export's frame order, with frames of one rect and anchor (Aseprite's merged
    // duplicates) sharing the index of the first. Keyed by `(rect, anchor)` in a `BTreeMap`, so
    // the bytes are fixed by the input.
    let mut table: Vec<SheetFrame> = Vec::new();
    let mut marks: Vec<SheetMark> = Vec::new();
    type Shared = ([u32; 4], [i32; 2], Vec<(String, MarkShape)>);
    let mut shared: BTreeMap<Shared, u32> = BTreeMap::new();
    let mut index_of = vec![0u32; frames.len()];
    for (i, frame) in frames.iter().enumerate().filter(|(i, _)| used[*i]) {
        let r = frame.frame;
        let place = frame.sprite_source_size.unwrap_or(Rect {
            x: 0,
            y: 0,
            w: r.w,
            h: r.h,
        });
        let moved = |a: i32, by: u32| {
            i32::try_from(i64::from(a) - i64::from(by))
                .ok()
                .filter(|v| v.unsigned_abs() <= MAX_SHEET_ANCHOR as u32)
        };
        let (Some(ax), Some(ay)) = (moved(anchor[0], place.x), moved(anchor[1], place.y)) else {
            return Err(sheet_error(
                path,
                format!("frame {i}'s anchor is past {MAX_SHEET_ANCHOR} pixels"),
            ));
        };
        let key = (
            [r.x, r.y, r.w, r.h],
            [ax, ay],
            std::mem::take(&mut frame_marks[i]),
        );
        index_of[i] = match shared.get(&key) {
            Some(&index) => index,
            None => {
                let index = table.len() as u32;
                table.push(SheetFrame::new(key.0, key.1));
                marks.extend(key.2.iter().map(|(name, shape)| SheetMark {
                    frame: index,
                    name: name.clone(),
                    shape: *shape,
                }));
                shared.insert(key, index);
                index
            }
        };
    }
    let runs = clips
        .iter()
        .map(|(_, rows)| {
            rows.iter()
                .map(|row| row.clone().map(|i| index_of[i]).collect())
                .collect()
        })
        .collect();
    let sheet = SpriteSheetIr {
        rgba,
        texture_size: [tw, th],
        directions,
        first: settings.first,
        clockwise: settings.clockwise,
        layout: SheetLayout::Table {
            frames: table,
            runs,
        },
        clips: clips.into_iter().map(|(clip, _)| clip).collect(),
        marks,
    };
    // The record's own checks, so a broken export fails at cook time with its file named.
    sheet.check().map_err(|e| {
        let why = e.to_string();
        sheet_error(path, why.strip_prefix("sprite sheet: ").unwrap_or(&why))
    })?;
    Ok((sheet, warnings))
}

/// Each export frame's marks from the slices other than `anchor`, sorted by name, for the
/// frames some clip plays (`used`); the others are left empty. Refused, naming the slice: a
/// name not 1 to [`MAX_SHEET_MARK_NAME`] bytes, keys out of order or past the frames, an edge
/// past [`MAX_SHEET_ANCHOR`], two slices of one name on one frame, and more than
/// [`MAX_SHEET_MARKS`] in all, counted before any is made.
fn slice_marks(
    path: &str,
    slices: &[Slice],
    used: &[bool],
    anchor: [i32; 2],
) -> Result<Vec<Vec<(String, MarkShape)>>, AssetError> {
    let frames = used.len();
    let marked: Vec<&Slice> = slices.iter().filter(|s| s.name != "anchor").collect();
    // Used frames before each frame, so a key's span counts in one step.
    let mut before = Vec::with_capacity(frames + 1);
    before.push(0u64);
    for &u in used {
        before.push(before.last().copied().unwrap_or(0) + u64::from(u));
    }
    let span = |keys: &[SliceKey], k: usize| {
        let end = keys.get(k + 1).map_or(frames, |next| next.frame as usize);
        keys[k].frame as usize..end
    };
    let mut total = 0u64;
    for slice in &marked {
        let name = &slice.name;
        if name.is_empty() || name.len() > MAX_SHEET_MARK_NAME {
            return Err(sheet_error(
                path,
                format!("slice {name:?}: a mark's name is 1 to {MAX_SHEET_MARK_NAME} bytes"),
            ));
        }
        for (k, key) in slice.keys.iter().enumerate() {
            if key.frame as usize >= frames {
                return Err(sheet_error(
                    path,
                    format!(
                        "slice {name:?} has a key on frame {}, past the {frames} frames",
                        key.frame
                    ),
                ));
            }
            if k > 0 && key.frame <= slice.keys[k - 1].frame {
                return Err(sheet_error(
                    path,
                    format!(
                        "slice {name:?}'s keys are not in frame order at frame {}",
                        key.frame
                    ),
                ));
            }
        }
        for k in 0..slice.keys.len() {
            let key = &slice.keys[k];
            if key.bounds.w == 0 || key.bounds.h == 0 {
                continue;
            }
            let covers = span(&slice.keys, k);
            total += before[covers.end] - before[covers.start];
        }
        if total > MAX_SHEET_MARKS as u64 {
            return Err(sheet_error(
                path,
                format!("its slices put more than {MAX_SHEET_MARKS} marks on the frames"),
            ));
        }
    }
    let mut out: Vec<Vec<(String, MarkShape)>> = vec![Vec::new(); frames];
    let from_anchor = |v: i64, a: i32| {
        i32::try_from(v - i64::from(a))
            .ok()
            .filter(|v| v.unsigned_abs() <= MAX_SHEET_ANCHOR as u32)
    };
    for slice in &marked {
        let name = &slice.name;
        for k in 0..slice.keys.len() {
            let key = &slice.keys[k];
            let b = key.bounds;
            if b.w == 0 || b.h == 0 {
                continue;
            }
            let past = || {
                sheet_error(
                    path,
                    format!(
                        "slice {name:?} on frame {} reaches past {MAX_SHEET_ANCHOR} pixels \
                         from the anchor",
                        key.frame
                    ),
                )
            };
            let shape = match key.pivot {
                Some(pivot) => MarkShape::Point([
                    from_anchor(i64::from(b.x) + i64::from(pivot.x), anchor[0]).ok_or_else(past)?,
                    from_anchor(i64::from(b.y) + i64::from(pivot.y), anchor[1]).ok_or_else(past)?,
                ]),
                None => {
                    let at = [
                        from_anchor(i64::from(b.x), anchor[0]).ok_or_else(past)?,
                        from_anchor(i64::from(b.y), anchor[1]).ok_or_else(past)?,
                    ];
                    // The far edges, as the record's check would refuse them.
                    from_anchor(i64::from(b.x) + i64::from(b.w), anchor[0]).ok_or_else(past)?;
                    from_anchor(i64::from(b.y) + i64::from(b.h), anchor[1]).ok_or_else(past)?;
                    MarkShape::Rect {
                        at,
                        size: [b.w, b.h],
                    }
                }
            };
            for i in span(&slice.keys, k).filter(|&i| used[i]) {
                out[i].push((name.clone(), shape));
            }
        }
    }
    for (i, list) in out.iter_mut().enumerate() {
        list.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        if let Some(twice) = list.windows(2).find(|w| w[0].0 == w[1].0) {
            return Err(sheet_error(
                path,
                format!("two slices named {:?} are on frame {i}", twice[0].0),
            ));
        }
    }
    Ok(out)
}

fn clip_mode(path: &str, tag: &Tag) -> Result<ClipMode, AssetError> {
    Ok(match tag.direction.as_deref().unwrap_or("forward") {
        "forward" => ClipMode::Forward,
        "reverse" => ClipMode::Reverse,
        "pingpong" => ClipMode::PingPong,
        "pingpong_reverse" => ClipMode::PingPongReverse,
        other => {
            return Err(sheet_error(
                path,
                format!("tag {:?}: unknown direction {other:?}", tag.name),
            ))
        }
    })
}

fn clip_repeat(path: &str, tag: &Tag) -> Result<Option<u32>, AssetError> {
    let bad = || sheet_error(path, format!("tag {:?}: repeat is not a count", tag.name));
    match tag.repeat {
        Repeat::Absent => Ok(None),
        Repeat::Count(count) => Ok(Some(count).filter(|&count| count > 0)),
        Repeat::NotACount => Err(bad()),
    }
}

/// Events from a tag's user data: `event: name@frame, name@frame`. Other user data is ignored.
fn clip_events(path: &str, tag: &Tag, frames: u32) -> Result<Vec<ClipEvent>, AssetError> {
    let Some(list) = tag
        .data
        .as_deref()
        .and_then(|d| d.trim().strip_prefix("event:"))
    else {
        return Ok(Vec::new());
    };
    let mut events = Vec::new();
    for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let parsed = item
            .rsplit_once('@')
            .and_then(|(name, frame)| Some((name.trim(), frame.trim().parse::<u32>().ok()?)))
            .filter(|(name, frame)| !name.is_empty() && *frame < frames);
        let Some((name, frame)) = parsed else {
            return Err(sheet_error(
                path,
                format!(
                    "tag {:?}: event {item:?} is not name@frame within its {frames} frames",
                    tag.name
                ),
            ));
        };
        events.push(ClipEvent {
            name: name.to_string(),
            frame,
        });
    }
    Ok(events)
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{json, Value};

    use super::*;
    #[cfg(import)]
    use crate::encode_png;

    /// A frame of Aseprite's export: where it is in the image, where it goes in its source.
    pub(crate) fn frame(at: [u32; 4], place: [u32; 2], source: [u32; 2], duration: u32) -> Value {
        json!({
            "frame": { "x": at[0], "y": at[1], "w": at[2], "h": at[3] },
            "rotated": false,
            "trimmed": at[2] != source[0] || at[3] != source[1],
            "spriteSourceSize": { "x": place[0], "y": place[1], "w": at[2], "h": at[3] },
            "sourceSize": { "w": source[0], "h": source[1] },
            "duration": duration
        })
    }

    /// An Aseprite description with `frames` as an array, and `meta` merged in.
    pub(crate) fn aseprite(frames: Vec<Value>, meta: Value) -> Value {
        let mut doc = json!({
            "frames": frames,
            "meta": { "app": "https://www.aseprite.org/", "version": "1.3", "image": "hero.png" }
        });
        if let Value::Object(extra) = meta {
            for (k, v) in extra {
                doc["meta"][k] = v;
            }
        }
        doc
    }

    /// The frames of [`strip`] without its image, for a sheet refused before its image is read.
    pub(crate) fn strip_frames(n: u32) -> Vec<Value> {
        (0..n)
            .map(|i| frame([i * 2, 0, 2, 2], [0, 0], [2, 2], 100 + i))
            .collect()
    }

    /// `n` 2x2 frames side by side, frame `i` filled with grey `(i + 1) * 40`.
    #[cfg(import)]
    pub(crate) fn strip(n: u32) -> (Vec<u8>, Vec<Value>) {
        let w = 2 * n;
        let mut rgba = vec![0u8; (w * 2 * 4) as usize];
        for y in 0..2 {
            for x in 0..w {
                let v = ((x / 2 + 1) * 40) as u8;
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        (encode_png(w, 2, &rgba).unwrap(), strip_frames(n))
    }

    #[cfg(import)]
    fn import(
        doc: &Value,
        files: &BTreeMap<&str, Vec<u8>>,
        settings: &[(&str, SettingValue)],
    ) -> Result<(SpriteSheetIr, Vec<String>), AssetError> {
        let mut importer = ImporterMeta {
            name: "sprite_sheet".into(),
            version: SPRITE_SHEET_IMPORTER_VERSION,
            ..ImporterMeta::default()
        };
        for (k, v) in settings {
            importer.settings.insert((*k).into(), v.clone());
        }
        let json = serde_json::to_vec(doc).unwrap();
        import_sprite_sheet(
            "chars/hero.sheet.json",
            &json,
            Some(&importer),
            &mut |rel| {
                files
                    .get(rel)
                    .cloned()
                    .ok_or_else(|| AssetError::Format(format!("{rel}: missing")))
            },
        )
    }

    /// The error a sheet is refused with before its image is read, so with or without the
    /// source importers (APIPE-41).
    fn refused(doc: &Value, settings: &[(&str, SettingValue)]) -> String {
        let mut importer = ImporterMeta {
            name: "sprite_sheet".into(),
            version: SPRITE_SHEET_IMPORTER_VERSION,
            ..ImporterMeta::default()
        };
        for (k, v) in settings {
            importer.settings.insert((*k).into(), v.clone());
        }
        let json = serde_json::to_vec(doc).unwrap();
        import_sprite_sheet(
            "chars/hero.sheet.json",
            &json,
            Some(&importer),
            &mut |rel| panic!("{rel} is read, but the sheet should be refused before its image"),
        )
        .unwrap_err()
        .to_string()
    }

    #[cfg(import)]
    fn files(png: Vec<u8>) -> BTreeMap<&'static str, Vec<u8>> {
        BTreeMap::from([("chars/hero.png", png)])
    }

    /// The grey of texel (x, y) of a sheet, or 0 when transparent.
    #[cfg(import)]
    fn grey(sheet: &SpriteSheetIr, x: u32, y: u32) -> u8 {
        let i = ((y * sheet.texture_size[0] + x) * 4) as usize;
        if sheet.rgba[i + 3] == 0 {
            0
        } else {
            sheet.rgba[i]
        }
    }

    /// The table entry that clip `c`, direction `d`, frame `f` draws.
    #[cfg(import)]
    fn shown(sheet: &SpriteSheetIr, c: usize, d: usize, f: usize) -> SheetFrame {
        let SheetLayout::Table { frames, runs } = &sheet.layout else {
            panic!("the importer writes a table");
        };
        frames[runs[c][d][f] as usize]
    }

    /// The grey of a frame's top-left texel.
    #[cfg(import)]
    fn grey_of(sheet: &SpriteSheetIr, frame: SheetFrame) -> u8 {
        grey(sheet, frame.rect[0], frame.rect[1])
    }

    fn tag(name: &str, from: u32, to: u32) -> Value {
        json!({ "name": name, "from": from, "to": to, "direction": "forward", "color": "#000000ff" })
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn aseprite_array_and_hash_give_the_same_sheet() {
        let (png, frames) = strip(3);
        let array = aseprite(frames.clone(), json!({ "frameTags": [tag("idle", 0, 2)] }));
        // A hash in document order whose keys do not sort in that order.
        let mut text = serde_json::to_string(&array).unwrap();
        let listed = serde_json::to_string(&array["frames"]).unwrap();
        let mut hash = String::from("{");
        for (i, (name, frame)) in ["c 0", "b 1", "a 2"].iter().zip(&frames).enumerate() {
            if i > 0 {
                hash.push(',');
            }
            hash.push_str(&format!(
                "{name:?}:{}",
                serde_json::to_string(frame).unwrap()
            ));
        }
        hash.push('}');
        text = text.replace(&listed, &hash);
        assert!(text.find("c 0").unwrap() < text.find("a 2").unwrap());
        let (from_array, _) = import(&array, &files(png.clone()), &[]).unwrap();
        let json = text.into_bytes();
        let (from_hash, _) = import_sprite_sheet("chars/hero.sheet.json", &json, None, &mut |_| {
            Ok(png.clone())
        })
        .unwrap();
        assert_eq!(from_array, from_hash);
        assert_eq!(from_array.texture_size, [6, 2]);
        assert_eq!([0, 2, 4].map(|x| grey(&from_array, x, 0)), [40, 80, 120]);
        assert_eq!(
            [0, 1, 2].map(|f| shown(&from_array, 0, 0, f).rect),
            [[0, 0, 2, 2], [2, 0, 2, 2], [4, 0, 2, 2]]
        );
        assert_eq!(from_array.clips[0].durations_ms, [100, 101, 102]);
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn trimmed_frames_keep_their_place_in_the_anchor() {
        // One 2x2 image placed at (1, 1) of a 4x4 frame: the texture is the image, and the
        // frame's anchor (the default bottom centre, (2, 4)) moves by the trim to (1, 3).
        let (png, _) = strip(1);
        let doc = aseprite(vec![frame([0, 0, 2, 2], [1, 1], [4, 4], 100)], json!({}));
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        assert_eq!(sheet.texture_size, [2, 2]);
        assert_eq!(
            shown(&sheet, 0, 0, 0),
            SheetFrame::new([0, 0, 2, 2], [1, 3])
        );
        assert_eq!(grey(&sheet, 1, 1), 40);
        assert_eq!(sheet.clips[0].name, "default");
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn direction_rows_come_from_tag_names() {
        let (png, frames) = strip(8);
        let tags: Vec<Value> = (0..4)
            .map(|d| tag(&format!("walk/{d}"), d * 2, d * 2 + 1))
            .collect();
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let (sheet, warnings) = import(&doc, &files(png), &[]).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(sheet.directions, 4);
        assert_eq!(sheet.texture_size, [16, 2]);
        assert_eq!(sheet.clips.len(), 1);
        assert_eq!(sheet.clips[0].name, "walk");
        // Direction d draws frames 2d and 2d + 1.
        for d in 0..4 {
            let want = |f: usize| ((d * 2 + f + 1) * 40) as u8;
            assert_eq!(grey_of(&sheet, shown(&sheet, 0, d, 0)), want(0));
            assert_eq!(grey_of(&sheet, shown(&sheet, 0, d, 1)), want(1));
        }
        assert_eq!(
            (sheet.first, sheet.clockwise),
            (std::f32::consts::FRAC_PI_2, false)
        );
        // The setting can turn the rows the other way.
        let (png, frames) = strip(8);
        let tags: Vec<Value> = (0..4)
            .map(|d| tag(&format!("walk/{d}"), d * 2, d * 2 + 1))
            .collect();
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let (turned, _) = import(
            &doc,
            &files(png),
            &[
                ("direction_first", SettingValue::Float(0.0)),
                ("direction_clockwise", SettingValue::Bool(true)),
            ],
        )
        .unwrap();
        assert_eq!((turned.first, turned.clockwise), (0.0, true));
    }

    /// Two clips of two directions draw their own frames: clip `c`, direction `d`, frame `f`
    /// is the exported frame its tag names.
    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn clips_and_directions_draw_their_frames() {
        let (png, frames) = strip(6);
        let tags = vec![
            tag("idle/0", 0, 0),
            tag("idle/1", 1, 1),
            tag("walk/0", 2, 3),
            tag("walk/1", 4, 5),
        ];
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        assert_eq!((sheet.directions, sheet.clips.len()), (2, 2));
        assert_eq!(sheet.texture_size, [12, 2]);
        // (clip, direction, frame) -> the source frame index.
        for (c, d, f, source) in [
            (0, 0, 0, 0),
            (0, 1, 0, 1),
            (1, 0, 0, 2),
            (1, 0, 1, 3),
            (1, 1, 0, 4),
            (1, 1, 1, 5),
        ] {
            let want = ((source + 1) * 40) as u8;
            assert_eq!(
                grey_of(&sheet, shown(&sheet, c, d, f)),
                want,
                "clip {c} direction {d} frame {f}"
            );
        }
        // Clips keep their own lengths: idle's runs are one frame, walk's two.
        let SheetLayout::Table { runs, .. } = &sheet.layout else {
            unreachable!()
        };
        assert_eq!(runs[0], [vec![0], vec![1]]);
        assert_eq!(runs[1], [vec![2, 3], vec![4, 5]]);
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn merged_duplicates_share_a_frame() {
        // Aseprite's "Merge duplicates" gives frames 0 and 2 one rect.
        let (png, _) = strip(2);
        let frames = vec![
            frame([0, 0, 2, 2], [0, 0], [2, 2], 100),
            frame([2, 0, 2, 2], [0, 0], [2, 2], 100),
            frame([0, 0, 2, 2], [0, 0], [2, 2], 100),
        ];
        let doc = aseprite(frames, json!({ "frameTags": [tag("blink", 0, 2)] }));
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        let SheetLayout::Table { frames, runs } = &sheet.layout else {
            unreachable!()
        };
        assert_eq!(frames.len(), 2);
        assert_eq!(runs[0], [vec![0, 1, 0]]);
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn frames_sharing_a_rect_keep_their_anchors() {
        // One rect trimmed to two places of a 4x4 source: two table entries with one rect, in
        // the export's frame order. The renderer scans a shared rect once
        // (`from_ir_builds_a_packed_sheet`).
        let (png, _) = strip(2);
        let frames = vec![
            frame([0, 0, 2, 2], [0, 0], [4, 4], 100),
            frame([0, 0, 2, 2], [1, 0], [4, 4], 100),
        ];
        let doc = aseprite(frames, json!({}));
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        assert_eq!(
            [0, 1].map(|f| shown(&sheet, 0, 0, f)),
            [
                SheetFrame::new([0, 0, 2, 2], [2, 4]),
                SheetFrame::new([0, 0, 2, 2], [1, 4])
            ]
        );
        // An anchor the trim moves past `MAX_SHEET_ANCHOR` is refused at cook time.
        let (png, frames) = strip(1);
        let far = [(
            "anchor",
            SettingValue::Text(format!("{}, 0", MAX_SHEET_ANCHOR + 1)),
        )];
        let err = import(&aseprite(frames, json!({})), &files(png), &far)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("chars/hero.sheet.json") && err.contains("past 16777216 pixels"),
            "{err}"
        );
    }

    #[test]
    fn a_clip_missing_a_row_is_refused() {
        let tags = vec![tag("walk/0", 0, 0), tag("walk/1", 1, 1), tag("run/0", 2, 2)];
        let doc = aseprite(strip_frames(3), json!({ "frameTags": tags }));
        let err = refused(&doc, &[]);
        assert!(err.contains("\"run\" has no row 1"), "{err}");
        // Rows of different lengths are refused too.
        let tags = vec![tag("walk/0", 0, 1), tag("walk/1", 2, 2)];
        let doc = aseprite(strip_frames(3), json!({ "frameTags": tags }));
        let err = refused(&doc, &[]);
        assert!(err.contains("different frame counts"), "{err}");
    }

    #[test]
    fn direction_counts_follow_rend22() {
        let tags: Vec<Value> = (0..3).map(|d| tag(&format!("walk/{d}"), d, d)).collect();
        let doc = aseprite(strip_frames(3), json!({ "frameTags": tags }));
        let err = refused(&doc, &[]);
        assert!(err.contains("3 direction rows"), "{err}");
        // The setting overrides the count, and must itself be one REND-22 accepts.
        let err = refused(&doc, &[("directions", SettingValue::Int(3))]);
        assert!(err.contains("setting directions"), "{err}");
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn events_and_modes_come_from_tags() {
        let (png, frames) = strip(6);
        let mut a = tag("swing", 0, 2);
        a["direction"] = json!("pingpong");
        a["repeat"] = json!(3);
        a["data"] = json!("event: whoosh@1, hit@2");
        let mut b = tag("fall", 3, 5);
        b["direction"] = json!("reverse");
        b["repeat"] = json!("2");
        let mut c = tag("spin", 0, 1);
        c["direction"] = json!("pingpong_reverse");
        c["repeat"] = json!("");
        c["data"] = json!("a note, not events");
        let doc = aseprite(frames, json!({ "frameTags": [a, b, c] }));
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        let [swing, fall, spin] = [&sheet.clips[0], &sheet.clips[1], &sheet.clips[2]];
        assert_eq!((swing.mode, swing.repeat), (ClipMode::PingPong, Some(3)));
        assert_eq!(
            swing.events,
            [
                ClipEvent {
                    name: "whoosh".into(),
                    frame: 1
                },
                ClipEvent {
                    name: "hit".into(),
                    frame: 2
                }
            ]
        );
        assert_eq!((fall.mode, fall.repeat), (ClipMode::Reverse, Some(2)));
        assert_eq!((spin.mode, spin.repeat), (ClipMode::PingPongReverse, None));
        assert!(spin.events.is_empty());
        // An event past its clip is refused.
        let (png, frames) = strip(2);
        let mut bad = tag("x", 0, 1);
        bad["data"] = json!("event: late@2");
        let doc = aseprite(frames, json!({ "frameTags": [bad] }));
        assert!(import(&doc, &files(png), &[]).is_err());
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn anchor_from_slice_setting_or_default() {
        let (png, frames) = strip(1);
        let plain = aseprite(frames.clone(), json!({}));
        let (sheet, _) = import(&plain, &files(png.clone()), &[]).unwrap();
        assert_eq!(shown(&sheet, 0, 0, 0).anchor, [1, 2], "bottom centre");
        let set = [("anchor", SettingValue::Text("0, 1".into()))];
        let (sheet, _) = import(&plain, &files(png.clone()), &set).unwrap();
        assert_eq!(shown(&sheet, 0, 0, 0).anchor, [0, 1]);
        let sliced = aseprite(
            frames,
            json!({ "slices": [{ "name": "anchor", "keys": [
                { "frame": 0, "bounds": { "x": 1, "y": 0, "w": 1, "h": 2 }, "pivot": { "x": 0, "y": 2 } }
            ] }] }),
        );
        let (sheet, _) = import(&sliced, &files(png), &set).unwrap();
        assert_eq!(
            shown(&sheet, 0, 0, 0).anchor,
            [1, 2],
            "the slice wins over the setting"
        );
    }

    #[test]
    fn non_aseprite_sheet_is_refused() {
        let mut doc = aseprite(strip_frames(1), json!({}));
        doc["meta"]["app"] = json!("https://example.com/other-tool");
        let err = refused(&doc, &[]);
        assert!(err.contains("chars/hero.sheet.json"), "{err}");
        assert!(err.contains("other-tool"), "{err}");
    }

    #[test]
    fn rotated_frames_are_refused() {
        let mut frames = strip_frames(1);
        frames[0]["rotated"] = json!(true);
        let doc = aseprite(frames, json!({}));
        let err = refused(&doc, &[]);
        assert!(err.contains("rotated"), "{err}");
    }

    #[test]
    fn oversized_sheets_are_refused_before_allocating() {
        let read_nothing = |doc: &Value| {
            let json = serde_json::to_vec(doc).unwrap();
            import_sprite_sheet("a.sheet.json", &json, None, &mut |_| {
                panic!("the image is read only after the sizes are checked")
            })
        };
        // A side past the limit.
        let doc = aseprite(vec![frame([0, 0, 1, 1], [0, 0], [8193, 1], 100)], json!({}));
        assert!(read_nothing(&doc).unwrap_err().to_string().contains("8192"));
        // Too many frames.
        let many: Vec<Value> = (0..=MAX_SHEET_FRAMES)
            .map(|_| frame([0, 0, 1, 1], [0, 0], [1, 1], 1))
            .collect();
        assert!(read_nothing(&aseprite(many, json!({}))).is_err());
        // Too many bytes.
        let big = vec![b' '; MAX_SHEET_JSON_BYTES + 1];
        assert!(import_sprite_sheet("a.sheet.json", &big, None, &mut |_| unreachable!()).is_err());
        // An image wider than a texture may be, which only its decoded header shows.
        #[cfg(import)]
        {
            let png = encode_png(8193, 1, &vec![255u8; 8193 * 4]).unwrap();
            let doc = aseprite(vec![frame([0, 0, 1, 1], [0, 0], [1, 1], 100)], json!({}));
            let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
            assert!(err.contains("8193x1, larger than 8192 a side"), "{err}");
        }
    }

    #[test]
    fn many_tags_are_refused_before_allocating_per_frame() {
        // 64 tags spanning 4096 frames list 262,144 frames in their runs, past
        // `MAX_SHEET_RUN_ENTRIES`: refused before the image is read.
        let frames: Vec<Value> = (0..4096)
            .map(|_| frame([0, 0, 1, 1], [0, 0], [4, 4], 1))
            .collect();
        let tags: Vec<Value> = (0..64).map(|i| tag(&format!("t{i}"), 0, 4095)).collect();
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let json = serde_json::to_vec(&doc).unwrap();
        let err = import_sprite_sheet("a.sheet.json", &json, None, &mut |_| {
            panic!("the image is read only after the sizes are checked")
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("runs list more than 131072 frames"), "{err}");
        // 32 of them list 131,072, exactly the bound: the image is read.
        let frames: Vec<Value> = (0..4096)
            .map(|_| frame([0, 0, 1, 1], [0, 0], [4, 4], 1))
            .collect();
        let tags: Vec<Value> = (0..32).map(|i| tag(&format!("t{i}"), 0, 4095)).collect();
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let json = serde_json::to_vec(&doc).unwrap();
        let mut read = false;
        let _ = import_sprite_sheet("a.sheet.json", &json, None, &mut |_| {
            read = true;
            Err(AssetError::Format("no image".into()))
        });
        assert!(read, "the bound is inclusive");
    }

    #[test]
    fn hostile_numbers_are_refused_not_wrapped() {
        // A direction row past 15.
        for name in ["a/16", "a/4294967295", "a/99999999999999999999"] {
            let doc = aseprite(strip_frames(1), json!({ "frameTags": [tag(name, 0, 0)] }));
            let err = refused(&doc, &[]);
            assert!(err.contains("direction row is at most 15"), "{name}: {err}");
        }
        // An anchor slice past i32.
        let doc = aseprite(
            strip_frames(1),
            json!({ "slices": [{ "name": "anchor", "keys": [
                { "frame": 0, "bounds": { "x": 2147483647u32, "y": 0, "w": 1, "h": 1 },
                  "pivot": { "x": 1, "y": 0 } }
            ] }] }),
        );
        let err = refused(&doc, &[]);
        assert!(err.contains("anchor"), "{err}");
        // A direction past f32.
        let doc = aseprite(strip_frames(1), json!({}));
        let set = [("direction_first", SettingValue::Float(1e39))];
        refused(&doc, &set);
        // A record whose texture size overflows; the record comes from an imported sheet.
        #[cfg(import)]
        {
            let mut ir = SpriteSheetIr::decode(&sheet_record()).unwrap();
            ir.texture_size = [u32::MAX, u32::MAX];
            assert!(SpriteSheetIr::decode(&ir.encode()).is_err());
        }
        // A clip whose length overflows plays without wrapping.
        let clip = ClipIr {
            name: "long".into(),
            durations_ms: vec![u32::MAX, u32::MAX],
            mode: ClipMode::Forward,
            repeat: Some(u32::MAX),
            events: vec![ClipEvent {
                name: "e".into(),
                frame: 1,
            }],
        };
        assert_eq!(clip.frame_at(u64::from(u32::MAX) + 1), 1);
        assert_eq!(clip.frame_at(u64::MAX), 1);
        assert_eq!(clip.events_between(0, 1 << 34).len(), 2);
        let _ = clip.events_between(u64::MAX - 10, u64::MAX);
    }

    #[cfg(import)]
    fn sheet_record() -> Vec<u8> {
        let (png, frames) = strip(1);
        let (sheet, _) = import(&aseprite(frames, json!({})), &files(png), &[]).unwrap();
        sheet.encode()
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn frames_outside_every_tag_warn() {
        let (png, frames) = strip(4);
        let doc = aseprite(
            frames,
            json!({ "frameTags": [tag("a", 0, 0), tag("b", 2, 2)] }),
        );
        let (_, warnings) = import(&doc, &files(png), &[]).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].contains("2 frames outside every tag"),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_sheet_image_must_be_a_png() {
        let mut doc = aseprite(strip_frames(1), json!({}));
        doc["meta"]["image"] = json!("hero.jpg");
        let err = refused(&doc, &[]);
        assert!(err.contains("not a PNG"), "{err}");
    }

    #[test]
    fn image_outside_the_folder_is_refused() {
        for image in ["../hero.png", "/abs/hero.png", "sub/../../hero.png", ""] {
            let mut doc = aseprite(strip_frames(1), json!({}));
            doc["meta"]["image"] = json!(image);
            let err = refused(&doc, &[]);
            assert!(err.contains("meta.image"), "{image}: {err}");
        }
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn image_below_the_folder_is_read() {
        let (png, frames) = strip(1);
        let mut doc = aseprite(frames, json!({}));
        doc["meta"]["image"] = json!("./art/hero.png");
        let files = BTreeMap::from([("chars/art/hero.png", png)]);
        assert!(import(&doc, &files, &[]).is_ok());
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn sheet_records_round_trip() {
        let (png, frames) = strip(2);
        let mut t = tag("idle", 0, 1);
        t["repeat"] = json!(2);
        t["data"] = json!("event: blink@1");
        let doc = aseprite(frames, json!({ "frameTags": [t] }));
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        let bytes = sheet.encode();
        assert_eq!(&bytes[..4], b"MSPR");
        assert_eq!(SpriteSheetIr::decode(&bytes).unwrap(), sheet);
        assert!(SpriteSheetIr::decode(&bytes[..bytes.len() - 1]).is_err());
    }

    /// A slice key: its frame, `[x, y, w, h]` and pivot.
    type Key = (u32, [i64; 4], Option<[i32; 2]>);

    /// A slice of Aseprite's export: its name and keys.
    fn slice(name: &str, keys: &[Key]) -> Value {
        let keys: Vec<Value> = keys
            .iter()
            .map(|(frame, b, pivot)| {
                let mut key = json!({
                    "frame": frame,
                    "bounds": { "x": b[0], "y": b[1], "w": b[2], "h": b[3] }
                });
                if let Some([x, y]) = pivot {
                    key["pivot"] = json!({ "x": x, "y": y });
                }
                key
            })
            .collect();
        json!({ "name": name, "color": "#0000ffff", "keys": keys })
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn slices_become_marks_on_the_frames_their_keys_cover() {
        // Four 2x2 frames, anchor at the bottom centre (1, 2). A hurt box on every frame,
        // moving at frame 2; a muzzle point from frame 1, hidden from frame 3 by a 0x0 key; a
        // 1x1 slice without a pivot, which is a 1x1 rect; and the anchor slice, which is no mark.
        let (png, frames) = strip(4);
        let doc = aseprite(
            frames,
            json!({ "slices": [
                slice("hurt", &[(0, [0, 0, 2, 2], None), (2, [-1, 1, 3, 1], None)]),
                slice("muzzle", &[(1, [1, 0, 1, 1], Some([1, 0])), (3, [0, 0, 0, 0], None)]),
                slice("dot", &[(0, [1, 1, 1, 1], None)]),
            ] }),
        );
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        let rect = |at, size| MarkShape::Rect { at, size };
        let on = |frame: u32| -> Vec<(String, MarkShape)> {
            sheet
                .marks_of(frame)
                .iter()
                .map(|m| (m.name.clone(), m.shape))
                .collect()
        };
        let dot = ("dot".to_string(), rect([0, -1], [1, 1]));
        let hurt0 = ("hurt".to_string(), rect([-1, -2], [2, 2]));
        let hurt2 = ("hurt".to_string(), rect([-2, -1], [3, 1]));
        let muzzle = ("muzzle".to_string(), MarkShape::Point([1, -2]));
        assert_eq!(on(0), [dot.clone(), hurt0.clone()]);
        assert_eq!(on(1), [dot.clone(), hurt0, muzzle.clone()]);
        assert_eq!(on(2), [dot.clone(), hurt2.clone(), muzzle]);
        assert_eq!(on(3), [dot, hurt2], "the 0x0 key hides the muzzle");
        // Through the default clip as it plays: frame 2 starts at 100 + 101 ms.
        assert_eq!(sheet.marks_at(0, 0, 201)[1].shape, hurt_shape(&sheet, 2));
        // The record holds them, and they survive the cook's encoding.
        assert_eq!(SpriteSheetIr::decode(&sheet.encode()).unwrap(), sheet);
    }

    #[cfg(import)]
    fn hurt_shape(sheet: &SpriteSheetIr, frame: u32) -> MarkShape {
        sheet.mark(frame, "hurt").unwrap().shape
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn merged_frames_with_different_marks_stay_apart() {
        // Frames 0 and 2 are one image; a hit box on frame 2 alone keeps them two table frames,
        // and frames 0 and 1, the same image with the same marks, share one.
        let (png, _) = strip(2);
        let frames = vec![
            frame([0, 0, 2, 2], [0, 0], [2, 2], 100),
            frame([0, 0, 2, 2], [0, 0], [2, 2], 100),
            frame([0, 0, 2, 2], [0, 0], [2, 2], 100),
        ];
        let doc = aseprite(
            frames,
            json!({ "slices": [
                slice("hit", &[(2, [0, 0, 1, 1], None)]),
            ] }),
        );
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        let SheetLayout::Table { frames, runs } = &sheet.layout else {
            panic!("a table")
        };
        assert_eq!(frames.len(), 2);
        assert_eq!(runs[0][0], [0, 0, 1]);
        assert!(sheet.marks_of(0).is_empty());
        assert_eq!(sheet.marks_of(1)[0].name, "hit");
    }

    #[test]
    fn bad_slices_are_refused_naming_the_slice() {
        let doc = |slices: Value| aseprite(strip_frames(3), json!({ "slices": slices }));
        let err = refused(
            &doc(json!([
                slice("hit", &[(0, [0, 0, 1, 1], None)]),
                slice("hit", &[(1, [0, 0, 1, 1], None)])
            ])),
            &[],
        );
        assert!(
            err.contains("two slices named \"hit\" are on frame 1"),
            "{err}"
        );
        let err = refused(
            &doc(json!([slice(
                "hit",
                &[(1, [0, 0, 1, 1], None), (0, [0, 0, 1, 1], None)]
            )])),
            &[],
        );
        assert!(
            err.contains("\"hit\"'s keys are not in frame order at frame 0"),
            "{err}"
        );
        let err = refused(
            &doc(json!([slice(
                "hit",
                &[(0, [0, 0, 1, 1], None), (0, [0, 0, 2, 2], None)]
            )])),
            &[],
        );
        assert!(err.contains("not in frame order"), "{err}");
        let err = refused(&doc(json!([slice("hit", &[(3, [0, 0, 1, 1], None)])])), &[]);
        assert!(err.contains("key on frame 3, past the 3 frames"), "{err}");
        let err = refused(&doc(json!([slice("", &[(0, [0, 0, 1, 1], None)])])), &[]);
        assert!(err.contains("1 to 64 bytes"), "{err}");
        let long = "x".repeat(65);
        let err = refused(&doc(json!([slice(&long, &[(0, [0, 0, 1, 1], None)])])), &[]);
        assert!(err.contains("1 to 64 bytes"), "{err}");
        // A far edge past the bound from the anchor (1, 2), though the corner is inside it.
        let far = i64::from(MAX_SHEET_ANCHOR) + 1;
        let err = refused(
            &doc(json!([slice("hit", &[(0, [far, 0, 1, 1], None)])])),
            &[],
        );
        assert!(err.contains("\"hit\" on frame 0 reaches past"), "{err}");
        let err = refused(
            &doc(json!([slice(
                "hit",
                &[(0, [0, 0, 1, 1], Some([i32::MAX, 0]))]
            )])),
            &[],
        );
        assert!(err.contains("reaches past"), "{err}");
    }

    #[test]
    fn too_many_marks_are_refused_before_any_is_made() {
        // Three slices on every one of 65,536 frames is 196,608 marks, past 131,072; each slice
        // has one key, so the description stays small.
        let frames = strip_frames(MAX_SHEET_FRAMES as u32);
        let slices: Vec<Value> = ["a", "b", "c"]
            .iter()
            .map(|name| slice(name, &[(0, [0, 0, 1, 1], None)]))
            .collect();
        let err = refused(&aseprite(frames, json!({ "slices": slices })), &[]);
        assert!(err.contains("more than 131072 marks"), "{err}");
    }
}
