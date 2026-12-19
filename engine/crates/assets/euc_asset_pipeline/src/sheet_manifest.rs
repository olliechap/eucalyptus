//! The engine's own sprite sheet manifest, `.msheet` (APIPE-18): a RON file that names its PNG
//! and holds the layout (a grid or a frame table), directions, facing, anchors and clips. It
//! imports to the same [`SpriteSheetIr`] as an Aseprite export, so it cooks to the same `MSPR`
//! record and loads through the same `Content::sprite_sheet`. Agents, the studio, packers and
//! any other pixel-art tool write it; the engine needs no importer per tool.
//!
//! ```ron
//! (
//!     format: 1,
//!     image: "blob.png",
//!     directions: 2,
//!     layout: Table(
//!         anchor: (8, 16),
//!         frames: [
//!             (rect: (0, 0, 16, 16)),
//!             (rect: (16, 0, 12, 14), offset: (2, 2)),
//!         ],
//!     ),
//!     clips: [
//!         (name: "idle", durations_ms: [100], runs: [[0], [1]]),
//!     ],
//! )
//! ```
//!
//! Left out: `directions` is 1; `facing` is `(first: Down, clockwise: false)` (REND-22's
//! `DOWN_CCW`); a clip's `mode` is `Forward`, its `repeat` loops forever and it has no events; a
//! grid's anchor and a table frame's anchor are the frame's bottom centre. A table frame's
//! anchor is its own `anchor`, else the sheet's `anchor` moved back by the frame's `offset` (its
//! trim offset in the untrimmed frame), else the sheet's `anchor`. A grid's clips have no `runs`:
//! clip `c` facing `d` is row `c * directions + d`. A table's clips have one run of frame
//! indices per direction. `Some(..)` may be left out of optional fields (`implicit_some`).
//!
//! Format 2 (APIPE-54) adds `marks`, named boxes and points on frames, in any order:
//! `marks: [(frame: 1, name: "hurt", rect: (-4, -14, 8, 14)), (frame: 1, name: "muzzle",
//! point: (6, -9))]`. Each has a `rect` (x, y, width, height) or a `point` (x, y), in pixels
//! from the frame's anchor, x right and y down; `frame` is a table index, or a grid's cell
//! `(clip * directions + direction) * columns + column`. A name is 1 to 64 bytes and unique on
//! its frame. Format 1 files still read, and a manifest with no marks is written as format 1.
//!
//! Reading is in steps, each refusing with the file named: the size, then `format` (a missing,
//! zero or newer format is refused before anything else is read), then the whole file with
//! unknown fields refused and every list bounded as it is read, then the fields, then the image
//! path (the Aseprite importer's rule and messages), and only then the image.

use euc_asset_db::ImporterMeta;
use ron::extensions::Extensions;
use ron::ser::PrettyConfig;
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};

use crate::sprite_sheet::{
    capped, image_path, read_sheet_image, sheet_error, DIRECTIONS, MAX_SHEET_ANCHOR,
    MAX_SHEET_FRAMES, MAX_SHEET_SIDE,
};
use crate::{
    import_sprite_sheet, AssetError, AssetFormat, ClipEvent, ClipIr, ClipMode, MarkShape,
    SheetFrame, SheetLayout, SheetMark, SpriteSheetIr, MAX_SHEET_MARKS, MAX_SHEET_RUN_ENTRIES,
};
use euc_asset_format::check_sheet_marks;

/// The manifest format this engine reads and writes.
pub const SHEET_MANIFEST_FORMAT: u32 = 2;
/// The format a manifest with no marks is written in, which every reader since APIPE-18 reads.
const PLAIN_MANIFEST_FORMAT: u32 = 1;
/// The manifest importer's version; a change re-cooks every `.msheet` and no other source.
pub const MSHEET_IMPORTER_VERSION: u32 = 2;
/// The largest manifest read.
pub const MAX_SHEET_MANIFEST_BYTES: usize = 16 << 20;
/// The most clips a manifest lists.
const MAX_MANIFEST_CLIPS: usize = MAX_SHEET_FRAMES;
/// The most events one clip lists.
const MAX_MANIFEST_EVENTS: usize = MAX_SHEET_FRAMES;

/// An `.msheet` file. Fields are written in this order, with what a reader would fill in left
/// out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetManifest {
    pub format: u32,
    /// The PNG, relative to the manifest's folder: a file in it or below.
    pub image: String,
    /// 1, 2, 4, 8 or 16.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub directions: u32,
    #[serde(default, skip_serializing_if = "Facing::is_default")]
    pub facing: Facing,
    pub layout: ManifestLayout,
    #[serde(deserialize_with = "bounded_clips")]
    pub clips: Vec<ManifestClip>,
    /// Named boxes and points on frames (format 2).
    #[serde(
        default,
        deserialize_with = "bounded_marks",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub marks: Vec<ManifestMark>,
}

/// A named box or point on a frame: exactly one of `rect` and `point`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestMark {
    /// A table index, or a grid cell.
    pub frame: u32,
    pub name: String,
    /// x, y, width and height from the frame's anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<(i32, i32, u32, u32)>,
    /// x and y from the frame's anchor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<[i32; 2]>,
}

/// Which way direction 0 faces and which way the next turn, as REND-22's `DirectionOrder`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facing {
    #[serde(default, skip_serializing_if = "FirstFacing::is_down")]
    pub first: FirstFacing,
    /// Whether each next direction turns clockwise as seen.
    #[serde(default, skip_serializing_if = "is_false")]
    pub clockwise: bool,
}

/// Direction 0's facing: a named one, or radians from +x toward +y (y down).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum FirstFacing {
    Right,
    #[default]
    Down,
    Left,
    Up,
    Radians(f32),
}

/// Where the frames are in the image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ManifestLayout {
    /// Frames of one size from the top-left, a row per clip and direction.
    Grid {
        frame: [u32; 2],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor: Option<[i32; 2]>,
    },
    /// A frame table, as a packer writes it.
    Table {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        anchor: Option<[i32; 2]>,
        #[serde(deserialize_with = "bounded_frames")]
        frames: Vec<ManifestFrame>,
    },
}

/// One table frame: x, y, width and height in the image, and where its anchor is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFrame {
    pub rect: [u32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<[i32; 2]>,
    /// Where the rect's top-left sits in the untrimmed frame; needs the sheet's `anchor`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[i32; 2]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestClip {
    pub name: String,
    #[serde(deserialize_with = "bounded_durations")]
    pub durations_ms: Vec<u32>,
    #[serde(default, skip_serializing_if = "ManifestMode::is_forward")]
    pub mode: ManifestMode,
    /// How many times it plays; `None` loops forever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<u32>,
    /// A table's runs: one list of frame indices per direction. A grid's clips have none.
    #[serde(
        default,
        deserialize_with = "bounded_runs",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub runs: Vec<Vec<u32>>,
    #[serde(
        default,
        deserialize_with = "bounded_events",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub events: Vec<ManifestEvent>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ManifestMode {
    #[default]
    Forward,
    Reverse,
    PingPong,
    PingPongReverse,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestEvent {
    pub name: String,
    /// The frame, within the clip, the event lands on.
    pub frame: u32,
}

fn one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Default for Facing {
    fn default() -> Self {
        Self {
            first: FirstFacing::Down,
            clockwise: false,
        }
    }
}

impl Facing {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl FirstFacing {
    fn is_down(&self) -> bool {
        *self == FirstFacing::Down
    }

    /// The angle, as `SpriteSheetIr::first`.
    pub fn radians(self) -> f32 {
        use std::f32::consts::{FRAC_PI_2, PI};
        match self {
            FirstFacing::Right => 0.0,
            FirstFacing::Down => FRAC_PI_2,
            FirstFacing::Left => PI,
            FirstFacing::Up => PI + FRAC_PI_2,
            FirstFacing::Radians(r) => r,
        }
    }

    /// The named facing with exactly this angle, else the angle.
    pub fn of(radians: f32) -> Self {
        [
            FirstFacing::Right,
            FirstFacing::Down,
            FirstFacing::Left,
            FirstFacing::Up,
        ]
        .into_iter()
        .find(|named| named.radians().to_bits() == radians.to_bits())
        .unwrap_or(FirstFacing::Radians(radians))
    }
}

impl ManifestMode {
    fn is_forward(&self) -> bool {
        *self == ManifestMode::Forward
    }
}

impl From<ManifestMode> for ClipMode {
    fn from(mode: ManifestMode) -> Self {
        match mode {
            ManifestMode::Forward => ClipMode::Forward,
            ManifestMode::Reverse => ClipMode::Reverse,
            ManifestMode::PingPong => ClipMode::PingPong,
            ManifestMode::PingPongReverse => ClipMode::PingPongReverse,
        }
    }
}

impl From<ClipMode> for ManifestMode {
    fn from(mode: ClipMode) -> Self {
        match mode {
            ClipMode::Forward => ManifestMode::Forward,
            ClipMode::Reverse => ManifestMode::Reverse,
            ClipMode::PingPong => ManifestMode::PingPong,
            ClipMode::PingPongReverse => ManifestMode::PingPongReverse,
        }
    }
}

fn bounded_clips<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ManifestClip>, D::Error> {
    capped(d, MAX_MANIFEST_CLIPS, "clips")
}

fn bounded_frames<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ManifestFrame>, D::Error> {
    capped(d, MAX_SHEET_FRAMES, "frames")
}

fn bounded_durations<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u32>, D::Error> {
    capped(d, MAX_SHEET_RUN_ENTRIES, "durations in a clip")
}

fn bounded_marks<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ManifestMark>, D::Error> {
    capped(d, MAX_SHEET_MARKS, "marks")
}

fn bounded_events<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<ManifestEvent>, D::Error> {
    capped(d, MAX_MANIFEST_EVENTS, "events in a clip")
}

/// One run, bounded as it is read.
struct Run(Vec<u32>);

impl<'de> Deserialize<'de> for Run {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        capped(d, MAX_SHEET_RUN_ENTRIES, "frames in a run").map(Run)
    }
}

fn bounded_runs<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<u32>>, D::Error> {
    let runs: Vec<Run> = capped(
        d,
        DIRECTIONS[DIRECTIONS.len() - 1] as usize,
        "runs in a clip",
    )?;
    Ok(runs.into_iter().map(|run| run.0).collect())
}

/// The first step past the size: only `format`, with everything else skipped unkept.
#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    format: Option<u32>,
}

fn options() -> ron::Options {
    ron::Options::default().with_default_extension(Extensions::IMPLICIT_SOME)
}

/// A frame's bottom centre, the anchor a reader gives a frame with none.
fn bottom_centre(w: u32, h: u32) -> [i64; 2] {
    [i64::from(w / 2), i64::from(h)]
}

/// `[x, y]` as an anchor within [`MAX_SHEET_ANCHOR`].
fn anchor_in_range(at: [i64; 2]) -> Option<[i32; 2]> {
    let one = |v: i64| {
        i32::try_from(v)
            .ok()
            .filter(|v| v.unsigned_abs() <= MAX_SHEET_ANCHOR as u32)
    };
    Some([one(at[0])?, one(at[1])?])
}

impl SheetManifest {
    /// Parses and checks everything that needs no image, naming `path`: the size, `format`,
    /// the fields (unknown ones refused, every list bounded as it is read), the field rules and
    /// the image path.
    pub fn from_ron(path: &str, text: &[u8]) -> Result<Self, AssetError> {
        if text.len() > MAX_SHEET_MANIFEST_BYTES {
            return Err(sheet_error(
                path,
                format!(
                    "{} bytes is more than {MAX_SHEET_MANIFEST_BYTES}",
                    text.len()
                ),
            ));
        }
        let text =
            std::str::from_utf8(text).map_err(|e| sheet_error(path, format!("not UTF-8: {e}")))?;
        let probe: Probe = options().from_str(text).map_err(|e| sheet_error(path, e))?;
        match probe.format {
            None => {
                return Err(sheet_error(
                    path,
                    format!("no format; an .msheet starts with format: {SHEET_MANIFEST_FORMAT}"),
                ))
            }
            Some(n) if n == 0 || n > SHEET_MANIFEST_FORMAT => {
                return Err(sheet_error(
                    path,
                    format!(
                        "format {n} is not one this engine reads; it reads formats \
                         {PLAIN_MANIFEST_FORMAT} and {SHEET_MANIFEST_FORMAT}"
                    ),
                ))
            }
            Some(_) => {}
        }
        let manifest: SheetManifest = options().from_str(text).map_err(|e| sheet_error(path, e))?;
        manifest.check(path)?;
        Ok(manifest)
    }

    /// The field rules (all but those that need the image), naming `path`.
    fn check(&self, path: &str) -> Result<(), AssetError> {
        let bad = |why: String| Err(sheet_error(path, why));
        if !DIRECTIONS.contains(&self.directions) {
            return bad(format!(
                "{} directions; a sheet has 1, 2, 4, 8 or 16",
                self.directions
            ));
        }
        if !self.facing.first.radians().is_finite() {
            return bad("facing.first is not a finite angle".into());
        }
        if self.clips.is_empty() {
            return bad("a sprite sheet needs at least one clip".into());
        }
        // Sorted, not a set: the reader holds no map, and the first name repeated in file order
        // is the one named.
        let mut names: Vec<(&str, usize)> = self
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.name.is_empty())
            .map(|(i, c)| (c.name.as_str(), i))
            .collect();
        names.sort_unstable();
        if let Some(twice) = names
            .windows(2)
            .filter(|w| w[0].0 == w[1].0)
            .map(|w| w[1].1)
            .min()
        {
            return bad(format!("two clips are named {:?}", self.clips[twice].name));
        }
        let mut entries = 0u64;
        for clip in &self.clips {
            let name = &clip.name;
            if clip.durations_ms.is_empty() {
                return bad(format!("clip {name:?} has no durations_ms"));
            }
            if let Some(i) = clip.durations_ms.iter().position(|&d| d == 0) {
                return bad(format!("clip {name:?}'s frame {i} lasts 0 ms"));
            }
            if clip.repeat == Some(0) {
                return bad(format!(
                    "clip {name:?} repeats 0 times; leave repeat out to loop forever"
                ));
            }
            let count = clip.durations_ms.len();
            if let Some(event) = clip.events.iter().find(|e| e.frame as usize >= count) {
                return bad(format!(
                    "clip {name:?}'s event {:?} is on frame {}, past its {count} frames",
                    event.name, event.frame
                ));
            }
            entries += count as u64 * u64::from(self.directions);
        }
        if entries > MAX_SHEET_RUN_ENTRIES as u64 {
            return bad(format!(
                "the clips' runs list more than {MAX_SHEET_RUN_ENTRIES} frames"
            ));
        }
        match &self.layout {
            ManifestLayout::Grid { frame, anchor } => {
                if frame.contains(&0) || frame.iter().any(|&s| s > MAX_SHEET_SIDE) {
                    return bad(format!(
                        "grid frames of {}x{} are empty or larger than {MAX_SHEET_SIDE} a side",
                        frame[0], frame[1]
                    ));
                }
                if let Some(a) = anchor
                    && anchor_in_range([i64::from(a[0]), i64::from(a[1])]).is_none()
                {
                    return bad(format!(
                        "the anchor {a:?} is past {MAX_SHEET_ANCHOR} pixels"
                    ));
                }
                if let Some(clip) = self.clips.iter().find(|c| !c.runs.is_empty()) {
                    return bad(format!(
                        "clip {:?} has runs, but a grid's clips are its rows; runs are for a \
                         Table",
                        clip.name
                    ));
                }
            }
            ManifestLayout::Table { anchor, frames } => {
                for (i, frame) in frames.iter().enumerate() {
                    if frame.anchor.is_some() && frame.offset.is_some() {
                        return bad(format!(
                            "frame {i} has both an anchor and an offset; give one"
                        ));
                    }
                    if frame.offset.is_some() && anchor.is_none() {
                        return bad(format!(
                            "frame {i} has an offset but the table has no anchor to move"
                        ));
                    }
                    self.frame_anchor(*anchor, frame).ok_or_else(|| {
                        sheet_error(
                            path,
                            format!("frame {i}'s anchor is past {MAX_SHEET_ANCHOR} pixels"),
                        )
                    })?;
                }
                let count = frames.len();
                for clip in &self.clips {
                    let name = &clip.name;
                    if clip.runs.len() != self.directions as usize {
                        return bad(format!(
                            "clip {name:?} has {} runs of frames, not one for each of {} \
                             directions",
                            clip.runs.len(),
                            self.directions
                        ));
                    }
                    for (d, run) in clip.runs.iter().enumerate() {
                        if run.len() != clip.durations_ms.len() {
                            return bad(format!(
                                "clip {name:?} has {} frames facing {d} but {} durations",
                                run.len(),
                                clip.durations_ms.len()
                            ));
                        }
                        if let Some(index) = run.iter().find(|&&f| f as usize >= count) {
                            return bad(format!(
                                "clip {name:?} names frame {index}, but the table has {count}"
                            ));
                        }
                    }
                }
            }
        }
        if !self.marks.is_empty() && self.format < SHEET_MANIFEST_FORMAT {
            return bad(format!(
                "marks need format: {SHEET_MANIFEST_FORMAT}; this file is format {}",
                self.format
            ));
        }
        self.sheet_marks(path)?;
        image_path(path, "image", &self.image)?;
        Ok(())
    }

    /// The marks as the record holds them, sorted by frame and name and checked as the record
    /// checks them. A grid's cells are checked against the image when the sheet is made.
    fn sheet_marks(&self, path: &str) -> Result<Vec<SheetMark>, AssetError> {
        let mut marks = Vec::with_capacity(self.marks.len());
        for mark in &self.marks {
            let shape = match (mark.rect, mark.point) {
                (Some((x, y, w, h)), None) => MarkShape::Rect {
                    at: [x, y],
                    size: [w, h],
                },
                (None, Some(at)) => MarkShape::Point(at),
                _ => {
                    return Err(sheet_error(
                        path,
                        format!(
                            "mark {:?} on frame {} needs one of rect and point",
                            mark.name, mark.frame
                        ),
                    ))
                }
            };
            marks.push(SheetMark {
                frame: mark.frame,
                name: mark.name.clone(),
                shape,
            });
        }
        marks.sort_by(|a, b| (a.frame, a.name.as_bytes()).cmp(&(b.frame, b.name.as_bytes())));
        let frames = match &self.layout {
            ManifestLayout::Table { frames, .. } => frames.len() as u64,
            ManifestLayout::Grid { .. } => u64::MAX,
        };
        check_sheet_marks(&marks, frames).map_err(|why| sheet_error(path, why))?;
        Ok(marks)
    }

    /// A table frame's anchor: its own, else the sheet's moved back by its offset, else the
    /// sheet's, else its bottom centre. `None` past [`MAX_SHEET_ANCHOR`].
    fn frame_anchor(&self, sheet: Option<[i32; 2]>, frame: &ManifestFrame) -> Option<[i32; 2]> {
        let wide = |a: [i32; 2]| [i64::from(a[0]), i64::from(a[1])];
        let at = match (frame.anchor, sheet, frame.offset) {
            (Some(own), _, _) => wide(own),
            (None, Some(sheet), Some(offset)) => {
                let [sx, sy] = wide(sheet);
                let [ox, oy] = wide(offset);
                [sx - ox, sy - oy]
            }
            (None, Some(sheet), None) => wide(sheet),
            (None, None, _) => bottom_centre(frame.rect[2], frame.rect[3]),
        };
        anchor_in_range(at)
    }

    /// The canonical text: fields in a fixed order, what a reader fills in left out, one
    /// pretty layout.
    pub fn to_ron(&self) -> String {
        let config = PrettyConfig::new()
            .indentor("    ".to_string())
            .new_line("\n".to_string())
            .separate_tuple_members(false)
            .compact_arrays(false)
            .depth_limit(3);
        let mut text = options()
            .to_string_pretty(self, config)
            .expect("a manifest always serialises");
        text.push('\n');
        text
    }

    /// Any sheet as a manifest naming `image`. Anchors are written only where they differ from
    /// what the reader would give; table runs are kept as they are.
    pub fn from_ir(ir: &SpriteSheetIr, image: &str) -> Self {
        let narrow = |a: [i64; 2]| [a[0] as i32, a[1] as i32];
        let layout = match &ir.layout {
            SheetLayout::Grid { frame, anchor } => ManifestLayout::Grid {
                frame: *frame,
                anchor: (*anchor != narrow(bottom_centre(frame[0], frame[1]))).then_some(*anchor),
            },
            SheetLayout::Table { frames, .. } => ManifestLayout::Table {
                anchor: None,
                frames: frames
                    .iter()
                    .map(|f| {
                        let fallback = bottom_centre(f.rect[2], f.rect[3]);
                        let own = [i64::from(f.anchor[0]), i64::from(f.anchor[1])];
                        ManifestFrame {
                            rect: f.rect,
                            anchor: (own != fallback).then_some(f.anchor),
                            offset: None,
                        }
                    })
                    .collect(),
            },
        };
        let runs: Vec<Vec<Vec<u32>>> = match &ir.layout {
            SheetLayout::Table { runs, .. } => runs.clone(),
            SheetLayout::Grid { .. } => Vec::new(),
        };
        SheetManifest {
            format: if ir.marks.is_empty() {
                PLAIN_MANIFEST_FORMAT
            } else {
                SHEET_MANIFEST_FORMAT
            },
            image: image.to_string(),
            directions: ir.directions,
            facing: Facing {
                first: FirstFacing::of(ir.first),
                clockwise: ir.clockwise,
            },
            layout,
            clips: ir
                .clips
                .iter()
                .enumerate()
                .map(|(i, clip)| ManifestClip {
                    name: clip.name.clone(),
                    durations_ms: clip.durations_ms.clone(),
                    mode: clip.mode.into(),
                    repeat: clip.repeat,
                    runs: runs.get(i).cloned().unwrap_or_default(),
                    events: clip
                        .events
                        .iter()
                        .map(|e| ManifestEvent {
                            name: e.name.clone(),
                            frame: e.frame,
                        })
                        .collect(),
                })
                .collect(),
            marks: ir
                .marks
                .iter()
                .map(|m| ManifestMark {
                    frame: m.frame,
                    name: m.name.clone(),
                    rect: match m.shape {
                        MarkShape::Rect { at, size } => Some((at[0], at[1], size[0], size[1])),
                        MarkShape::Point(_) => None,
                    },
                    point: match m.shape {
                        MarkShape::Point(at) => Some(at),
                        MarkShape::Rect { .. } => None,
                    },
                })
                .collect(),
        }
    }
}

/// Imports an `.msheet` at `path` (relative to the content root), reading its PNG through
/// `read`. Returns the sheet and its warnings.
pub fn import_sheet_manifest(
    path: &str,
    text: &[u8],
    importer: Option<&ImporterMeta>,
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, AssetError>,
) -> Result<(SpriteSheetIr, Vec<String>), AssetError> {
    let manifest = SheetManifest::from_ron(path, text)?;
    let marks = manifest.sheet_marks(path)?;
    let mut warnings = Vec::new();
    if let Some(importer) = importer {
        for key in importer.settings.keys() {
            warnings.push(format!(
                "sprite sheet {path}: the .meta setting {key} is ignored; an .msheet holds \
                 its own directions, facing and anchors"
            ));
        }
    }
    let image = image_path(path, "image", &manifest.image)?;
    let (rgba, [tw, th]) = read_sheet_image(path, &image, read)?;
    let layout = match &manifest.layout {
        ManifestLayout::Grid { frame, anchor } => {
            let [fw, fh] = *frame;
            let columns = tw / fw;
            let rows = u64::from(th / fh);
            let need = manifest.clips.len() as u64 * u64::from(manifest.directions);
            if columns == 0 || rows < need {
                return Err(sheet_error(
                    path,
                    format!(
                        "the {fw}x{fh} grid needs {need} rows, but {image} ({tw}x{th}) holds \
                         {rows} rows of {columns} columns"
                    ),
                ));
            }
            let fallback = bottom_centre(fw, fh);
            SheetLayout::Grid {
                frame: *frame,
                anchor: anchor.unwrap_or([fallback[0] as i32, fallback[1] as i32]),
            }
        }
        ManifestLayout::Table { anchor, frames } => {
            let table = frames
                .iter()
                .map(|f| {
                    // Checked by `from_ron`.
                    let at = manifest.frame_anchor(*anchor, f).unwrap_or_default();
                    SheetFrame::new(f.rect, at)
                })
                .collect();
            let mut used = vec![false; frames.len()];
            for index in manifest.clips.iter().flat_map(|c| c.runs.iter().flatten()) {
                used[*index as usize] = true;
            }
            let unused = used.iter().filter(|u| !**u).count();
            if unused > 0 {
                warnings.push(format!(
                    "sprite sheet {path}: {unused} table frames no clip plays"
                ));
            }
            SheetLayout::Table {
                frames: table,
                runs: manifest.clips.iter().map(|c| c.runs.clone()).collect(),
            }
        }
    };
    let sheet = SpriteSheetIr {
        rgba,
        texture_size: [tw, th],
        directions: manifest.directions,
        first: manifest.facing.first.radians(),
        clockwise: manifest.facing.clockwise,
        layout,
        clips: manifest
            .clips
            .into_iter()
            .map(|clip| ClipIr {
                name: clip.name,
                durations_ms: clip.durations_ms,
                mode: clip.mode.into(),
                repeat: clip.repeat,
                events: clip
                    .events
                    .into_iter()
                    .map(|e| ClipEvent {
                        name: e.name,
                        frame: e.frame,
                    })
                    .collect(),
            })
            .collect(),
        marks,
    };
    sheet.check().map_err(|e| {
        let why = e.to_string();
        sheet_error(path, why.strip_prefix("sprite sheet: ").unwrap_or(&why))
    })?;
    Ok((sheet, warnings))
}

/// Imports a sheet by its format: an `.msheet` manifest or an Aseprite `.sheet.json`. The cook
/// and `Content::sprite_sheet` both call it, so a folder and a package read a sheet alike.
pub(crate) fn import_sheet(
    path: &str,
    bytes: &[u8],
    importer: Option<&ImporterMeta>,
    read: &mut dyn FnMut(&str) -> Result<Vec<u8>, AssetError>,
) -> Result<(SpriteSheetIr, Vec<String>), AssetError> {
    if AssetFormat::of(std::path::Path::new(path)) == Some(AssetFormat::SheetManifest) {
        import_sheet_manifest(path, bytes, importer, read)
    } else {
        import_sprite_sheet(path, bytes, importer, read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(import)]
    use euc_reflect::settings::SettingValue;

    const PATH: &str = "chars/blob.msheet";

    /// A table sheet with two directions: a whole frame, a trimmed frame placed by its offset,
    /// a frame with its own anchor, and a frame no clip plays.
    const BLOB: &str = r#"(
    format: 1,
    image: "blob.png",
    directions: 2,
    facing: (
        first: Right,
        clockwise: true,
    ),
    layout: Table(
        anchor: (8, 16),
        frames: [
            (rect: (0, 0, 16, 16)),
            (rect: (16, 0, 12, 14), offset: (2, 2)),
            (rect: (28, 0, 4, 4), anchor: (2, 9)),
            (rect: (0, 16, 2, 2)),
        ],
    ),
    clips: [
        (
            name: "idle",
            durations_ms: [100],
            runs: [[0], [1]],
        ),
        (
            name: "hop",
            durations_ms: [80, 120],
            mode: PingPong,
            repeat: 3,
            runs: [[0, 1], [1, 2]],
            events: [(name: "land", frame: 1)],
        ),
    ],
)
"#;

    /// A grid sheet with every default left out but a frame size.
    const WALK: &str = r#"(
    format: 1,
    image: "walk.png",
    layout: Grid(
        frame: (4, 8),
    ),
    clips: [
        (
            name: "walk",
            durations_ms: [100, 100, 150],
        ),
        (
            name: "wave",
            durations_ms: [60],
            mode: Reverse,
        ),
    ],
)
"#;

    /// `text` with `from` replaced by `to`, which must be in it.
    fn with(text: &str, from: &str, to: &str) -> String {
        assert!(text.contains(from), "{from}");
        text.replacen(from, to, 1)
    }

    /// The error a manifest is refused with before its image is read.
    fn refused(text: &str) -> String {
        let error = import_sheet_manifest(PATH, text.as_bytes(), None, &mut |rel| {
            panic!("{rel} is read, but the manifest should be refused before its image")
        })
        .unwrap_err()
        .to_string();
        assert!(error.contains(PATH), "{error}");
        error
    }

    /// A `w` x `h` image whose texel (x, y) has red x and green y.
    #[cfg(import)]
    fn image(w: u32, h: u32) -> Vec<u8> {
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i % w) as u8, (i / w) as u8, 7, 255])
            .collect();
        crate::encode_png(w, h, &rgba).unwrap()
    }

    #[cfg(import)]
    fn import(
        path: &str,
        text: &str,
        png: &[u8],
        importer: Option<&ImporterMeta>,
    ) -> Result<(SpriteSheetIr, Vec<String>), AssetError> {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        import_sheet_manifest(path, text.as_bytes(), importer, &mut |rel| {
            let (rel_dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
            assert_eq!(rel_dir, dir);
            assert!(name.ends_with(".png"), "{rel}");
            Ok(png.to_vec())
        })
    }

    #[cfg(import)]
    #[test]
    fn msheet_table_imports_to_the_ir() {
        let (sheet, warnings) = import(PATH, BLOB, &image(32, 18), None).unwrap();
        assert_eq!(sheet.texture_size, [32, 18]);
        assert_eq!(sheet.rgba.len(), 32 * 18 * 4);
        assert_eq!(&sheet.rgba[(17 * 32 + 5) * 4..][..4], &[5, 17, 7, 255]);
        assert_eq!(sheet.directions, 2);
        assert_eq!((sheet.first, sheet.clockwise), (0.0, true));
        assert_eq!(
            sheet.layout,
            SheetLayout::Table {
                frames: vec![
                    SheetFrame::new([0, 0, 16, 16], [8, 16]),
                    SheetFrame::new([16, 0, 12, 14], [6, 14]),
                    SheetFrame::new([28, 0, 4, 4], [2, 9]),
                    SheetFrame::new([0, 16, 2, 2], [8, 16]),
                ],
                runs: vec![vec![vec![0], vec![1]], vec![vec![0, 1], vec![1, 2]]],
            }
        );
        assert_eq!(
            sheet.clips,
            vec![
                ClipIr {
                    name: "idle".into(),
                    durations_ms: vec![100],
                    mode: ClipMode::Forward,
                    repeat: None,
                    events: Vec::new(),
                },
                ClipIr {
                    name: "hop".into(),
                    durations_ms: vec![80, 120],
                    mode: ClipMode::PingPong,
                    repeat: Some(3),
                    events: vec![ClipEvent {
                        name: "land".into(),
                        frame: 1,
                    }],
                },
            ]
        );
        assert_eq!(
            warnings,
            vec![format!("sprite sheet {PATH}: 1 table frames no clip plays")]
        );
    }

    #[cfg(import)]
    #[test]
    fn msheet_grid_imports_to_the_ir() {
        let (sheet, warnings) = import("chars/walk.msheet", WALK, &image(12, 16), None).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(sheet.texture_size, [12, 16]);
        assert_eq!(
            sheet.layout,
            SheetLayout::Grid {
                frame: [4, 8],
                anchor: [2, 8],
            }
        );
        assert_eq!(sheet.clips.len(), 2);
        assert_eq!(sheet.clips[1].mode, ClipMode::Reverse);
        assert_eq!(sheet.clips[0].durations_ms, vec![100, 100, 150]);
    }

    #[test]
    fn defaults_fill_what_is_left_out() {
        let walk = SheetManifest::from_ron("chars/walk.msheet", WALK.as_bytes()).unwrap();
        assert_eq!(walk.directions, 1);
        assert_eq!(walk.facing, Facing::default());
        assert_eq!(walk.facing.first.radians(), std::f32::consts::FRAC_PI_2);
        assert!(!walk.facing.clockwise);
        assert_eq!(
            walk.layout,
            ManifestLayout::Grid {
                frame: [4, 8],
                anchor: None,
            }
        );
        let clip = &walk.clips[0];
        assert_eq!(clip.mode, ManifestMode::Forward);
        assert_eq!(clip.repeat, None);
        assert!(clip.runs.is_empty() && clip.events.is_empty());
        // Only one facing field given keeps the other's default.
        let half = with(
            WALK,
            "    layout:",
            "    facing: (clockwise: true),\n    layout:",
        );
        let half = SheetManifest::from_ron(PATH, half.as_bytes()).unwrap();
        assert_eq!(half.facing.first, FirstFacing::Down);
        assert!(half.facing.clockwise);
        // `Some(..)` may be written out too.
        let some = with(BLOB, "anchor: (8, 16)", "anchor: Some((8, 16))");
        assert_eq!(
            SheetManifest::from_ron(PATH, some.as_bytes()).unwrap(),
            SheetManifest::from_ron(PATH, BLOB.as_bytes()).unwrap()
        );
    }

    #[test]
    fn offset_moves_the_anchor() {
        let m = SheetManifest::from_ron(PATH, BLOB.as_bytes()).unwrap();
        let ManifestLayout::Table { anchor, frames } = &m.layout else {
            panic!("a table");
        };
        let anchors: Vec<_> = frames
            .iter()
            .map(|f| m.frame_anchor(*anchor, f).unwrap())
            .collect();
        // The sheet's, moved back by (2, 2), the frame's own, and the sheet's again.
        assert_eq!(anchors, vec![[8, 16], [6, 14], [2, 9], [8, 16]]);
        // With no sheet anchor a frame's is its bottom centre.
        let bare = with(BLOB, "        anchor: (8, 16),\n", "");
        let bare = with(&bare, ", offset: (2, 2)", "");
        let m = SheetManifest::from_ron(PATH, bare.as_bytes()).unwrap();
        let ManifestLayout::Table { anchor, frames } = &m.layout else {
            panic!("a table");
        };
        assert_eq!(m.frame_anchor(*anchor, &frames[1]), Some([6, 14]));
        // An anchor moved past the bound is refused.
        let far = with(BLOB, "offset: (2, 2)", "offset: (-16777210, 2)");
        assert!(refused(&far).contains("frame 1's anchor is past 16777216 pixels"));
    }

    #[test]
    fn to_ron_is_canonical_and_round_trips() {
        for text in [BLOB, WALK] {
            let m = SheetManifest::from_ron(PATH, text.as_bytes()).unwrap();
            assert_eq!(m.to_ron(), text);
            assert_eq!(
                SheetManifest::from_ron(PATH, m.to_ron().as_bytes()).unwrap(),
                m
            );
        }
        // Text written another way comes out canonical, and what equals a default is left out.
        let loose = r#"#![enable(implicit_some)]
(format:1,image:"walk.png",directions:1,facing:(first:Down,clockwise:false),
 layout:Grid(frame:(4,8),anchor:None),clips:[(name:"walk",durations_ms:[100,100,150],mode:Forward,repeat:None,runs:[],events:[]),
 (name:"wave",durations_ms:[60],mode:Reverse)])"#;
        let m = SheetManifest::from_ron(PATH, loose.as_bytes()).unwrap();
        assert_eq!(m.to_ron(), WALK);
        // An angle that is not a named facing round-trips to its bits.
        let mut m = SheetManifest::from_ron(PATH, WALK.as_bytes()).unwrap();
        m.facing.first = FirstFacing::Radians(0.1 + 0.2);
        let back = SheetManifest::from_ron(PATH, m.to_ron().as_bytes()).unwrap();
        assert_eq!(back, m);
        assert!(m.to_ron().contains("first: Radians("));
        assert_eq!(FirstFacing::of(std::f32::consts::PI), FirstFacing::Left);
        assert_eq!(FirstFacing::of(FirstFacing::Up.radians()), FirstFacing::Up);
    }

    #[test]
    fn newer_and_missing_format_are_refused() {
        let newer = with(BLOB, "format: 1", "format: 3");
        assert!(refused(&newer)
            .contains("format 3 is not one this engine reads; it reads formats 1 and 2"));
        // A newer format is refused before its unknown fields are.
        let newer = with(
            &newer,
            "    image:",
            "    colour_key: (1, 2, 3),\n    image:",
        );
        assert!(refused(&newer).contains("format 3 is not one"));
        let zero = with(BLOB, "format: 1", "format: 0");
        assert!(refused(&zero).contains("format 0 is not one"));
        let missing = with(BLOB, "    format: 1,\n", "");
        assert!(refused(&missing).contains("no format"));
    }

    #[test]
    fn unknown_field_is_refused_with_its_position() {
        let unknown = with(
            BLOB,
            "            mode: PingPong,",
            "            looping: true,",
        );
        let error = refused(&unknown);
        assert!(error.contains("looping"), "{error}");
        assert!(error.contains("27:13"), "{error}");
        let not_ron = refused("not a manifest");
        assert!(not_ron.contains("1:"), "{not_ron}");
    }

    #[test]
    fn grid_clip_with_runs_is_refused() {
        let runs = with(
            WALK,
            "durations_ms: [60],",
            "durations_ms: [60],\n            runs: [[0]],",
        );
        assert!(refused(&runs).contains("clip \"wave\" has runs, but a grid's clips are its rows"));
    }

    #[test]
    fn zero_duration_and_zero_repeat_are_refused() {
        let zero = with(WALK, "[100, 100, 150]", "[100, 0, 150]");
        assert!(refused(&zero).contains("clip \"walk\"'s frame 1 lasts 0 ms"));
        let none = with(WALK, "[100, 100, 150]", "[]");
        assert!(refused(&none).contains("clip \"walk\" has no durations_ms"));
        let repeat = with(BLOB, "repeat: 3", "repeat: 0");
        assert!(refused(&repeat).contains("clip \"hop\" repeats 0 times"));
    }

    #[test]
    fn event_past_its_clip_is_refused() {
        let past = with(BLOB, "frame: 1)", "frame: 2)");
        assert!(refused(&past).contains("event \"land\" is on frame 2, past its 2 frames"));
    }

    #[test]
    fn anchor_with_offset_and_offset_without_a_sheet_anchor_are_refused() {
        let both = with(BLOB, "offset: (2, 2)", "offset: (2, 2), anchor: (1, 1)");
        assert!(refused(&both).contains("frame 1 has both an anchor and an offset"));
        let orphan = with(BLOB, "        anchor: (8, 16),\n", "");
        assert!(refused(&orphan).contains("frame 1 has an offset but the table has no anchor"));
    }

    #[test]
    fn non_finite_facing_is_refused() {
        for angle in ["inf", "-inf", "NaN", "1e39"] {
            let text = with(BLOB, "first: Right", &format!("first: Radians({angle})"));
            assert!(
                refused(&text).contains("facing.first is not a finite angle"),
                "{angle}"
            );
        }
    }

    #[test]
    fn image_outside_the_folder_or_not_png_is_refused() {
        for image in ["../blob.png", "/blob.png", "a\\blob.png", ""] {
            let text = with(BLOB, "\"blob.png\"", &format!("{image:?}"));
            assert!(
                refused(&text).contains("must be a file in the sheet's folder or below"),
                "{image}"
            );
        }
        let gif = with(BLOB, "\"blob.png\"", "\"blob.gif\"");
        assert!(refused(&gif).contains("image \"blob.gif\" is not a PNG"));
    }

    #[cfg(import)]
    #[test]
    fn image_below_the_folder_is_read() {
        let below = with(BLOB, "\"blob.png\"", "\"art/./blob.png\"");
        let mut asked = Vec::new();
        import_sheet_manifest(PATH, below.as_bytes(), None, &mut |rel| {
            asked.push(rel.to_string());
            Ok(image(32, 18))
        })
        .unwrap();
        assert_eq!(asked, vec!["chars/art/blob.png"]);
    }

    #[cfg(import)]
    #[test]
    fn grid_past_the_image_is_refused() {
        // Two clips need two rows of 8: a 12x8 image holds one.
        let error = import("chars/walk.msheet", WALK, &image(12, 8), None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("chars/walk.msheet"), "{error}");
        assert!(error.contains("needs 2 rows"), "{error}");
        // Frames wider than the image.
        let error = import("chars/walk.msheet", WALK, &image(3, 16), None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("0 columns"), "{error}");
        // Three frames need three columns.
        let error = import("chars/walk.msheet", WALK, &image(8, 16), None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("clip \"walk\" has 3 frames but the grid has 2 columns"),
            "{error}"
        );
    }

    #[test]
    fn table_errors_name_the_file() {
        let past = with(BLOB, "runs: [[0], [1]]", "runs: [[0], [4]]");
        assert!(refused(&past).contains("clip \"idle\" names frame 4, but the table has 4"));
        let count = with(BLOB, "runs: [[0], [1]]", "runs: [[0]]");
        assert!(
            refused(&count).contains("clip \"idle\" has 1 runs of frames, not one for each of 2")
        );
        let length = with(BLOB, "runs: [[0], [1]]", "runs: [[0], [1, 1]]");
        assert!(refused(&length).contains("clip \"idle\" has 2 frames facing 1 but 1 durations"));
        let twice = with(BLOB, "name: \"hop\"", "name: \"idle\"");
        assert!(refused(&twice).contains("two clips are named \"idle\""));
        let empty = with(BLOB, "clips: [", "clips: [],\n    old: [");
        assert!(refused(&empty).contains("old"));
    }

    #[cfg(import)]
    #[test]
    fn a_rect_outside_the_image_names_the_file() {
        let error = import(PATH, BLOB, &image(31, 18), None)
            .unwrap_err()
            .to_string();
        assert!(error.contains(PATH), "{error}");
        assert!(
            error.contains("frame 2 at [28, 0, 4, 4] is outside the 31x18 texture"),
            "{error}"
        );
    }

    #[cfg(import)]
    #[test]
    fn unused_table_frames_and_meta_settings_warn() {
        let mut importer = ImporterMeta {
            name: "msheet".into(),
            version: MSHEET_IMPORTER_VERSION,
            ..ImporterMeta::default()
        };
        importer
            .settings
            .insert("directions".into(), SettingValue::Int(4));
        let (_, warnings) = import(PATH, BLOB, &image(32, 18), Some(&importer)).unwrap();
        assert_eq!(
            warnings,
            vec![
                format!(
                    "sprite sheet {PATH}: the .meta setting directions is ignored; an .msheet \
                     holds its own directions, facing and anchors"
                ),
                format!("sprite sheet {PATH}: 1 table frames no clip plays"),
            ]
        );
    }

    #[test]
    fn oversized_manifest_is_refused_before_parsing() {
        let mut text = BLOB.to_string();
        text.push_str(&" ".repeat(MAX_SHEET_MANIFEST_BYTES + 1 - text.len()));
        assert!(refused(&text).contains("16777217 bytes is more than 16777216"));
        text.pop();
        assert!(SheetManifest::from_ron(PATH, text.as_bytes()).is_ok());
    }

    #[test]
    fn msheet_is_its_own_format() {
        use std::path::Path;
        for name in ["a.msheet", "A.MSHEET", "chars/blob.MSheet"] {
            assert_eq!(
                AssetFormat::of(Path::new(name)),
                Some(AssetFormat::SheetManifest),
                "{name}"
            );
        }
        assert_eq!(AssetFormat::of(Path::new("a.ron")), Some(AssetFormat::Ron));
        assert_eq!(
            AssetFormat::of(Path::new("a.sheet.json")),
            Some(AssetFormat::SpriteSheet)
        );
        assert_eq!(
            crate::importer_for("chars/blob.msheet"),
            Some((
                euc_asset_db::types::SPRITE_SHEET,
                "msheet",
                MSHEET_IMPORTER_VERSION
            ))
        );
        assert!(AssetFormat::SheetManifest.imported());
        assert!(!AssetFormat::SheetManifest.is_ron());
    }

    /// [`BLOB`] in format 2 with `marks` (the RON list's items) after its clips.
    fn marked(marks: &str) -> String {
        let text = with(BLOB, "format: 1", "format: 2");
        let end = text.rfind("\n)").unwrap();
        format!("{}\n    marks: [{marks}],{}", &text[..end], &text[end..])
    }

    #[test]
    fn format_2_marks_are_read_sorted_and_checked() {
        let text = marked(
            r#"(frame: 1, name: "muzzle", point: (6, -9)), (frame: 1, name: "hurt", rect: (-4, -14, 8, 14)), (frame: 0, name: "hurt", rect: (-4, -16, 8, 16))"#,
        );
        let m = SheetManifest::from_ron(PATH, text.as_bytes()).unwrap();
        let marks = m.sheet_marks(PATH).unwrap();
        let order: Vec<(u32, &str)> = marks.iter().map(|k| (k.frame, k.name.as_str())).collect();
        assert_eq!(order, [(0, "hurt"), (1, "hurt"), (1, "muzzle")]);
        assert_eq!(marks[2].shape, MarkShape::Point([6, -9]));
        // Format 1 has no marks.
        let old = with(&text, "format: 2", "format: 1");
        assert!(refused(&old).contains("marks need format: 2; this file is format 1"));
        // One shape each, a name once a frame, a frame the table has, a name of 1 to 64 bytes.
        let both = marked(r#"(frame: 0, name: "a", rect: (0, 0, 1, 1), point: (0, 0))"#);
        assert!(refused(&both).contains("\"a\" on frame 0 needs one of rect and point"));
        let neither = marked(r#"(frame: 0, name: "a")"#);
        assert!(refused(&neither).contains("needs one of rect and point"));
        let twice =
            marked(r#"(frame: 2, name: "a", point: (0, 0)), (frame: 2, name: "a", point: (1, 1))"#);
        assert!(refused(&twice).contains("frame 2 has two marks named \"a\""));
        let past = marked(r#"(frame: 4, name: "a", point: (0, 0))"#);
        assert!(refused(&past).contains("on frame 4, but the sheet has 4"));
        let empty = marked(r#"(frame: 0, name: "", point: (0, 0))"#);
        assert!(refused(&empty).contains("not 1 to 64 bytes"));
        let flat = marked(r#"(frame: 0, name: "a", rect: (0, 0, 3, 0))"#);
        assert!(refused(&flat).contains("empty rect"));
        let unknown = marked(r#"(frame: 0, name: "a", point: (0, 0), kind: Hit)"#);
        assert!(refused(&unknown).contains("kind"));
    }

    #[test]
    fn a_manifest_without_marks_is_written_as_format_1() {
        let m = SheetManifest::from_ron(PATH, BLOB.as_bytes()).unwrap();
        assert_eq!(m.to_ron(), BLOB, "canonical format 1 files do not change");
        let text = marked(
            r#"(frame: 1, name: "muzzle", point: (6, -9)), (frame: 0, name: "hurt", rect: (-4, -16, 8, 16))"#,
        );
        let m = SheetManifest::from_ron(PATH, text.as_bytes()).unwrap();
        let written = m.to_ron();
        assert!(written.starts_with("(\n    format: 2,"), "{written}");
        assert!(written.contains("rect: (-4, -16, 8, 16)"), "{written}");
        assert_eq!(
            SheetManifest::from_ron(PATH, written.as_bytes()).unwrap(),
            m
        );
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn marks_import_to_the_ir_and_back() {
        let text = marked(
            r#"(frame: 1, name: "muzzle", point: (6, -9)), (frame: 0, name: "hurt", rect: (-4, -16, 8, 16))"#,
        );
        let (sheet, _) = import(PATH, &text, &image(32, 18), None).unwrap();
        assert_eq!(
            sheet.mark(1, "muzzle").unwrap().shape,
            MarkShape::Point([6, -9])
        );
        // "hop" facing 1 shows frame 1 first.
        assert_eq!(sheet.marks_at(1, 1, 0)[0].name, "muzzle");
        let back = SheetManifest::from_ir(&sheet, "blob.png");
        assert_eq!(back.format, 2);
        let (again, _) = import(PATH, &back.to_ron(), &image(32, 18), None).unwrap();
        assert_eq!(again, sheet);
    }

    // Needs the source importers (APIPE-41).
    #[cfg(import)]
    #[test]
    fn a_grid_marks_its_cells_checked_against_the_image() {
        // WALK's 4x8 grid in an 8x16 image: two columns, rows for walk and wave; cell 1 is
        // walk's second frame. Cell 4 is past the two clips' two rows of two.
        let text = with(WALK, "format: 1", "format: 2");
        let end = text.rfind("\n)").unwrap();
        let text = format!(
            "{}\n    marks: [(frame: 1, name: \"step\", point: (0, 0))],{}",
            &text[..end],
            &text[end..]
        );
        let walk_frames = |text: &str| {
            with(
                text,
                "durations_ms: [100, 100, 150]",
                "durations_ms: [100, 100]",
            )
        };
        let text = walk_frames(&text);
        let (sheet, _) = import(PATH, &text, &image(8, 16), None).unwrap();
        assert_eq!(sheet.frame_index(0, 0, 1), Some(1));
        assert_eq!(sheet.marks_at(0, 0, 150)[0].name, "step");
        let past = with(&text, "frame: 1, name", "frame: 4, name");
        let err = import(PATH, &past, &image(8, 16), None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("on frame 4, but the sheet has 4"), "{err}");
    }
}
