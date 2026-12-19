//! The cooked sprite sheet format, `MSPR` (APIPE-17): [`SpriteSheetIr`] and its clips. The
//! sprite sheet importer (`euc_asset_pipeline`) writes it, and the renderer's `SpriteSheet` and
//! any simulation code that plays clips read it.

use std::collections::BTreeSet;

use crate::wire::{Reader, Writer};
use crate::FormatError;

/// One frame of a sheet: where it is in the texture, and the pixel in it that sits on the point
/// a quad is placed at (the feet; it may lie outside a trimmed frame's rect).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetFrame {
    /// x, y, width and height in texels.
    pub rect: [u32; 4],
    pub anchor: [i32; 2],
}

impl SheetFrame {
    pub const fn new(rect: [u32; 4], anchor: [i32; 2]) -> Self {
        Self { rect, anchor }
    }
}

/// A clip: one run of frame indices per direction index (as the renderer's `direction_for` numbers them), every
/// run the same length. An empty name is unnamed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetClip {
    pub name: String,
    pub runs: Vec<Vec<u32>>,
}

/// The largest anchor magnitude, so `anchor as f32` (a quad's pivot) is exact.
pub const MAX_SHEET_ANCHOR: i32 = 1 << 24;

/// The most frames a packed sheet's table holds.
pub const MAX_SHEET_TABLE_FRAMES: usize = 65_536;
/// The most frame indices a packed sheet's runs hold in all, over every clip and direction:
/// every one of 65,536 frames in two tags, such as an "all" tag beside per-clip tags. At four
/// bytes an index it is 512 KiB.
pub const MAX_SHEET_RUN_ENTRIES: usize = 2 * 65_536;
/// The most marks (named boxes and points, APIPE-54) a sheet holds over all its frames.
pub const MAX_SHEET_MARKS: usize = 2 * 65_536;
/// The longest mark name, in bytes of UTF-8.
pub const MAX_SHEET_MARK_NAME: usize = 64;

/// A named box or point on one frame (APIPE-54): a hit box, a hurt box, an attach or muzzle
/// point. The game reads it by name and gives it meaning; the engine names none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetMark {
    /// The frame it is on: a table index for [`SheetLayout::Table`], and for
    /// [`SheetLayout::Grid`] the cell `(clip * directions + direction) * columns + column`
    /// (the cell's row-major place in the image), as [`SpriteSheetIr::frame_index`] gives it.
    pub frame: u32,
    /// 1 to [`MAX_SHEET_MARK_NAME`] bytes, unique within its frame.
    pub name: String,
    pub shape: MarkShape,
}

/// A mark's shape, in pixels from the frame's anchor, x right and y down as in the image, so a
/// game adds it to where the sprite stands whatever the trim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MarkShape {
    /// `at` is the top-left corner; `size` is non-zero both ways.
    Rect {
        at: [i32; 2],
        size: [u32; 2],
    },
    Point([i32; 2]),
}

/// The smallest encoded mark: frame, a one-byte name with its length, kind and a point.
const MIN_MARK_BYTES: usize = 4 + 4 + 1 + 1 + 8;

/// Where a sheet's frames are in its texture.
#[derive(Clone, Debug, PartialEq)]
pub enum SheetLayout {
    /// REND-22's grid: frames of one size, `directions` rows per clip, frames along each row,
    /// clips stacked down the texture, every frame with the one anchor.
    Grid { frame: [u32; 2], anchor: [i32; 2] },
    /// A packed atlas (APIPE-20): `runs[clip][direction]` lists indices into `frames`.
    Table {
        frames: Vec<SheetFrame>,
        runs: Vec<Vec<Vec<u32>>>,
    },
}

/// A sprite sheet the engine owns: a texture, its frames as a grid or a table, and clips with
/// one run of frames per direction.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteSheetIr {
    /// sRGB RGBA8, straight alpha, `texture_size` texels.
    pub rgba: Vec<u8>,
    pub texture_size: [u32; 2],
    /// 1, 2, 4, 8 or 16.
    pub directions: u32,
    /// REND-22's `DirectionOrder` fields: row 0's angle (radians from +x toward +y) and whether
    /// rows turn clockwise on screen.
    pub first: f32,
    pub clockwise: bool,
    pub layout: SheetLayout,
    pub clips: Vec<ClipIr>,
    /// Named boxes and points on frames (APIPE-54), strictly ascending by `(frame, name)`
    /// (names compared as bytes).
    pub marks: Vec<SheetMark>,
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
                ClipMode::Forward | ClipMode::Reverse => r.saturating_mul(u64::from(n)),
                ClipMode::PingPong | ClipMode::PingPongReverse => {
                    u64::from(n).saturating_add((r - 1).saturating_mul(u64::from(n - 1)))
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
            // Saturating: a clip this long never ends in practice.
            let length = whole.saturating_mul(cycle).saturating_add(
                period[..rest]
                    .iter()
                    .map(|&f| self.duration(f))
                    .sum::<u64>(),
            );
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

    /// Events whose frame starts in `(from_ms, to_ms]`, in order, across loops. The range is
    /// open at `from_ms`, so frame 0's events at time 0 come only from a call with a `from_ms`
    /// before the clip started; a caller that starts a clip fires those itself.
    pub fn events_between(&self, from_ms: u64, to_ms: u64) -> Vec<&ClipEvent> {
        let mut out = Vec::new();
        let (period, total) = self.steps();
        if period.is_empty() || self.events.is_empty() || to_ms <= from_ms {
            return out;
        }
        let cycle: u64 = period.iter().map(|&f| self.duration(f)).sum();
        // Start at the loop that holds `from_ms`; a loop with no length has one start, at 0.
        let loops = from_ms.checked_div(cycle).unwrap_or(0);
        // The step count is a u128: loops × frames can pass u64::MAX near the end of time, and a
        // saturated count would stay on one frame; on a zero-length frame `start` would then
        // never move and the loop never end (VER-07, `asset_sprite_sheet` seed 20786).
        let len = period.len() as u128;
        let mut step: u128 = u128::from(loops) * len;
        let mut start: u64 = loops.saturating_mul(cycle);
        loop {
            if total.is_some_and(|total| step >= u128::from(total)) || start > to_ms {
                break;
            }
            let frame = period[(step % len) as usize];
            if start > from_ms {
                out.extend(self.events.iter().filter(|e| e.frame == frame));
            }
            let d = self.duration(frame);
            if cycle == 0 && step + 1 >= len {
                break;
            }
            start = start.saturating_add(d);
            step += 1;
            if start == u64::MAX {
                break;
            }
        }
        out
    }
}

impl SpriteSheetIr {
    /// The cooked form: `MSPR` version 3, the fields in a fixed little-endian layout (floats as
    /// their bits), the layout, the clips, the marks, then the RGBA bytes as they are. The package
    /// compresses its blocks, so the record does not.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::with_magic(b"MSPR", MSPR_VERSION);
        w.u32(self.texture_size[0]);
        w.u32(self.texture_size[1]);
        w.u32(self.directions);
        w.u32(self.first.to_bits());
        w.bool(self.clockwise);
        match &self.layout {
            SheetLayout::Grid { frame, anchor } => {
                w.u8(0);
                w.u32(frame[0]);
                w.u32(frame[1]);
                w.u32(anchor[0] as u32);
                w.u32(anchor[1] as u32);
            }
            SheetLayout::Table { frames, runs } => {
                w.u8(1);
                w.len(frames.len());
                for frame in frames {
                    for v in frame.rect {
                        w.u32(v);
                    }
                    w.u32(frame.anchor[0] as u32);
                    w.u32(frame.anchor[1] as u32);
                }
                w.len(runs.len());
                for clip in runs {
                    w.len(clip.len());
                    for run in clip {
                        w.len(run.len());
                        for &index in run {
                            w.u32(index);
                        }
                    }
                }
            }
        }
        w.len(self.clips.len());
        for clip in &self.clips {
            put_clip(&mut w, clip);
        }
        w.len(self.marks.len());
        for mark in &self.marks {
            w.u32(mark.frame);
            w.str(&mark.name);
            match mark.shape {
                MarkShape::Rect { at, size } => {
                    w.u8(0);
                    w.u32(at[0] as u32);
                    w.u32(at[1] as u32);
                    w.u32(size[0]);
                    w.u32(size[1]);
                }
                MarkShape::Point(at) => {
                    w.u8(1);
                    w.u32(at[0] as u32);
                    w.u32(at[1] as u32);
                }
            }
        }
        w.blob(&self.rgba);
        w.finish()
    }

    /// Reads [`SpriteSheetIr::encode`]'s bytes, version 3, version 2 records with no marks,
    /// and version 1 records as a grid with no marks.
    pub fn decode(bytes: &[u8]) -> Result<Self, FormatError> {
        let (mut r, version) = Reader::with_magic(bytes, b"MSPR", MSPR_VERSION, "sprite sheet")?;
        let texture_size = [r.u32()?, r.u32()?];
        let (directions, first, clockwise, layout) = if version == 1 {
            let frame = [r.u32()?, r.u32()?];
            let directions = r.u32()?;
            let first = f32::from_bits(r.u32()?);
            let clockwise = r.bool()?;
            let anchor = [r.u32()? as i32, r.u32()? as i32];
            (
                directions,
                first,
                clockwise,
                SheetLayout::Grid { frame, anchor },
            )
        } else {
            let directions = r.u32()?;
            // `directions` sizes each clip's run list, so it is bounded before anything is read.
            if !DIRECTIONS.contains(&directions) {
                return Err(r.err(&format!(
                    "{directions} directions; a sheet has 1, 2, 4, 8 or 16"
                )));
            }
            let first = f32::from_bits(r.u32()?);
            let clockwise = r.bool()?;
            let layout = match r.u8()? {
                0 => {
                    let frame = [r.u32()?, r.u32()?];
                    let anchor = [r.u32()? as i32, r.u32()? as i32];
                    SheetLayout::Grid { frame, anchor }
                }
                1 => read_table(&mut r, directions)?,
                _ => return Err(r.err("bad sheet layout")),
            };
            (directions, first, clockwise, layout)
        };
        let n = r.len(17)?;
        let mut clips = Vec::with_capacity(n);
        for _ in 0..n {
            clips.push(get_clip(&mut r)?);
        }
        let marks = if version >= 3 {
            read_marks(&mut r)?
        } else {
            Vec::new()
        };
        let rgba = r.blob()?;
        r.end()?;
        let need = u64::from(texture_size[0])
            .checked_mul(u64::from(texture_size[1]))
            .and_then(|n| n.checked_mul(4));
        if need != Some(rgba.len() as u64) {
            return Err(FormatError::Format(format!(
                "sprite sheet: a {}x{} texture does not match its {} bytes",
                texture_size[0],
                texture_size[1],
                rgba.len()
            )));
        }
        let sheet = Self {
            rgba,
            texture_size,
            directions,
            first,
            clockwise,
            layout,
            clips,
            marks,
        };
        sheet.check()?;
        Ok(sheet)
    }

    /// The record's invariants (APIPE-20), checked by the importer before it returns, by
    /// [`SpriteSheetIr::decode`], and by the renderer before it uploads: `directions` is 1, 2,
    /// 4, 8 or 16; a grid's clips fit its columns; a table has one run list per clip, each with
    /// `directions` runs as long as the clip's `durations_ms`, and passes
    /// [`check_sheet_table`]; the marks pass [`SpriteSheetIr::check_marks`].
    pub fn check(&self) -> Result<(), FormatError> {
        self.check_layout()?;
        self.check_marks()
            .map_err(|why| FormatError::Format(format!("sprite sheet: {why}")))
    }

    fn check_layout(&self) -> Result<(), FormatError> {
        let bad = |why: String| FormatError::Format(format!("sprite sheet: {why}"));
        if !DIRECTIONS.contains(&self.directions) {
            return Err(bad(format!(
                "{} directions; a sheet has 1, 2, 4, 8 or 16",
                self.directions
            )));
        }
        match &self.layout {
            SheetLayout::Grid { frame, .. } => {
                let columns = self.texture_size[0].checked_div(frame[0]).unwrap_or(0);
                if let Some(clip) = self
                    .clips
                    .iter()
                    .find(|c| c.durations_ms.len() as u64 > u64::from(columns))
                {
                    return Err(bad(format!(
                        "clip {:?} has {} frames but the grid has {columns} columns",
                        clip.name,
                        clip.durations_ms.len()
                    )));
                }
                Ok(())
            }
            SheetLayout::Table { frames, runs } => {
                if runs.len() != self.clips.len() {
                    return Err(bad(format!(
                        "the table has runs for {} clips but it names {}",
                        runs.len(),
                        self.clips.len()
                    )));
                }
                for (clip, runs) in self.clips.iter().zip(runs) {
                    if let Some((d, run)) = runs
                        .iter()
                        .enumerate()
                        .find(|(_, run)| run.len() != clip.durations_ms.len())
                    {
                        return Err(bad(format!(
                            "clip {:?} has {} frames facing {d} but {} durations",
                            clip.name,
                            run.len(),
                            clip.durations_ms.len()
                        )));
                    }
                }
                let clips: Vec<(&str, &[Vec<u32>])> = self
                    .clips
                    .iter()
                    .zip(runs)
                    .map(|(c, r)| (c.name.as_str(), r.as_slice()))
                    .collect();
                check_table_parts(self.texture_size, frames, &clips, self.directions)
                    .map_err(FormatError::Format)
            }
        }
    }
}

impl SpriteSheetIr {
    /// How many frames a mark may name: the table's length, or a grid's cells over every
    /// clip's rows.
    pub fn frame_count(&self) -> u64 {
        match &self.layout {
            SheetLayout::Table { frames, .. } => frames.len() as u64,
            SheetLayout::Grid { frame, .. } => {
                let columns = self.texture_size[0].checked_div(frame[0]).unwrap_or(0);
                self.clips.len() as u64 * u64::from(self.directions) * u64::from(columns)
            }
        }
    }

    /// The marks' rules: at most [`MAX_SHEET_MARKS`]; strictly ascending by `(frame, name)`
    /// (so a name is unique within its frame); each frame one the sheet has; names 1 to
    /// [`MAX_SHEET_MARK_NAME`] bytes; a rect non-empty; every edge within
    /// [`MAX_SHEET_ANCHOR`] of the anchor, so it converts to `f32` exactly.
    pub fn check_marks(&self) -> Result<(), String> {
        check_sheet_marks(&self.marks, self.frame_count())
    }

    /// The frame a clip shows facing `direction` at its `frame_in_clip`th frame: a table
    /// index, or a grid cell. `None` when any of them is out of range.
    pub fn frame_index(&self, clip: usize, direction: u32, frame_in_clip: u32) -> Option<u32> {
        let length = self.clips.get(clip)?.durations_ms.len();
        if direction >= self.directions || frame_in_clip as usize >= length {
            return None;
        }
        match &self.layout {
            SheetLayout::Table { runs, .. } => runs
                .get(clip)?
                .get(direction as usize)?
                .get(frame_in_clip as usize)
                .copied(),
            SheetLayout::Grid { frame, .. } => {
                let columns = u64::from(self.texture_size[0].checked_div(frame[0])?);
                let row = clip as u64 * u64::from(self.directions) + u64::from(direction);
                u32::try_from(row * columns + u64::from(frame_in_clip)).ok()
            }
        }
    }

    /// The marks on one frame (a table index or grid cell), in name order.
    pub fn marks_of(&self, frame: u32) -> &[SheetMark] {
        let start = self.marks.partition_point(|m| m.frame < frame);
        let end = self.marks.partition_point(|m| m.frame <= frame);
        &self.marks[start..end]
    }

    /// The mark called `name` on one frame.
    pub fn mark(&self, frame: u32, name: &str) -> Option<&SheetMark> {
        let marks = self.marks_of(frame);
        marks
            .binary_search_by(|m| m.name.as_bytes().cmp(name.as_bytes()))
            .ok()
            .map(|i| &marks[i])
    }

    /// The marks on the frame a clip shows facing `direction` `elapsed_ms` after it starts
    /// ([`ClipIr::frame_at`]); none when the clip or direction is out of range.
    pub fn marks_at(&self, clip: usize, direction: u32, elapsed_ms: u64) -> &[SheetMark] {
        let Some(playing) = self.clips.get(clip) else {
            return &[];
        };
        self.frame_index(clip, direction, playing.frame_at(elapsed_ms))
            .map_or(&[], |frame| self.marks_of(frame))
    }
}

/// [`SpriteSheetIr::check_marks`] for a list on its own, against `frames` frames: for a reader
/// (the `.msheet` one) that checks marks before it has the rest of the sheet.
pub fn check_sheet_marks(marks: &[SheetMark], frames: u64) -> Result<(), String> {
    if marks.len() > MAX_SHEET_MARKS {
        return Err(format!(
            "{} marks is more than {MAX_SHEET_MARKS}",
            marks.len()
        ));
    }
    let within = |v: i64| v.unsigned_abs() <= MAX_SHEET_ANCHOR as u64;
    for (i, mark) in marks.iter().enumerate() {
        let name = &mark.name;
        if name.is_empty() || name.len() > MAX_SHEET_MARK_NAME {
            return Err(format!(
                "mark {name:?} on frame {} is not 1 to {MAX_SHEET_MARK_NAME} bytes",
                mark.frame
            ));
        }
        if u64::from(mark.frame) >= frames {
            return Err(format!(
                "mark {name:?} is on frame {}, but the sheet has {frames}",
                mark.frame
            ));
        }
        let edges_ok = match mark.shape {
            MarkShape::Rect { at, size } => {
                if size.contains(&0) {
                    return Err(format!(
                        "mark {name:?} on frame {} is an empty rect",
                        mark.frame
                    ));
                }
                let [x, y] = at.map(i64::from);
                let [w, h] = size.map(i64::from);
                within(x) && within(y) && within(x + w) && within(y + h)
            }
            MarkShape::Point(at) => at.iter().all(|&v| within(i64::from(v))),
        };
        if !edges_ok {
            return Err(format!(
                "mark {name:?} on frame {} reaches past {MAX_SHEET_ANCHOR} pixels",
                mark.frame
            ));
        }
        if let Some(before) = i.checked_sub(1).map(|b| &marks[b]) {
            let order =
                (before.frame, before.name.as_bytes()).cmp(&(mark.frame, mark.name.as_bytes()));
            if order != std::cmp::Ordering::Less {
                return Err(if order == std::cmp::Ordering::Equal {
                    format!("frame {} has two marks named {name:?}", mark.frame)
                } else {
                    format!(
                        "the marks are not in order of frame and name at {name:?} on \
                         frame {}",
                        mark.frame
                    )
                });
            }
        }
    }
    Ok(())
}

/// A count used as a `u32` index.
fn fits_u32(count: usize, what: &str) -> Result<u32, String> {
    u32::try_from(count).map_err(|_| format!("a sprite sheet has {count} {what}, past u32"))
}

/// The structural checks of a frame table, for every reader of one: each rect non-empty and
/// inside the texture, anchors within [`MAX_SHEET_ANCHOR`], at least one clip, counts that fit
/// `u32`, `directions` non-empty runs of one length per clip whose indices name frames, and
/// unique non-empty clip names. Errors name the first failing frame or clip in table order.
/// The renderer's `SpriteSheet` constructors and [`SpriteSheetIr::check`] run it.
pub fn check_sheet_table(
    texture_size: [u32; 2],
    frames: &[SheetFrame],
    clips: &[SheetClip],
    directions: u32,
) -> Result<(), String> {
    let clips: Vec<(&str, &[Vec<u32>])> = clips
        .iter()
        .map(|c| (c.name.as_str(), c.runs.as_slice()))
        .collect();
    check_table_parts(texture_size, frames, &clips, directions)
}

fn check_table_parts(
    texture_size: [u32; 2],
    frames: &[SheetFrame],
    clips: &[(&str, &[Vec<u32>])],
    directions: u32,
) -> Result<(), String> {
    let [tw, th] = texture_size;
    let frame_count = fits_u32(frames.len(), "frames")?;
    for (i, f) in frames.iter().enumerate() {
        let [x, y, w, h] = f.rect;
        if w == 0 || h == 0 {
            return Err(format!("sprite sheet frame {i} at {:?} is empty", f.rect));
        }
        let inside =
            x.checked_add(w).is_some_and(|r| r <= tw) && y.checked_add(h).is_some_and(|b| b <= th);
        if !inside {
            return Err(format!(
                "sprite sheet frame {i} at {:?} is outside the {tw}x{th} texture",
                f.rect
            ));
        }
        if f.anchor
            .iter()
            .any(|a| a.unsigned_abs() > MAX_SHEET_ANCHOR as u32)
        {
            return Err(format!(
                "sprite sheet frame {i}'s anchor {:?} is past {MAX_SHEET_ANCHOR} pixels",
                f.anchor
            ));
        }
    }
    if clips.is_empty() {
        return Err("a sprite sheet needs at least one clip".into());
    }
    fits_u32(clips.len(), "clips")?;
    let mut names = BTreeSet::new();
    for &(name, runs) in clips {
        if !name.is_empty() && !names.insert(name) {
            return Err(format!("two sprite sheet clips are named {:?}", name));
        }
        if runs.len() != directions as usize {
            return Err(format!(
                "clip {:?} has {} runs of frames, not one for each of {directions} directions",
                name,
                runs.len()
            ));
        }
        let length = runs[0].len();
        for (d, run) in runs.iter().enumerate() {
            fits_u32(run.len(), "frames in a run")?;
            if run.is_empty() {
                return Err(format!("clip {:?} has no frames facing {d}", name));
            }
            if run.len() != length {
                return Err(format!(
                    "clip {:?} has {} frames facing {d} but {length} facing 0; every facing of \
                     a clip has the same number",
                    name,
                    run.len()
                ));
            }
            if let Some(bad) = run.iter().find(|&&f| f >= frame_count) {
                return Err(format!(
                    "clip {:?} names frame {bad}, but the sheet has {frame_count}",
                    name
                ));
            }
        }
    }
    Ok(())
}

/// Directions a sheet may have.
const DIRECTIONS: [u32; 5] = [1, 2, 4, 8, 16];

/// The version [`SpriteSheetIr::encode`] writes; [`SpriteSheetIr::decode`] reads it, 2 and 1.
const MSPR_VERSION: u16 = 3;

/// A version 3 record's marks: the count bounded and checked against what is left before
/// the `Vec` it sizes; their order and ranges are [`SpriteSheetIr::check_marks`]'s.
fn read_marks(r: &mut Reader<'_>) -> Result<Vec<SheetMark>, FormatError> {
    let n = r.len(MIN_MARK_BYTES)?;
    if n > MAX_SHEET_MARKS {
        return Err(r.err(&format!("{n} marks is more than {MAX_SHEET_MARKS}")));
    }
    let mut marks = Vec::with_capacity(n);
    for _ in 0..n {
        let frame = r.u32()?;
        let name = r.str()?;
        let shape = match r.u8()? {
            0 => MarkShape::Rect {
                at: [r.u32()? as i32, r.u32()? as i32],
                size: [r.u32()?, r.u32()?],
            },
            1 => MarkShape::Point([r.u32()? as i32, r.u32()? as i32]),
            _ => return Err(r.err("bad mark shape")),
        };
        marks.push(SheetMark { frame, name, shape });
    }
    Ok(marks)
}

/// A packed table: every count is checked against what is left and against its bound before
/// the `Vec` it sizes; indices are not checked against the frames here (the renderer does).
fn read_table(r: &mut Reader<'_>, directions: u32) -> Result<SheetLayout, FormatError> {
    let n = r.len(24)?;
    if n > MAX_SHEET_TABLE_FRAMES {
        return Err(r.err(&format!("{n} frames is more than {MAX_SHEET_TABLE_FRAMES}")));
    }
    let mut frames = Vec::with_capacity(n);
    for _ in 0..n {
        let rect = [r.u32()?, r.u32()?, r.u32()?, r.u32()?];
        let anchor = [r.u32()? as i32, r.u32()? as i32];
        frames.push(SheetFrame::new(rect, anchor));
    }
    let clips = r.len(4)?;
    let mut runs = Vec::with_capacity(clips);
    let mut entries = 0usize;
    for _ in 0..clips {
        let count = r.len(4)?;
        if count != directions as usize {
            return Err(r.err(&format!(
                "a clip has {count} runs for {directions} directions"
            )));
        }
        let mut clip = Vec::with_capacity(count);
        for _ in 0..count {
            let len = r.len(4)?;
            entries = entries.saturating_add(len);
            if entries > MAX_SHEET_RUN_ENTRIES {
                return Err(r.err(&format!(
                    "the runs hold more than {MAX_SHEET_RUN_ENTRIES} frame indices"
                )));
            }
            let mut run = Vec::with_capacity(len);
            for _ in 0..len {
                run.push(r.u32()?);
            }
            clip.push(run);
        }
        runs.push(clip);
    }
    Ok(SheetLayout::Table { frames, runs })
}

fn put_clip(w: &mut Writer, clip: &ClipIr) {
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

fn get_clip(r: &mut Reader<'_>) -> Result<ClipIr, FormatError> {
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
    Ok(ClipIr {
        name,
        durations_ms,
        mode,
        repeat,
        events,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(events: Vec<&ClipEvent>) -> Vec<String> {
        events.iter().map(|e| e.name.clone()).collect()
    }

    /// VER-07 (`asset_sprite_sheet`, seed 20786): frames of 1 and 0 ms asked for events just
    /// before `u64::MAX`. The step count saturated, stayed on the 0 ms frame and never ended.
    #[test]
    fn events_near_the_end_of_time_end() {
        let clip = ClipIr {
            name: "c".into(),
            durations_ms: vec![1, 0],
            mode: ClipMode::Forward,
            repeat: None,
            events: vec![ClipEvent {
                name: "one".into(),
                frame: 1,
            }],
        };
        // Frame 1 starts at every whole millisecond past the first; the walk stops when its
        // clock saturates, so the start at `u64::MAX` itself is not reached, as before.
        let near_end = clip.events_between(u64::MAX - 1_000, u64::MAX);
        assert_eq!(near_end.len(), 999);
        assert_eq!(names(clip.events_between(0, 3)), ["one", "one", "one"]);
    }

    #[test]
    fn frame_at_and_events_between() {
        let clip = |mode, repeat| ClipIr {
            name: "c".into(),
            durations_ms: vec![10, 20, 30],
            mode,
            repeat,
            events: vec![
                ClipEvent {
                    name: "two".into(),
                    frame: 2,
                },
                ClipEvent {
                    name: "zero".into(),
                    frame: 0,
                },
            ],
        };
        let frames =
            |c: &ClipIr, times: &[u64]| times.iter().map(|&t| c.frame_at(t)).collect::<Vec<_>>();
        let forward = clip(ClipMode::Forward, None);
        assert_eq!(
            frames(&forward, &[0, 9, 10, 29, 30, 59, 60, 70]),
            [0, 0, 1, 1, 2, 2, 0, 1]
        );
        let reverse = clip(ClipMode::Reverse, None);
        assert_eq!(frames(&reverse, &[0, 29, 30, 50, 60]), [2, 2, 1, 0, 2]);
        // Ping-pong turns without repeating its end frames: 0 1 2 1 0 1 2 …
        let pingpong = clip(ClipMode::PingPong, None);
        assert_eq!(
            frames(&pingpong, &[0, 10, 30, 60, 80, 90]),
            [0, 1, 2, 1, 0, 1]
        );
        let back = clip(ClipMode::PingPongReverse, None);
        assert_eq!(frames(&back, &[0, 30, 50, 60, 80]), [2, 1, 0, 1, 2]);
        // Repeats: forward twice then holds; ping-pong `repeat: 2` plays 0 1 2 1 0 and holds.
        let twice = clip(ClipMode::Forward, Some(2));
        assert_eq!(frames(&twice, &[59, 60, 119, 120, 1000]), [2, 0, 2, 2, 2]);
        let bounce = clip(ClipMode::PingPong, Some(2));
        assert_eq!(frames(&bounce, &[60, 80, 89, 90, 1000]), [1, 0, 0, 0, 0]);
        // Events land when their frame starts, across loops, and not past the repeats.
        assert_eq!(names(forward.events_between(0, 60)), ["two", "zero"]);
        assert_eq!(names(forward.events_between(30, 60)), ["zero"]);
        assert_eq!(
            names(forward.events_between(25, 150)),
            ["two", "zero", "two", "zero", "two"]
        );
        assert_eq!(names(twice.events_between(0, 1000)), ["two", "zero", "two"]);
        assert_eq!(names(bounce.events_between(0, 1000)), ["two", "zero"]);
        assert!(forward.events_between(60, 60).is_empty());
    }

    fn idle() -> ClipIr {
        ClipIr {
            name: "idle".into(),
            durations_ms: vec![100, 200],
            mode: ClipMode::PingPong,
            repeat: Some(3),
            events: vec![ClipEvent {
                name: "step".into(),
                frame: 1,
            }],
        }
    }

    fn grid() -> SpriteSheetIr {
        SpriteSheetIr {
            rgba: (0..8).collect(),
            texture_size: [2, 1],
            directions: 1,
            first: 0.5,
            clockwise: true,
            layout: SheetLayout::Grid {
                frame: [1, 1],
                anchor: [-1, 2],
            },
            clips: vec![idle()],
            marks: Vec::new(),
        }
    }

    fn rect(frame: u32, name: &str, at: [i32; 2], size: [u32; 2]) -> SheetMark {
        SheetMark {
            frame,
            name: name.into(),
            shape: MarkShape::Rect { at, size },
        }
    }

    fn point(frame: u32, name: &str, at: [i32; 2]) -> SheetMark {
        SheetMark {
            frame,
            name: name.into(),
            shape: MarkShape::Point(at),
        }
    }

    /// The table sheet with a hurt box on both frames, a hit box and a muzzle point on frame 1.
    fn marked() -> SpriteSheetIr {
        SpriteSheetIr {
            marks: vec![
                rect(0, "hurt", [-2, -8], [4, 8]),
                rect(1, "hit", [1, -6], [5, 2]),
                rect(1, "hurt", [-2, -7], [4, 7]),
                point(1, "muzzle", [6, -5]),
            ],
            ..table()
        }
    }

    fn table() -> SpriteSheetIr {
        SpriteSheetIr {
            directions: 2,
            layout: SheetLayout::Table {
                frames: vec![
                    SheetFrame::new([0, 0, 1, 1], [0, 1]),
                    SheetFrame::new([1, 0, 1, 1], [-3, 4]),
                ],
                runs: vec![vec![vec![0, 1], vec![1, 1]]],
            },
            ..grid()
        }
    }

    #[test]
    fn sheet_records_round_trip_and_hostile_bytes_error() {
        for sheet in [grid(), table(), marked()] {
            let bytes = sheet.encode();
            assert_eq!(&bytes[..6], b"MSPR\x03\x00");
            assert_eq!(SpriteSheetIr::decode(&bytes).unwrap(), sheet);
            for cut in 0..bytes.len() {
                assert!(SpriteSheetIr::decode(&bytes[..cut]).is_err());
            }
        }
        let mut wrong = grid();
        wrong.texture_size = [3, 1];
        let err = SpriteSheetIr::decode(&wrong.encode()).unwrap_err();
        assert!(
            err.to_string().contains("does not match its 8 bytes"),
            "{err}"
        );
    }

    #[test]
    fn counts_past_u32_are_refused() {
        // Too large to build, so through the helper.
        assert!(fits_u32(u32::MAX as usize, "frames").is_ok());
        if usize::BITS > 32 {
            let err = fits_u32(u32::MAX as usize + 1, "frames").unwrap_err();
            assert!(err.contains("past u32"), "{err}");
        }
    }

    #[test]
    fn a_version_1_record_decodes_as_a_grid() {
        // APIPE-17's layout: size, frame, directions, first, clockwise, anchor, clips, RGBA.
        // Every pair differs in its two halves, so a swapped width and height shows.
        let mut w = Writer::with_magic(b"MSPR", 1);
        for v in [6, 2, 3, 2, 1, 0.5f32.to_bits()] {
            w.u32(v);
        }
        w.bool(true);
        w.u32(-1i32 as u32);
        w.u32(2);
        w.len(1);
        put_clip(&mut w, &idle());
        w.blob(&(0..48).collect::<Vec<u8>>());
        let expected = SpriteSheetIr {
            rgba: (0..48).collect(),
            texture_size: [6, 2],
            layout: SheetLayout::Grid {
                frame: [3, 2],
                anchor: [-1, 2],
            },
            ..grid()
        };
        assert_eq!(SpriteSheetIr::decode(&w.finish()).unwrap(), expected);
    }

    #[test]
    fn hostile_tables_are_refused_before_allocating() {
        let header = |w: &mut Writer, directions: u32| {
            for v in [2, 1, directions, 0] {
                w.u32(v);
            }
            w.bool(false);
            w.u8(1);
        };
        // More frames than the bound, with the bytes to back the count.
        let mut w = Writer::with_magic(b"MSPR", 2);
        header(&mut w, 1);
        w.len(MAX_SHEET_TABLE_FRAMES + 1);
        w.bytes
            .resize(w.bytes.len() + (MAX_SHEET_TABLE_FRAMES + 1) * 24, 0);
        let err = SpriteSheetIr::decode(&w.finish()).unwrap_err().to_string();
        assert!(err.contains("frames is more than 65536"), "{err}");
        // A count the remaining bytes cannot hold.
        let mut w = Writer::with_magic(b"MSPR", 2);
        header(&mut w, 1);
        w.u32(u32::MAX);
        let err = SpriteSheetIr::decode(&w.finish()).unwrap_err().to_string();
        assert!(err.contains("length past the end"), "{err}");
        // Runs past the entry bound, over two directions.
        let mut w = Writer::with_magic(b"MSPR", 2);
        header(&mut w, 2);
        w.len(0);
        w.len(1);
        w.len(2);
        for _ in 0..2 {
            w.len(MAX_SHEET_RUN_ENTRIES / 2 + 1);
            w.bytes
                .resize(w.bytes.len() + (MAX_SHEET_RUN_ENTRIES / 2 + 1) * 4, 0);
        }
        let err = SpriteSheetIr::decode(&w.finish()).unwrap_err().to_string();
        assert!(err.contains("more than 131072 frame indices"), "{err}");
        // A clip with the wrong number of runs, and a table for the wrong number of clips.
        let mut w = Writer::with_magic(b"MSPR", 2);
        header(&mut w, 2);
        w.len(0);
        w.len(1);
        w.len(1);
        w.len(0);
        let err = SpriteSheetIr::decode(&w.finish()).unwrap_err().to_string();
        assert!(err.contains("1 runs for 2 directions"), "{err}");
        let mut two = table();
        two.clips.push(idle());
        let err = SpriteSheetIr::decode(&two.encode())
            .unwrap_err()
            .to_string();
        assert!(err.contains("runs for 1 clips but it names 2"), "{err}");
        // Directions outside the set, before the table is read.
        let mut w = Writer::with_magic(b"MSPR", 2);
        header(&mut w, u32::MAX);
        let err = SpriteSheetIr::decode(&w.finish()).unwrap_err().to_string();
        assert!(err.contains("4294967295 directions"), "{err}");
        // An unknown layout.
        let mut bytes = grid().encode();
        bytes[6 + 17] = 7;
        let err = SpriteSheetIr::decode(&bytes).unwrap_err().to_string();
        assert!(err.contains("bad sheet layout"), "{err}");
    }

    #[test]
    fn a_record_checks_its_runs_against_its_clips() {
        assert_eq!(table().check(), Ok(()));
        // A run shorter than its clip's durations: `frame_at` would name a frame `quad` clamps.
        let mut short = table();
        let SheetLayout::Table { runs, .. } = &mut short.layout else {
            unreachable!()
        };
        runs[0][1].pop();
        let err = short.check().unwrap_err().to_string();
        assert!(
            err.contains("\"idle\" has 1 frames facing 1 but 2 durations"),
            "{err}"
        );
        assert!(
            SpriteSheetIr::decode(&short.encode()).is_err(),
            "decode checks too"
        );
        // An index past the table, through the shared check.
        let mut past = table();
        let SheetLayout::Table { runs, .. } = &mut past.layout else {
            unreachable!()
        };
        runs[0][0][1] = 9;
        let err = past.check().unwrap_err().to_string();
        assert!(err.contains("names frame 9, but the sheet has 2"), "{err}");
        // A grid clip longer than the grid's columns.
        let mut long = grid();
        long.clips[0].durations_ms = vec![1, 1, 1];
        let err = long.check().unwrap_err().to_string();
        assert!(err.contains("3 frames but the grid has 2 columns"), "{err}");
    }

    /// A version 2 record: [`SpriteSheetIr::encode`]'s bytes before the marks.
    fn version_2(sheet: &SpriteSheetIr) -> Vec<u8> {
        let mut v3 = SpriteSheetIr {
            marks: Vec::new(),
            ..sheet.clone()
        }
        .encode();
        // The empty marks list is the four bytes before the RGBA blob's length and bytes.
        let blob = 4 + sheet.rgba.len();
        let at = v3.len() - blob - 4;
        assert_eq!(&v3[at..at + 4], &[0; 4]);
        v3.drain(at..at + 4);
        v3[4..6].copy_from_slice(&2u16.to_le_bytes());
        v3
    }

    #[test]
    fn a_version_2_record_decodes_with_no_marks() {
        for sheet in [grid(), table()] {
            assert_eq!(SpriteSheetIr::decode(&version_2(&sheet)).unwrap(), sheet);
        }
    }

    #[test]
    fn marks_are_found_through_a_playing_clip() {
        let sheet = marked();
        // Facing 0 the idle clip plays frames 0 then 1 (100 ms each); facing 1, frame 1 twice.
        assert_eq!(sheet.frame_index(0, 0, 1), Some(1));
        assert_eq!(sheet.frame_index(0, 2, 0), None, "past the directions");
        assert_eq!(sheet.frame_index(0, 0, 2), None, "past the clip");
        assert_eq!(sheet.frame_index(1, 0, 0), None, "past the clips");
        let names =
            |marks: &[SheetMark]| -> Vec<String> { marks.iter().map(|m| m.name.clone()).collect() };
        assert_eq!(names(sheet.marks_at(0, 0, 50)), ["hurt"]);
        assert_eq!(names(sheet.marks_at(0, 0, 150)), ["hit", "hurt", "muzzle"]);
        assert_eq!(names(sheet.marks_at(0, 1, 50)), ["hit", "hurt", "muzzle"]);
        assert!(sheet.marks_at(3, 0, 0).is_empty());
        assert_eq!(
            sheet.mark(1, "muzzle").map(|m| m.shape),
            Some(MarkShape::Point([6, -5]))
        );
        assert_eq!(sheet.mark(0, "muzzle"), None);
        assert_eq!(
            sheet.mark(1, "hurt"),
            Some(&rect(1, "hurt", [-2, -7], [4, 7]))
        );
    }

    #[test]
    fn a_grid_sheets_marks_are_on_its_cells() {
        // Two clips facing two ways, three columns: clip 1 facing 1 is row 3, cells 9 to 11.
        let mut sheet = SpriteSheetIr {
            rgba: vec![0; 3 * 4 * 4],
            texture_size: [3, 4],
            directions: 2,
            clips: vec![idle(), idle()],
            marks: vec![point(10, "muzzle", [0, -1]), point(11, "muzzle", [1, -1])],
            ..grid()
        };
        assert_eq!(sheet.frame_index(1, 1, 1), Some(10));
        assert_eq!(
            sheet.marks_at(1, 1, 150)[0].shape,
            MarkShape::Point([0, -1])
        );
        assert!(sheet.marks_at(1, 0, 150).is_empty());
        assert_eq!(SpriteSheetIr::decode(&sheet.encode()).unwrap(), sheet);
        // Cell 12 is past the two clips' four rows of three.
        sheet.marks.push(point(12, "muzzle", [0, 0]));
        let err = sheet.check().unwrap_err().to_string();
        assert!(err.contains("on frame 12, but the sheet has 12"), "{err}");
    }

    #[test]
    fn marks_out_of_order_twice_or_out_of_range_are_refused() {
        let refused = |marks: Vec<SheetMark>| -> String {
            let sheet = SpriteSheetIr { marks, ..table() };
            let err = sheet.check().unwrap_err().to_string();
            let decoded = SpriteSheetIr::decode(&sheet.encode())
                .unwrap_err()
                .to_string();
            assert_eq!(err, decoded, "decode checks too");
            err
        };
        let err = refused(vec![point(1, "a", [0, 0]), point(0, "b", [0, 0])]);
        assert!(err.contains("not in order of frame and name"), "{err}");
        let err = refused(vec![point(0, "b", [0, 0]), point(0, "a", [0, 0])]);
        assert!(err.contains("not in order"), "{err}");
        let err = refused(vec![point(0, "a", [0, 0]), rect(0, "a", [0, 0], [1, 1])]);
        assert!(err.contains("frame 0 has two marks named \"a\""), "{err}");
        let err = refused(vec![point(2, "a", [0, 0])]);
        assert!(err.contains("on frame 2, but the sheet has 2"), "{err}");
        let err = refused(vec![point(0, "", [0, 0])]);
        assert!(err.contains("not 1 to 64 bytes"), "{err}");
        let err = refused(vec![point(0, &"x".repeat(65), [0, 0])]);
        assert!(err.contains("not 1 to 64 bytes"), "{err}");
        let err = refused(vec![rect(0, "a", [0, 0], [0, 3])]);
        assert!(err.contains("empty rect"), "{err}");
        // An edge past the bound, though its corner is inside.
        let err = refused(vec![rect(0, "a", [MAX_SHEET_ANCHOR - 1, 0], [2, 1])]);
        assert!(err.contains("reaches past 16777216 pixels"), "{err}");
        let err = refused(vec![point(0, "a", [0, i32::MIN])]);
        assert!(err.contains("reaches past"), "{err}");
        // At the bound is inside.
        let sheet = SpriteSheetIr {
            marks: vec![rect(
                0,
                "a",
                [-MAX_SHEET_ANCHOR, 0],
                [2 * MAX_SHEET_ANCHOR as u32, 1],
            )],
            ..table()
        };
        assert_eq!(sheet.check(), Ok(()));
    }

    #[test]
    fn hostile_marks_are_refused_before_allocating() {
        // The marks count is the four bytes after the clips; a count past the bound, with the
        // bytes to back it, and one the bytes cannot hold.
        let sheet = table();
        let base = sheet.encode();
        let at = base.len() - (4 + sheet.rgba.len()) - 4;
        let with_count = |count: u32, pad: usize| {
            let mut bytes = base[..at].to_vec();
            bytes.extend_from_slice(&count.to_le_bytes());
            bytes.resize(bytes.len() + pad, 0);
            bytes.extend_from_slice(&base[at + 4..]);
            bytes
        };
        let many = with_count(
            (MAX_SHEET_MARKS + 1) as u32,
            (MAX_SHEET_MARKS + 1) * MIN_MARK_BYTES,
        );
        let err = SpriteSheetIr::decode(&many).unwrap_err().to_string();
        assert!(err.contains("marks is more than 131072"), "{err}");
        let err = SpriteSheetIr::decode(&with_count(u32::MAX, 0))
            .unwrap_err()
            .to_string();
        assert!(err.contains("length past the end"), "{err}");
        // An unknown shape.
        let mut bytes = marked().encode();
        let shape = bytes
            .windows(6)
            .position(|w| w == b"\x04\0\0\0hu")
            .expect("the first mark's name")
            + 8;
        bytes[shape] = 9;
        let err = SpriteSheetIr::decode(&bytes).unwrap_err().to_string();
        assert!(err.contains("bad mark shape"), "{err}");
        // Every cut of a marked record errors.
        let bytes = marked().encode();
        for cut in 0..bytes.len() {
            assert!(SpriteSheetIr::decode(&bytes[..cut]).is_err());
        }
    }
}
