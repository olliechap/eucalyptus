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
use std::path::{Component, Path};

use euc_asset_db::{ImporterMeta, SettingValue};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;

use crate::codec::{Reader, Writer};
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

/// A sprite sheet the engine owns: frames of one size on a grid, `directions` rows per clip,
/// clips stacked down the texture (REND-22's layout).
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteSheetIr {
    /// sRGB RGBA8, straight alpha, `texture_size` texels.
    pub rgba: Vec<u8>,
    pub texture_size: [u32; 2],
    pub frame: [u32; 2],
    /// 1, 2, 4, 8 or 16.
    pub directions: u32,
    /// REND-22's `DirectionOrder` fields: row 0's angle (radians from +x toward +y) and whether
    /// rows turn clockwise on screen.
    pub first: f32,
    pub clockwise: bool,
    pub anchor: [i32; 2],
    pub clips: Vec<ClipIr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipIr {
    pub name: String,
    /// Milliseconds each frame shows.
    pub durations_ms: Vec<u32>,
    pub mode: ClipMode,
    /// How many times it plays; `None` loops forever.
    pub repeat: Option<u32>,
    pub events: Vec<ClipEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipMode {
    Forward,
    Reverse,
    PingPong,
    PingPongReverse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipEvent {
    pub name: String,
    /// The frame (within the clip) the event lands on.
    pub frame: u32,
}

impl ClipIr {
    /// The frames in play order over one period of the loop, and how many steps the whole
    /// clip plays (`None` forever).
    fn steps(&self) -> (Vec<u32>, Option<u64>) {
        let n = self.durations_ms.len() as u32;
        if n == 0 {
            return (Vec::new(), Some(0));
        }
        let up: Vec<u32> = (0..n).collect();
        let down: Vec<u32> = (0..n).rev().collect();
        // A ping-pong turns without showing its end frames twice.
        let bounce = |a: &[u32], b: &[u32]| -> Vec<u32> {
            let mut out = a.to_vec();
            if n > 1 {
                out.extend_from_slice(&b[1..b.len() - 1]);
            }
            out
        };
        let period = match self.mode {
            ClipMode::Forward => up,
            ClipMode::Reverse => down,
            ClipMode::PingPong => bounce(&up, &down),
            ClipMode::PingPongReverse => bounce(&down, &up),
        };
        let total = self.repeat.map(|r| {
            let r = u64::from(r.max(1));
            match self.mode {
                ClipMode::Forward | ClipMode::Reverse => r * u64::from(n),
                ClipMode::PingPong | ClipMode::PingPongReverse => {
                    u64::from(n) + (r - 1) * u64::from(n - 1)
                }
            }
        });
        (period, total)
    }

    fn duration(&self, frame: u32) -> u64 {
        u64::from(self.durations_ms.get(frame as usize).copied().unwrap_or(0))
    }

    /// The frame shown `elapsed_ms` after the clip starts. Integer arithmetic only. A clip
    /// that has finished its repeats holds its last frame.
    pub fn frame_at(&self, elapsed_ms: u64) -> u32 {
        let (period, total) = self.steps();
        let Some(&first) = period.first() else {
            return 0;
        };
        let cycle: u64 = period.iter().map(|&f| self.duration(f)).sum();
        if let Some(total) = total {
            let whole = total / period.len() as u64;
            let rest = (total % period.len() as u64) as usize;
            let length = whole * cycle + period[..rest].iter().map(|&f| self.duration(f)).sum::<u64>();
            if elapsed_ms >= length {
                let last = (total.max(1) - 1) % period.len() as u64;
                return period[last as usize];
            }
        }
        if cycle == 0 {
            return first;
        }
        let mut t = elapsed_ms % cycle;
        for &frame in &period {
            let d = self.duration(frame);
            if t < d {
                return frame;
            }
            t -= d;
        }
        first
    }

    /// Events whose frame starts in `(from_ms, to_ms]`, in order, across loops.
    pub fn events_between(&self, from_ms: u64, to_ms: u64) -> Vec<&ClipEvent> {
        let mut out = Vec::new();
        let (period, total) = self.steps();
        if period.is_empty() || self.events.is_empty() || to_ms <= from_ms {
            return out;
        }
        let cycle: u64 = period.iter().map(|&f| self.duration(f)).sum();
        // Start at the loop that holds `from_ms`; a loop with no length has one start, at 0.
        let mut step: u64 = if cycle == 0 {
            0
        } else {
            from_ms / cycle * period.len() as u64
        };
        let mut start: u64 = if cycle == 0 { 0 } else { from_ms / cycle * cycle };
        loop {
            if total.is_some_and(|total| step >= total) || start > to_ms {
                break;
            }
            let frame = period[(step % period.len() as u64) as usize];
            if start > from_ms {
                out.extend(self.events.iter().filter(|e| e.frame == frame));
            }
            let d = self.duration(frame);
            if cycle == 0 && step + 1 >= period.len() as u64 {
                break;
            }
            start += d;
            step += 1;
        }
        out
    }
}

impl SpriteSheetIr {
    /// The cooked form: `MSPR` version 1, the fields in a fixed little-endian layout (floats as
    /// their bits), then the RGBA bytes as they are. The package compresses its blocks, so the
    /// record does not.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(b"MSPR", 1);
        w.u32(self.texture_size[0]);
        w.u32(self.texture_size[1]);
        w.u32(self.frame[0]);
        w.u32(self.frame[1]);
        w.u32(self.directions);
        w.u32(self.first.to_bits());
        w.bool(self.clockwise);
        w.u32(self.anchor[0] as u32);
        w.u32(self.anchor[1] as u32);
        w.len(self.clips.len());
        for clip in &self.clips {
            w.str(&clip.name);
            w.len(clip.durations_ms.len());
            for &d in &clip.durations_ms {
                w.u32(d);
            }
            w.u8(match clip.mode {
                ClipMode::Forward => 0,
                ClipMode::Reverse => 1,
                ClipMode::PingPong => 2,
                ClipMode::PingPongReverse => 3,
            });
            w.u32(clip.repeat.map_or(0, |r| r.max(1)));
            w.len(clip.events.len());
            for event in &clip.events {
                w.str(&event.name);
                w.u32(event.frame);
            }
        }
        w.blob(&self.rgba);
        w.finish()
    }

    /// Reads [`SpriteSheetIr::encode`]'s bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, AssetError> {
        let (mut r, _) = Reader::with_magic(bytes, b"MSPR", 1, "sprite sheet")?;
        let texture_size = [r.u32()?, r.u32()?];
        let frame = [r.u32()?, r.u32()?];
        let directions = r.u32()?;
        let first = f32::from_bits(r.u32()?);
        let clockwise = r.bool()?;
        let anchor = [r.u32()? as i32, r.u32()? as i32];
        let n = r.len(17)?;
        let mut clips = Vec::with_capacity(n);
        for _ in 0..n {
            let name = r.str()?;
            let frames = r.len(4)?;
            let mut durations_ms = Vec::with_capacity(frames);
            for _ in 0..frames {
                durations_ms.push(r.u32()?);
            }
            let mode = match r.u8()? {
                0 => ClipMode::Forward,
                1 => ClipMode::Reverse,
                2 => ClipMode::PingPong,
                3 => ClipMode::PingPongReverse,
                _ => return Err(r.err("bad clip mode")),
            };
            let repeat = Some(r.u32()?).filter(|&r| r > 0);
            let count = r.len(8)?;
            let mut events = Vec::with_capacity(count);
            for _ in 0..count {
                events.push(ClipEvent {
                    name: r.str()?,
                    frame: r.u32()?,
                });
            }
            clips.push(ClipIr {
                name,
                durations_ms,
                mode,
                repeat,
                events,
            });
        }
        let rgba = r.blob()?;
        r.end()?;
        let need = u64::from(texture_size[0]) * u64::from(texture_size[1]) * 4;
        if rgba.len() as u64 != need {
            return Err(AssetError::Format(format!(
                "sprite sheet: a {}x{} texture needs {need} bytes, got {}",
                texture_size[0],
                texture_size[1],
                rgba.len()
            )));
        }
        Ok(Self {
            rgba,
            texture_size,
            frame,
            directions,
            first,
            clockwise,
            anchor,
            clips,
        })
    }
}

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
                    out.first = value
                        .as_f64()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| bad(key, value))? as f32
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
            format!(
                "{} bytes is more than {MAX_SHEET_JSON_BYTES}",
                json.len()
            ),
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

    // Clips, in the order their tags first appear.
    let mut warnings = Vec::new();
    let tags = doc.meta.frame_tags.unwrap_or_default();
    let mut gathered: Vec<ClipRows> = Vec::new();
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
                let row: u32 = row.parse().map_err(|_| {
                    sheet_error(path, format!("tag {:?}: bad direction row", tag.name))
                })?;
                (name.to_string(), row)
            }
            _ => (tag.name.clone(), 0),
        };
        let at = match gathered.iter().position(|c| c.name == name) {
            Some(at) => at,
            None => {
                gathered.push(ClipRows {
                    name: name.clone(),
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
    // (clip, rows of frame indices) for each clip.
    let mut clips: Vec<(ClipIr, Vec<Vec<usize>>)> = Vec::new();
    if tags.is_empty() {
        if directions != 1 {
            return Err(sheet_error(
                path,
                format!("{directions} directions need frame tags naming the rows"),
            ));
        }
        clips.push((
            ClipIr {
                name: "default".into(),
                durations_ms: frames.iter().map(|f| f.duration).collect(),
                mode: ClipMode::Forward,
                repeat: None,
                events: Vec::new(),
            },
            vec![(0..frames.len()).collect()],
        ));
    } else {
        let mut used = vec![false; frames.len()];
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
                rows.push((tag.from as usize..=tag.to as usize).collect::<Vec<_>>());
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
            let count = rows[0].len();
            if rows.iter().any(|r| r.len() != count) {
                return Err(sheet_error(
                    path,
                    format!("clip {:?}'s rows have different frame counts", clip.name),
                ));
            }
            for &i in rows.iter().flatten() {
                used[i] = true;
            }
            let tag = clip.rows[&0];
            let clip_ir = ClipIr {
                name: clip.name.clone(),
                durations_ms: rows[0].iter().map(|&i| frames[i].duration).collect(),
                mode: clip_mode(path, tag)?,
                repeat: clip_repeat(path, tag)?,
                events: clip_events(path, tag, count as u32)?,
            };
            clips.push((clip_ir, rows));
        }
        let left = used.iter().filter(|&&u| !u).count();
        if left > 0 {
            warnings.push(format!(
                "sprite sheet {path}: {left} frames outside every tag are left out"
            ));
        }
    }

    // Sizes, before anything large is allocated.
    let columns = clips
        .iter()
        .map(|(_, rows)| rows[0].len() as u64)
        .max()
        .unwrap_or(1)
        .max(1);
    let rows = clips.len() as u64 * u64::from(directions);
    let (tw, th) = (columns * u64::from(fw), rows * u64::from(fh));
    if tw > u64::from(MAX_SHEET_SIDE) || th > u64::from(MAX_SHEET_SIDE) || tw * th > MAX_IMAGE_PIXELS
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
    if tw * th > (source_pixels * SHEET_GROWTH).max(SHEET_PIXEL_FLOOR) {
        return Err(sheet_error(
            path,
            format!(
                "the regridded sheet would be {tw}x{th}, more than {SHEET_GROWTH} times its \
                 {}x{} image",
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
                format!("frame {i} lies outside the {}x{} image", texture.width, texture.height),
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
            for (column, &i) in row.iter().enumerate() {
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
            [
                key.bounds.x as i32 + pivot.x,
                key.bounds.y as i32 + pivot.y,
            ]
        })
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
