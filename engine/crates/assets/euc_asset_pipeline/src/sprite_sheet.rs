//! Sprite sheets (APIPE-17): Aseprite's JSON export and its PNG, regridded into an engine-owned
//! sheet ([`SpriteSheetIr`]) with clips, and its cooked form (`MSPR`).
//!
//! The sheet's texture is laid out as the renderer's `SpriteSheet` expects: frames of one size
//! on a grid, `directions` rows per clip, clips stacked down the texture in the order their
//! tags first appear. A tag named `clip` is one row; tags named `clip/0`, `clip/1`, … are the
//! direction rows of `clip`. Every clip has every row, each with the same frame count.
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

pub use euc_asset_format::{ClipEvent, ClipIr, ClipMode, SpriteSheetIr};

use crate::ir::Pixels;
use crate::raster::MAX_IMAGE_PIXELS;
use crate::{decode_texture, AssetError};

/// The sprite sheet importer's version; a change re-cooks every sheet.
pub const SPRITE_SHEET_IMPORTER_VERSION: u32 = 1;
/// The largest sheet description read.
pub const MAX_SHEET_JSON_BYTES: usize = 16 << 20;
/// The most frames a sheet description lists.
pub const MAX_SHEET_FRAMES: usize = 65_536;
/// The largest side of a regridded sheet (wgpu's default 2D texture limit).
pub const MAX_SHEET_SIDE: u32 = 8192;
/// The regridded texture is at most this many times the PNG's pixels, or [`SHEET_PIXEL_FLOOR`],
/// whichever is more, so a description cannot ask for a texture far larger than its image.
pub const SHEET_GROWTH: u64 = 16;
/// See [`SHEET_GROWTH`]: 1024 by 1024.
pub const SHEET_PIXEL_FLOOR: u64 = 1 << 20;

/// The `meta.app` Aseprite writes.
const ASEPRITE_APP: &str = "https://www.aseprite.org/";
/// Directions a sheet may have, as the renderer's `SpriteSheet` accepts.
const DIRECTIONS: [u32; 5] = [1, 2, 4, 8, 16];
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

fn sheet_error(path: &str, why: impl fmt::Display) -> AssetError {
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
    frame_tags: Option<Vec<Tag>>,
    #[serde(default)]
    slices: Vec<Slice>,
}

#[derive(Deserialize)]
struct Tag {
    name: String,
    from: u32,
    to: u32,
    #[serde(default)]
    direction: Option<String>,
    #[serde(default)]
    repeat: Option<serde_json::Value>,
    #[serde(default)]
    data: Option<String>,
}

#[derive(Deserialize)]
struct Slice {
    name: String,
    #[serde(default)]
    keys: Vec<SliceKey>,
}

#[derive(Deserialize)]
struct SliceKey {
    bounds: Rect,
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

/// The image `meta.image` names, relative to the content root: a file in the description's
/// folder or below.
fn image_path(path: &str, image: &str) -> Result<String, AssetError> {
    let rel = Path::new(image);
    let safe = !image.is_empty()
        && !image.contains('\\')
        && rel
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !safe {
        return Err(sheet_error(
            path,
            format!("meta.image {image:?} must be a file in the sheet's folder or below"),
        ));
    }
    if !image.to_ascii_lowercase().ends_with(".png") {
        return Err(sheet_error(
            path,
            format!("meta.image {image:?} is not a PNG; export the sheet as PNG"),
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

    // Clips, in the order their tags first appear. Every clip is at least one row of `fh`
    // texels, so more than `MAX_SHEET_SIDE / fh` clips can never fit: the count is checked while
    // gathering, and nothing per frame is allocated until every size check has passed.
    let max_clips = (MAX_SHEET_SIDE / fh) as usize;
    let mut warnings = Vec::new();
    let tags = doc.meta.frame_tags.unwrap_or_default();
    let mut gathered: Vec<ClipRows> = Vec::new();
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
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
                if gathered.len() >= max_clips {
                    return Err(sheet_error(
                        path,
                        format!(
                            "more than {max_clips} clips of {fh}-texel rows cannot fit \
                             {MAX_SHEET_SIDE} texels"
                        ),
                    ));
                }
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

    // Sizes, before anything large is allocated.
    let columns = layout
        .iter()
        .map(|(_, rows)| rows[0].clone().count() as u64)
        .max()
        .unwrap_or(1)
        .max(1);
    let rows = layout.len() as u64 * u64::from(directions);
    let (tw, th) = (columns * u64::from(fw), rows * u64::from(fh));
    if tw > u64::from(MAX_SHEET_SIDE)
        || th > u64::from(MAX_SHEET_SIDE)
        || tw * th > MAX_IMAGE_PIXELS
    {
        return Err(sheet_error(
            path,
            format!("the regridded sheet would be {tw}x{th}, larger than {MAX_SHEET_SIDE} a side"),
        ));
    }
    let image = image_path(path, &doc.meta.image)?;
    let png = read(&image)?;
    let texture = decode_texture(&png).map_err(|e| sheet_error(path, format!("{image}: {e}")))?;
    let Pixels::Rgba8(source) = &texture.pixels else {
        return Err(sheet_error(path, format!("{image} is not an 8-bit image")));
    };
    let source_pixels = u64::from(texture.width) * u64::from(texture.height);
    let limit = source_pixels
        .saturating_mul(SHEET_GROWTH)
        .max(SHEET_PIXEL_FLOOR);
    if tw * th > limit {
        return Err(sheet_error(
            path,
            format!(
                "the regridded sheet would be {tw}x{th}, more than {SHEET_GROWTH} times its \
                 {}x{} image and more than {SHEET_PIXEL_FLOOR} pixels; export without Trim or \
                 Merge duplicates, or split the sheet",
                texture.width, texture.height
            ),
        ));
    }
    for (i, frame) in frames.iter().enumerate() {
        let r = frame.frame;
        if u64::from(r.x) + u64::from(r.w) > u64::from(texture.width)
            || u64::from(r.y) + u64::from(r.h) > u64::from(texture.height)
        {
            return Err(sheet_error(
                path,
                format!(
                    "frame {i} lies outside the {}x{} image",
                    texture.width, texture.height
                ),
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

    // Regrid: each frame to its cell, with its trim offset; unused cells stay transparent.
    let (tw, th) = (tw as u32, th as u32);
    let mut rgba = vec![0u8; tw as usize * th as usize * 4];
    let sw = texture.width as usize;
    for (c, (_, clip_rows)) in clips.iter().enumerate() {
        for (d, row) in clip_rows.iter().enumerate() {
            let cell_y = (c * directions as usize + d) as u32 * fh;
            for (column, i) in row.clone().enumerate() {
                let frame = &frames[i];
                let place = frame.sprite_source_size.unwrap_or(Rect {
                    x: 0,
                    y: 0,
                    w: frame.frame.w,
                    h: frame.frame.h,
                });
                let r = frame.frame;
                for y in 0..r.h {
                    let from = ((r.y + y) as usize * sw + r.x as usize) * 4;
                    let to_x = column as u32 * fw + place.x;
                    let to_y = cell_y + place.y + y;
                    let to = (to_y as usize * tw as usize + to_x as usize) * 4;
                    let n = r.w as usize * 4;
                    rgba[to..to + n].copy_from_slice(&source[from..from + n]);
                }
            }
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
            let at = |bound: u32, pivot: i32| i32::try_from(i64::from(bound) + i64::from(pivot));
            match (at(key.bounds.x, pivot.x), at(key.bounds.y, pivot.y)) {
                (Ok(x), Ok(y)) => Ok([x, y]),
                _ => Err(sheet_error(path, "the anchor slice lies outside i32")),
            }
        })
        .transpose()?
        .or(settings.anchor)
        .unwrap_or([(fw / 2) as i32, fh as i32]);
    Ok((
        SpriteSheetIr {
            rgba,
            texture_size: [tw, th],
            frame: [fw, fh],
            directions,
            first: settings.first,
            clockwise: settings.clockwise,
            anchor,
            clips: clips.into_iter().map(|(clip, _)| clip).collect(),
        },
        warnings,
    ))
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
    match &tag.repeat {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(serde_json::Value::String(s)) => s.trim().parse().map(Some).map_err(|_| bad()),
        Some(serde_json::Value::Number(n)) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(bad),
        Some(_) => Err(bad()),
    }
    .map(|r| r.filter(|&r| r > 0))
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

    /// `n` 2x2 frames side by side, frame `i` filled with grey `(i + 1) * 40`.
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
        let frames = (0..n)
            .map(|i| frame([i * 2, 0, 2, 2], [0, 0], [2, 2], 100 + i))
            .collect();
        (encode_png(w, 2, &rgba).unwrap(), frames)
    }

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

    fn files(png: Vec<u8>) -> BTreeMap<&'static str, Vec<u8>> {
        BTreeMap::from([("chars/hero.png", png)])
    }

    /// The grey of texel (x, y) of a sheet, or 0 when transparent.
    fn grey(sheet: &SpriteSheetIr, x: u32, y: u32) -> u8 {
        let i = ((y * sheet.texture_size[0] + x) * 4) as usize;
        if sheet.rgba[i + 3] == 0 {
            0
        } else {
            sheet.rgba[i]
        }
    }

    fn tag(name: &str, from: u32, to: u32) -> Value {
        json!({ "name": name, "from": from, "to": to, "direction": "forward", "color": "#000000ff" })
    }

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
        assert_eq!(from_array.clips[0].durations_ms, [100, 101, 102]);
    }

    #[test]
    fn trimmed_frames_return_to_their_place() {
        // One 2x2 image placed at (1, 1) of a 4x4 frame.
        let (png, _) = strip(1);
        let doc = aseprite(vec![frame([0, 0, 2, 2], [1, 1], [4, 4], 100)], json!({}));
        let (sheet, _) = import(&doc, &files(png), &[]).unwrap();
        assert_eq!(sheet.texture_size, [4, 4]);
        assert_eq!(sheet.frame, [4, 4]);
        assert_eq!(grey(&sheet, 0, 0), 0);
        assert_eq!(grey(&sheet, 1, 1), 40);
        assert_eq!(grey(&sheet, 2, 2), 40);
        assert_eq!(grey(&sheet, 3, 3), 0);
        assert_eq!(sheet.clips[0].name, "default");
    }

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
        assert_eq!(sheet.texture_size, [4, 8]);
        assert_eq!(sheet.clips.len(), 1);
        assert_eq!(sheet.clips[0].name, "walk");
        // Row d holds frames 2d and 2d + 1.
        for d in 0..4 {
            assert_eq!(grey(&sheet, 0, d * 2), ((d * 2 + 1) * 40) as u8);
            assert_eq!(grey(&sheet, 2, d * 2), ((d * 2 + 2) * 40) as u8);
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

    /// Two clips of two directions land where REND-22's `SpriteSheet` reads them: clip `c`,
    /// direction `d` is row `c * directions + d`, frame `f` is column `f`.
    #[test]
    fn clips_and_directions_regrid_to_rend22_rows() {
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
        assert_eq!(sheet.texture_size, [4, 8]);
        // (clip, direction, frame) -> the source frame index.
        for (c, d, f, source) in [
            (0, 0, 0, 0),
            (0, 1, 0, 1),
            (1, 0, 0, 2),
            (1, 0, 1, 3),
            (1, 1, 0, 4),
            (1, 1, 1, 5),
        ] {
            let row = c * sheet.directions + d;
            let want = ((source + 1) * 40) as u8;
            assert_eq!(
                grey(&sheet, f * 2, row * 2),
                want,
                "clip {c} direction {d} frame {f}"
            );
        }
        // The idle clip's unused second column stays transparent.
        assert_eq!(grey(&sheet, 2, 0), 0);
    }

    #[test]
    fn a_clip_missing_a_row_is_refused() {
        let (png, frames) = strip(3);
        let tags = vec![tag("walk/0", 0, 0), tag("walk/1", 1, 1), tag("run/0", 2, 2)];
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
        assert!(err.contains("\"run\" has no row 1"), "{err}");
        // Rows of different lengths are refused too.
        let (png, frames) = strip(3);
        let tags = vec![tag("walk/0", 0, 1), tag("walk/1", 2, 2)];
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
        assert!(err.contains("different frame counts"), "{err}");
    }

    #[test]
    fn direction_counts_follow_rend22() {
        let (png, frames) = strip(3);
        let tags: Vec<Value> = (0..3).map(|d| tag(&format!("walk/{d}"), d, d)).collect();
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let err = import(&doc, &files(png.clone()), &[])
            .unwrap_err()
            .to_string();
        assert!(err.contains("3 direction rows"), "{err}");
        // The setting overrides the count, and must itself be one REND-22 accepts.
        let err = import(&doc, &files(png), &[("directions", SettingValue::Int(3))])
            .unwrap_err()
            .to_string();
        assert!(err.contains("setting directions"), "{err}");
    }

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

    #[test]
    fn anchor_from_slice_setting_or_default() {
        let (png, frames) = strip(1);
        let plain = aseprite(frames.clone(), json!({}));
        let (sheet, _) = import(&plain, &files(png.clone()), &[]).unwrap();
        assert_eq!(sheet.anchor, [1, 2], "bottom centre");
        let set = [("anchor", SettingValue::Text("0, 1".into()))];
        let (sheet, _) = import(&plain, &files(png.clone()), &set).unwrap();
        assert_eq!(sheet.anchor, [0, 1]);
        let sliced = aseprite(
            frames,
            json!({ "slices": [{ "name": "anchor", "keys": [
                { "frame": 0, "bounds": { "x": 1, "y": 0, "w": 1, "h": 2 }, "pivot": { "x": 0, "y": 2 } }
            ] }] }),
        );
        let (sheet, _) = import(&sliced, &files(png), &set).unwrap();
        assert_eq!(sheet.anchor, [1, 2], "the slice wins over the setting");
    }

    #[test]
    fn non_aseprite_sheet_is_refused() {
        let (png, frames) = strip(1);
        let mut doc = aseprite(frames, json!({}));
        doc["meta"]["app"] = json!("https://example.com/other-tool");
        let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
        assert!(err.contains("chars/hero.sheet.json"), "{err}");
        assert!(err.contains("other-tool"), "{err}");
    }

    #[test]
    fn rotated_frames_are_refused() {
        let (png, mut frames) = strip(1);
        frames[0]["rotated"] = json!(true);
        let doc = aseprite(frames, json!({}));
        let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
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
        // Far larger than its image.
        let (png, _) = strip(1);
        let doc = aseprite(
            vec![frame([0, 0, 2, 2], [0, 0], [2048, 2048], 100)],
            json!({}),
        );
        let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
        assert!(err.contains("times its"), "{err}");
    }

    #[test]
    fn many_tags_are_refused_before_allocating_per_frame() {
        // Tags spanning every frame: wider than any sheet, refused before the image is read.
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
        assert!(err.contains("8192"), "{err}");
        // More clips than rows fit: refused while the tags are gathered.
        let frames = vec![frame([0, 0, 1, 1], [0, 0], [1, 64], 1)];
        let tags: Vec<Value> = (0..200).map(|i| tag(&format!("t{i}"), 0, 0)).collect();
        let doc = aseprite(frames, json!({ "frameTags": tags }));
        let json = serde_json::to_vec(&doc).unwrap();
        let err = import_sprite_sheet("a.sheet.json", &json, None, &mut |_| unreachable!())
            .unwrap_err()
            .to_string();
        assert!(err.contains("more than 128 clips"), "{err}");
    }

    #[test]
    fn hostile_numbers_are_refused_not_wrapped() {
        // A direction row past 15.
        for name in ["a/16", "a/4294967295", "a/99999999999999999999"] {
            let (png, frames) = strip(1);
            let doc = aseprite(frames, json!({ "frameTags": [tag(name, 0, 0)] }));
            let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
            assert!(err.contains("direction row is at most 15"), "{name}: {err}");
        }
        // An anchor slice past i32.
        let (png, frames) = strip(1);
        let doc = aseprite(
            frames,
            json!({ "slices": [{ "name": "anchor", "keys": [
                { "frame": 0, "bounds": { "x": 2147483647u32, "y": 0, "w": 1, "h": 1 },
                  "pivot": { "x": 1, "y": 0 } }
            ] }] }),
        );
        let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
        assert!(err.contains("anchor"), "{err}");
        // A direction past f32.
        let (png, frames) = strip(1);
        let doc = aseprite(frames, json!({}));
        let set = [("direction_first", SettingValue::Float(1e39))];
        assert!(import(&doc, &files(png), &set).is_err());
        // A record whose texture size overflows.
        let mut ir = SpriteSheetIr::decode(&sheet_record()).unwrap();
        ir.texture_size = [u32::MAX, u32::MAX];
        assert!(SpriteSheetIr::decode(&ir.encode()).is_err());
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

    fn sheet_record() -> Vec<u8> {
        let (png, frames) = strip(1);
        let (sheet, _) = import(&aseprite(frames, json!({})), &files(png), &[]).unwrap();
        sheet.encode()
    }

    #[test]
    fn growth_cap_allows_sixteen_times_and_the_floor() {
        // 256 or 257 one-texel frames, each trimmed from a 1024x8 source, as one-frame clips:
        // the sheet is 1024 wide and 8 per clip, against a 512x256 image (131,072 pixels).
        let sheet = |clips: u32| {
            let frames: Vec<Value> = (0..clips)
                .map(|i| frame([i % 512, i / 512, 1, 1], [0, 0], [1024, 8], 1))
                .collect();
            let tags: Vec<Value> = (0..clips).map(|i| tag(&format!("c{i}"), i, i)).collect();
            let doc = aseprite(frames, json!({ "frameTags": tags }));
            let png = encode_png(512, 256, &vec![255u8; 512 * 256 * 4]).unwrap();
            import(&doc, &files(png), &[])
        };
        // 1024 x 2048 is exactly 16 times the image, above the floor.
        let (ok, _) = sheet(256).unwrap();
        assert_eq!(ok.texture_size, [1024, 2048]);
        let err = sheet(257).unwrap_err().to_string();
        assert!(err.contains("16 times") && err.contains("1048576"), "{err}");
        assert!(err.contains("without Trim or Merge duplicates"), "{err}");
        // Under the floor a 1x1 image may grow to just under 1024 x 1024; past it, it may not.
        let floor = |w: u32| {
            let doc = aseprite(vec![frame([0, 0, 1, 1], [0, 0], [w, 1024], 1)], json!({}));
            let png = encode_png(1, 1, &[255; 4]).unwrap();
            import(&doc, &files(png), &[])
        };
        assert_eq!(floor(1023).unwrap().0.texture_size, [1023, 1024]);
        assert_eq!(floor(1024).unwrap().0.texture_size, [1024, 1024]);
        assert!(floor(1025).is_err());
    }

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
        let (png, frames) = strip(1);
        let mut doc = aseprite(frames, json!({}));
        doc["meta"]["image"] = json!("hero.jpg");
        let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
        assert!(err.contains("not a PNG"), "{err}");
    }

    #[test]
    fn image_outside_the_folder_is_refused() {
        for image in ["../hero.png", "/abs/hero.png", "sub/../../hero.png", ""] {
            let (png, frames) = strip(1);
            let mut doc = aseprite(frames, json!({}));
            doc["meta"]["image"] = json!(image);
            let err = import(&doc, &files(png), &[]).unwrap_err().to_string();
            assert!(err.contains("meta.image"), "{image}: {err}");
        }
        // A file below the folder is fine.
        let (png, frames) = strip(1);
        let mut doc = aseprite(frames, json!({}));
        doc["meta"]["image"] = json!("./art/hero.png");
        let files = BTreeMap::from([("chars/art/hero.png", png)]);
        assert!(import(&doc, &files, &[]).is_ok());
    }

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
}
