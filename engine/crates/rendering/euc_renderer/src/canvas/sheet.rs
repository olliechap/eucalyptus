//! Sprite sheets: a table of frame rectangles in a canvas texture, grouped into clips with one
//! run of frames per facing; a grid of frames of one size is one way to build it.

use euc_asset_format::check_sheet_table;
pub use euc_asset_format::{SheetClip, SheetFrame, MAX_SHEET_ANCHOR};
use euc_asset_format::{SheetLayout, SpriteSheetIr};

use super::{Canvas2d, CanvasQuad, CanvasTexture};

/// Which row of a sheet faces which way. Angles are radians from +x toward +y (y down), so they
/// grow clockwise as seen: 0 is right, π/2 is down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionOrder {
    /// The angle row 0 faces.
    pub first: f32,
    /// Whether each next row turns clockwise as seen.
    pub clockwise: bool,
}

impl DirectionOrder {
    /// Down first, then counter-clockwise as seen: S, SE, E, NE, N, NW, W, SW.
    pub const DOWN_CCW: Self = Self {
        first: std::f32::consts::FRAC_PI_2,
        clockwise: false,
    };
}

/// How many times the texture's texels the distinct frames' areas may sum to before
/// `with_bounds` refuses to scan them. A grid sums to exactly 1, and a packed atlas does not
/// overlap.
pub const MAX_BOUNDS_COVERAGE: u64 = 4;

/// The most frames [`SpriteSheet::new`] builds a grid of, checked before it allocates the table,
/// so a cooked sheet of tiny frames in a huge texture is refused rather than built.
pub const MAX_GRID_FRAMES: u64 = 1 << 20;

/// Frames in a texture, grouped into clips with one run of frames per facing (REND-24). A grid
/// of frames of one size ([`SpriteSheet::new`]) and any packed layout
/// ([`SpriteSheet::from_table`]) draw through the same table.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteSheet {
    texture: CanvasTexture,
    texture_size: [u32; 2],
    /// Facings per clip: 1, 2, 4, 8 or 16.
    directions: u32,
    order: DirectionOrder,
    frames: Vec<SheetFrame>,
    /// At least one, each with `directions` runs of one length.
    clips: Vec<SheetClip>,
    /// Opaque bounds per frame; empty until [`SpriteSheet::with_bounds`].
    bounds: Vec<Option<[u32; 4]>>,
}

fn check_facings(directions: u32, order: DirectionOrder) -> Result<(), String> {
    if !order.first.is_finite() {
        return Err(format!(
            "a sprite sheet's first direction is {}, not a finite angle",
            order.first
        ));
    }
    if ![1, 2, 4, 8, 16].contains(&directions) {
        return Err(format!(
            "a sprite sheet has 1, 2, 4, 8 or 16 directions, not {directions}"
        ));
    }
    Ok(())
}

/// The table checks shared by both constructors, in `euc_asset_format` with the cooked record
/// (APIPE-20). Errors name the first failing frame or clip in table order.
fn check_table(
    texture_size: [u32; 2],
    frames: &[SheetFrame],
    clips: &[SheetClip],
    directions: u32,
) -> Result<(), String> {
    check_sheet_table(texture_size, frames, clips, directions)
}

impl SpriteSheet {
    /// A grid: frames of one size, `directions` rows per clip, frames along each row, clips
    /// stacked down the texture. Its clips are unnamed.
    pub fn new(
        texture: CanvasTexture,
        texture_size: [u32; 2],
        frame: [u32; 2],
        directions: u32,
        order: DirectionOrder,
        anchor: [i32; 2],
    ) -> Result<Self, String> {
        let [tw, th] = texture_size;
        let [fw, fh] = frame;
        if fw == 0 || fh == 0 {
            return Err("a sprite sheet's frame needs a size above 0".into());
        }
        if tw == 0 || th == 0 || tw % fw != 0 || th % fh != 0 {
            return Err(format!(
                "a {fw}x{fh} frame does not divide a {tw}x{th} texture"
            ));
        }
        check_facings(directions, order)?;
        let rows = th / fh;
        if rows % directions != 0 {
            return Err(format!(
                "{rows} rows of frames are not whole clips of {directions} directions"
            ));
        }
        let cells = u64::from(tw / fw) * u64::from(rows);
        if cells > MAX_GRID_FRAMES {
            return Err(format!(
                "a {fw}x{fh} frame cuts a {tw}x{th} texture into {cells} frames, past \
                 {MAX_GRID_FRAMES}"
            ));
        }
        let (frames, clips) = grid_table(texture_size, frame, directions, anchor);
        check_table(texture_size, &frames, &clips, directions)?;
        Ok(Self {
            texture,
            texture_size,
            directions,
            order,
            frames,
            clips,
            bounds: Vec::new(),
        })
    }

    /// Any packed layout. Every rect is non-empty and inside the texture, there is at least one
    /// clip, every clip has `directions` non-empty runs of one length whose indices name frames,
    /// clip names are unique (an empty name may repeat), and anchors are within
    /// [`MAX_SHEET_ANCHOR`].
    pub fn from_table(
        texture: CanvasTexture,
        texture_size: [u32; 2],
        frames: Vec<SheetFrame>,
        clips: Vec<SheetClip>,
        directions: u32,
        order: DirectionOrder,
    ) -> Result<Self, String> {
        check_facings(directions, order)?;
        check_table(texture_size, &frames, &clips, directions)?;
        Ok(Self {
            texture,
            texture_size,
            directions,
            order,
            frames,
            clips,
            bounds: Vec::new(),
        })
    }

    /// Uploads a cooked sheet's texture to `canvas` and returns the sheet, with opaque bounds
    /// (APIPE-17). A grid record is checked as [`SpriteSheet::new`] checks it and its clips take
    /// the IR's names (REND-24); a packed record is checked as [`SpriteSheet::from_table`]
    /// checks it (APIPE-20). Nothing is uploaded until the sheet passes.
    pub fn from_ir(canvas: &Canvas2d, ir: &SpriteSheetIr) -> Result<SpriteSheet, String> {
        ir.check().map_err(|e| e.to_string())?;
        let order = DirectionOrder {
            first: ir.first,
            clockwise: ir.clockwise,
        };
        let checked = match &ir.layout {
            SheetLayout::Grid { frame, anchor } => {
                let mut checked = Self::new(
                    CanvasTexture(u32::MAX),
                    ir.texture_size,
                    *frame,
                    ir.directions,
                    order,
                    *anchor,
                )?;
                if checked.clips.len() != ir.clips.len() {
                    return Err(format!(
                        "the sheet's texture holds {} clips but it names {}",
                        checked.clips.len(),
                        ir.clips.len()
                    ));
                }
                for (clip, named) in checked.clips.iter_mut().zip(&ir.clips) {
                    clip.name.clone_from(&named.name);
                }
                check_table(
                    ir.texture_size,
                    &checked.frames,
                    &checked.clips,
                    ir.directions,
                )?;
                checked
            }
            SheetLayout::Table { frames, runs } => {
                if runs.len() != ir.clips.len() {
                    return Err(format!(
                        "the sheet's table has runs for {} clips but it names {}",
                        runs.len(),
                        ir.clips.len()
                    ));
                }
                let clips = ir
                    .clips
                    .iter()
                    .zip(runs)
                    .map(|(clip, runs)| SheetClip {
                        name: clip.name.clone(),
                        runs: runs.clone(),
                    })
                    .collect();
                Self::from_table(
                    CanvasTexture(u32::MAX),
                    ir.texture_size,
                    frames.clone(),
                    clips,
                    ir.directions,
                    order,
                )?
            }
        };
        let [w, h] = ir.texture_size;
        let texture = canvas.add_texture(w, h, ir.rgba.clone())?;
        checked
            .with_texture(texture)
            .with_bounds(&ir.rgba)
            .inspect_err(|_| canvas.remove_texture(texture))
    }

    pub fn texture(&self) -> CanvasTexture {
        self.texture
    }

    /// The same layout drawn from another texture (a recoloured copy).
    pub fn with_texture(mut self, texture: CanvasTexture) -> Self {
        self.texture = texture;
        self
    }

    pub fn directions(&self) -> u32 {
        self.directions
    }

    pub fn order(&self) -> DirectionOrder {
        self.order
    }

    /// The number of clips.
    pub fn clips(&self) -> u32 {
        self.clips.len() as u32
    }

    /// The clip with this name; `None` for `""`, which is unnamed.
    pub fn clip_named(&self, name: &str) -> Option<u32> {
        if name.is_empty() {
            return None;
        }
        self.clips
            .iter()
            .position(|c| c.name == name)
            .map(|i| i as u32)
    }

    /// Frames in each of a clip's runs, with the clip clamped as in `quad`.
    pub fn frame_count(&self, clip: u32) -> u32 {
        self.run(clip, 0).len() as u32
    }

    /// The index into [`SpriteSheet::frames`] that `quad` draws, clamped as it clamps.
    pub fn frame_index(&self, clip: u32, direction: u32, frame: u32) -> u32 {
        let run = self.run(clip, direction);
        run[(frame as usize).min(run.len() - 1)]
    }

    pub fn frames(&self) -> &[SheetFrame] {
        &self.frames
    }

    pub fn clip_table(&self) -> &[SheetClip] {
        &self.clips
    }

    /// Opaque bounds of every frame (alpha above 0), from the texture's RGBA. Each distinct
    /// rect is scanned once, and a table whose distinct rects' areas sum to more than
    /// [`MAX_BOUNDS_COVERAGE`] times the texture's texels is refused.
    pub fn with_bounds(mut self, rgba: &[u8]) -> Result<Self, String> {
        let [tw, th] = self.texture_size;
        let texels = u64::from(tw) * u64::from(th);
        let need = texels
            .checked_mul(4)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| format!("a {tw}x{th} RGBA sheet is too large to hold"))?;
        if rgba.len() != need {
            return Err(format!(
                "a {tw}x{th} RGBA sheet needs {need} bytes, got {}",
                rgba.len()
            ));
        }
        let mut rects: Vec<[u32; 4]> = self.frames.iter().map(|f| f.rect).collect();
        rects.sort_unstable();
        rects.dedup();
        let area = rects
            .iter()
            .map(|r| u64::from(r[2]) * u64::from(r[3]))
            .fold(0u64, u64::saturating_add);
        if area > MAX_BOUNDS_COVERAGE * texels {
            return Err(format!(
                "the sprite sheet's distinct frames cover {area} texels, past \
                 {MAX_BOUNDS_COVERAGE} times its {texels}"
            ));
        }
        let scanned: Vec<Option<[u32; 4]>> = rects
            .iter()
            .map(|&[fx, fy, fw, fh]| {
                let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
                for y in 0..fh {
                    let row = (fy + y) as usize * tw as usize;
                    for x in 0..fw {
                        if rgba[(row + (fx + x) as usize) * 4 + 3] > 0 {
                            x0 = x0.min(x);
                            y0 = y0.min(y);
                            x1 = x1.max(x + 1);
                            y1 = y1.max(y + 1);
                        }
                    }
                }
                (x0 != u32::MAX).then(|| [x0, y0, x1 - x0, y1 - y0])
            })
            .collect();
        self.bounds = self
            .frames
            .iter()
            .map(|f| scanned[rects.binary_search(&f.rect).expect("every rect was kept")])
            .collect();
        Ok(self)
    }

    /// The direction index nearest a heading (x right, y down); a zero heading gives 0.
    pub fn direction_for(&self, heading: [f32; 2]) -> u32 {
        let n = self.directions.max(1);
        if n == 1 || (heading[0] == 0.0 && heading[1] == 0.0) {
            return 0;
        }
        let tau = std::f32::consts::TAU;
        let step = tau / n as f32;
        let mut turn = heading[1].atan2(heading[0]) - self.order.first;
        if !self.order.clockwise {
            turn = -turn;
        }
        // Rows are centred on their angles, so the nearest one is the rounded step.
        let row = (turn.rem_euclid(tau) / step).round() as u32;
        row % n
    }

    /// The quad for `clip`, `direction` and `frame`, with its frame's anchor at canvas pixel
    /// `at`. Out of range indices are clamped to the last. The quad turns about its anchor.
    pub fn quad(&self, clip: u32, direction: u32, frame: u32, at: [i32; 2]) -> CanvasQuad {
        let f = self.frames[self.frame_index(clip, direction, frame) as usize];
        CanvasQuad::new(
            self.texture,
            f.rect,
            [
                at[0].saturating_sub(f.anchor[0]),
                at[1].saturating_sub(f.anchor[1]),
            ],
        )
        .pivoted([f.anchor[0] as f32, f.anchor[1] as f32])
    }

    /// x, y, width and height of the frame's opaque texels, from the frame's top-left, if
    /// computed and not empty. A frame past the run has none, while `quad` clamps it.
    pub fn opaque_bounds(&self, clip: u32, direction: u32, frame: u32) -> Option<[u32; 4]> {
        let index = *self.run(clip, direction).get(frame as usize)?;
        self.bounds.get(index as usize).copied().flatten()
    }

    fn run(&self, clip: u32, direction: u32) -> &[u32] {
        // Both constructors check there is a clip and that every clip has `directions`
        // non-empty runs.
        let clip = &self.clips[(clip as usize).min(self.clips.len() - 1)];
        &clip.runs[(direction as usize).min(clip.runs.len() - 1)]
    }
}

/// REND-22's grid as a table: frame `row * columns + column` at `[column * fw, row * fh, fw,
/// fh]`, and unnamed clip `c` whose run `d` is row `c * directions + d`.
fn grid_table(
    texture_size: [u32; 2],
    frame: [u32; 2],
    directions: u32,
    anchor: [i32; 2],
) -> (Vec<SheetFrame>, Vec<SheetClip>) {
    let [fw, fh] = frame;
    let (columns, rows) = (texture_size[0] / fw, texture_size[1] / fh);
    let frames = (0..rows)
        .flat_map(|row| {
            (0..columns).map(move |column| SheetFrame::new([column * fw, row * fh, fw, fh], anchor))
        })
        .collect();
    let clips = (0..rows / directions)
        .map(|clip| SheetClip {
            name: String::new(),
            runs: (0..directions)
                .map(|d| {
                    let row = clip * directions + d;
                    (row * columns..(row + 1) * columns).collect()
                })
                .collect(),
        })
        .collect();
    (frames, clips)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    fn sheet(directions: u32, order: DirectionOrder) -> SpriteSheet {
        SpriteSheet::new(
            CanvasTexture(1),
            [64, 16 * directions],
            [16, 16],
            directions,
            order,
            [8, 14],
        )
        .unwrap()
    }

    fn heading(angle: f32) -> [f32; 2] {
        [angle.cos(), angle.sin()]
    }

    #[test]
    fn direction_for_picks_the_nearest_row() {
        // DOWN_CCW with 8 rows: S, SE, E, NE, N, NW, W, SW.
        let s = sheet(8, DirectionOrder::DOWN_CCW);
        assert_eq!(s.direction_for([0.0, 1.0]), 0, "down");
        assert_eq!(s.direction_for([1.0, 1.0]), 1, "down-right");
        assert_eq!(s.direction_for([1.0, 0.0]), 2, "right");
        assert_eq!(s.direction_for([1.0, -1.0]), 3, "up-right");
        assert_eq!(s.direction_for([0.0, -1.0]), 4, "up");
        assert_eq!(s.direction_for([-1.0, -1.0]), 5, "up-left");
        assert_eq!(s.direction_for([-1.0, 0.0]), 6, "left");
        assert_eq!(s.direction_for([-1.0, 1.0]), 7, "down-left");
        // A zero heading is row 0.
        assert_eq!(s.direction_for([0.0, 0.0]), 0);
        // Boundaries: rows are centred on their angles, so the split between down (π/2) and
        // down-right (π/4) is at 3π/8.
        let edge = 3.0 * PI / 8.0;
        assert_eq!(s.direction_for(heading(edge + 0.01)), 0);
        assert_eq!(s.direction_for(heading(edge - 0.01)), 1);
        // 4 rows: down, right, up, left, each a quarter wide.
        let s = sheet(4, DirectionOrder::DOWN_CCW);
        assert_eq!(s.direction_for(heading(FRAC_PI_2 + FRAC_PI_4 - 0.01)), 0);
        assert_eq!(s.direction_for(heading(FRAC_PI_2 + FRAC_PI_4 + 0.01)), 3);
        assert_eq!(s.direction_for(heading(FRAC_PI_4 + 0.01)), 0);
        assert_eq!(s.direction_for(heading(FRAC_PI_4 - 0.01)), 1);
        assert_eq!(s.direction_for([0.0, -3.0]), 2);
        // 16 rows: every centre maps to its own row.
        let s = sheet(16, DirectionOrder::DOWN_CCW);
        for row in 0..16 {
            let angle = FRAC_PI_2 - row as f32 * PI / 8.0;
            assert_eq!(s.direction_for(heading(angle)), row, "row {row}");
            assert_eq!(s.direction_for(heading(angle + 0.15)), row, "row {row} +");
            assert_eq!(s.direction_for(heading(angle - 0.15)), row, "row {row} -");
        }
        // One row faces everywhere.
        assert_eq!(
            sheet(1, DirectionOrder::DOWN_CCW).direction_for([1.0, 0.0]),
            0
        );
    }

    #[test]
    fn direction_order_is_clockwise_on_screen() {
        let order = DirectionOrder {
            first: 0.0,
            clockwise: true,
        };
        let s = sheet(4, order);
        // Row 1 of 4 faces π/2 past `first`: from right, clockwise as seen, is down.
        assert_eq!(s.direction_for(heading(FRAC_PI_2)), 1);
        assert_eq!(s.direction_for([0.0, 1.0]), 1);
        assert_eq!(s.direction_for([-1.0, 0.0]), 2);
        assert_eq!(s.direction_for([0.0, -1.0]), 3);
        // The counter-clockwise order from the same start goes up first.
        let s = sheet(
            4,
            DirectionOrder {
                first: 0.0,
                clockwise: false,
            },
        );
        assert_eq!(s.direction_for([0.0, -1.0]), 1);
    }

    #[test]
    fn sheet_quad_places_the_anchor() {
        let s = sheet(4, DirectionOrder::DOWN_CCW);
        let q = s.quad(0, 2, 3, [100, 50]);
        assert_eq!(q.src, [48, 32, 16, 16]);
        // The anchor pixel (8, 14) sits on (100, 50).
        assert_eq!(q.dst, [92, 36]);
        assert_eq!(q.size, [16, 16]);
        assert_eq!(q.pivot, [8.0, 14.0]);
        // Clips stack below the directions; out of range indices clamp.
        let s = SpriteSheet::new(
            CanvasTexture(1),
            [32, 64],
            [16, 16],
            2,
            DirectionOrder::DOWN_CCW,
            [0, 0],
        )
        .unwrap();
        assert_eq!(s.clips(), 2);
        assert_eq!(s.quad(1, 1, 0, [0, 0]).src, [0, 48, 16, 16]);
        assert_eq!(s.quad(9, 9, 9, [0, 0]).src, [16, 48, 16, 16]);
    }

    #[test]
    fn sheet_rejects_a_frame_that_does_not_divide() {
        let new = |size: [u32; 2], frame: [u32; 2], dirs: u32| {
            SpriteSheet::new(
                CanvasTexture(0),
                size,
                frame,
                dirs,
                DirectionOrder::DOWN_CCW,
                [0, 0],
            )
        };
        assert!(new([64, 64], [16, 16], 4).is_ok());
        assert!(new([64, 64], [15, 16], 1).is_err());
        assert!(new([64, 64], [16, 10], 1).is_err());
        assert!(new([64, 64], [0, 16], 1).is_err());
        assert!(new([64, 64], [16, 16], 3).is_err(), "3 directions");
        assert!(new([64, 48], [16, 16], 2).is_err(), "3 rows, 2 directions");
    }

    #[test]
    fn opaque_bounds_from_rgba() {
        // Two 4x4 frames side by side: the first has texels at (1, 2) and (2, 3), the second is
        // empty.
        let mut rgba = vec![0u8; 8 * 4 * 4];
        for (x, y) in [(1u32, 2u32), (2, 3)] {
            rgba[((y * 8 + x) * 4 + 3) as usize] = 255;
        }
        let s = SpriteSheet::new(
            CanvasTexture(0),
            [8, 4],
            [4, 4],
            1,
            DirectionOrder::DOWN_CCW,
            [0, 0],
        )
        .unwrap();
        assert_eq!(s.opaque_bounds(0, 0, 0), None, "not computed yet");
        assert!(s.clone().with_bounds(&rgba[4..]).is_err());
        let s = s.with_bounds(&rgba).unwrap();
        assert_eq!(s.opaque_bounds(0, 0, 0), Some([1, 2, 2, 2]));
        assert_eq!(s.opaque_bounds(0, 0, 1), None, "empty frame");
        assert_eq!(s.opaque_bounds(0, 0, 2), None, "no such frame");
    }

    #[test]
    fn clips_stack_below_their_directions() {
        // 2 clips of 4 directions, 3 frames of 16x8 each.
        let order = DirectionOrder::DOWN_CCW;
        let s = SpriteSheet::new(CanvasTexture(1), [48, 64], [16, 8], 4, order, [0, 0]).unwrap();
        assert_eq!(s.clips(), 2);
        assert_eq!(
            s.quad(1, 0, 0, [0, 0]).src,
            [0, 32, 16, 8],
            "clip 1, direction 0 is row 4"
        );
        assert_eq!(s.quad(0, 1, 2, [0, 0]).src, [32, 8, 16, 8]);
        assert_eq!(s.quad(1, 3, 1, [0, 0]).src, [16, 56, 16, 8]);
        // Only the direction count refuses these: the rows are whole clips.
        let new = |size, directions| {
            SpriteSheet::new(CanvasTexture(1), size, [16, 16], directions, order, [0, 0])
        };
        assert!(new([16, 48], 3).is_err());
        assert!(new([16, 512], 32).is_err());
        let nan = DirectionOrder {
            first: f32::NAN,
            clockwise: false,
        };
        assert!(SpriteSheet::new(CanvasTexture(1), [16, 16], [16, 16], 1, nan, [0, 0]).is_err());
    }

    #[test]
    fn opaque_bounds_follow_rows_and_columns() {
        // 2 directions of 2 frames, each 4x2: texture 8x4. One texel at (3, 1) of direction 1,
        // frame 1.
        let mut rgba = vec![0u8; 8 * 4 * 4];
        rgba[(3 * 8 + 7) * 4 + 3] = 255;
        let s = SpriteSheet::new(
            CanvasTexture(0),
            [8, 4],
            [4, 2],
            2,
            DirectionOrder::DOWN_CCW,
            [0, 0],
        )
        .unwrap()
        .with_bounds(&rgba)
        .unwrap();
        assert_eq!(s.opaque_bounds(0, 1, 1), Some([3, 1, 1, 1]));
        assert_eq!(s.opaque_bounds(0, 0, 1), None);
        assert_eq!(s.opaque_bounds(0, 1, 0), None);
    }

    /// Each row faces where `rotated` by its angle turns +x, so the two share one convention.
    #[test]
    fn direction_rows_face_where_rotated_turns_x() {
        let orders = [
            DirectionOrder::DOWN_CCW,
            DirectionOrder {
                first: 0.3,
                clockwise: true,
            },
        ];
        for order in orders {
            let s =
                SpriteSheet::new(CanvasTexture(1), [16, 128], [16, 16], 8, order, [0, 0]).unwrap();
            let sign = if order.clockwise { 1.0 } else { -1.0 };
            for row in 0..8 {
                let angle = order.first + sign * row as f32 * std::f32::consts::TAU / 8.0;
                let [a, b, _, _] = CanvasQuad::new(CanvasTexture(0), [0, 0, 1, 1], [0, 0])
                    .rotated(angle)
                    .transform;
                assert_eq!(s.direction_for([a, b]), row, "{order:?} row {row}");
            }
        }
    }

    /// The table a grid sheet builds, written out by hand, with named clips.
    fn grid_by_hand(
        size: [u32; 2],
        frame: [u32; 2],
        directions: u32,
    ) -> (Vec<SheetFrame>, Vec<SheetClip>) {
        let [fw, fh] = frame;
        let (columns, rows) = (size[0] / fw, size[1] / fh);
        let frames = (0..rows)
            .flat_map(|row| {
                (0..columns).map(move |c| SheetFrame::new([c * fw, row * fh, fw, fh], [8, 14]))
            })
            .collect();
        let clips = (0..rows / directions)
            .map(|clip| SheetClip {
                name: format!("clip{clip}"),
                runs: (0..directions)
                    .map(|d| {
                        let row = clip * directions + d;
                        (row * columns..(row + 1) * columns).collect()
                    })
                    .collect(),
            })
            .collect();
        (frames, clips)
    }

    #[test]
    fn a_grid_sheet_gives_the_same_quads_through_the_table() {
        for directions in [1, 4, 8] {
            let size = [64, 16 * directions * 2];
            let mut rgba = vec![0u8; (size[0] * size[1] * 4) as usize];
            for (i, texel) in rgba.chunks_mut(4).enumerate() {
                texel[3] = (i % 7 == 0) as u8 * 255;
            }
            let order = DirectionOrder::DOWN_CCW;
            let grid =
                SpriteSheet::new(CanvasTexture(3), size, [16, 16], directions, order, [8, 14])
                    .unwrap()
                    .with_bounds(&rgba)
                    .unwrap();
            assert_eq!(grid.clips(), 2);
            let (frames, clips) = grid_by_hand(size, [16, 16], directions);
            let table =
                SpriteSheet::from_table(CanvasTexture(3), size, frames, clips, directions, order)
                    .unwrap()
                    .with_bounds(&rgba)
                    .unwrap();
            for clip in 0..4 {
                for direction in 0..directions + 2 {
                    for frame in 0..6 {
                        let q = grid.quad(clip, direction, frame, [40, 30]);
                        assert_eq!(q, table.quad(clip, direction, frame, [40, 30]));
                        // REND-22's layout: row `clip * directions + direction`, clamped.
                        let row = clip.min(1) * directions + direction.min(directions - 1);
                        assert_eq!(q.src, [frame.min(3) * 16, row * 16, 16, 16]);
                        assert_eq!(
                            grid.opaque_bounds(clip, direction, frame),
                            table.opaque_bounds(clip, direction, frame)
                        );
                    }
                }
            }
            // Grid clips are unnamed.
            assert_eq!(grid.clip_named(""), None);
            assert!(grid.clip_table().iter().all(|c| c.name.is_empty()));
            assert_eq!(table.clip_named("clip1"), Some(1));
            assert_eq!(grid.frame_count(0), 4);
        }
    }

    #[test]
    fn a_packed_sheet_draws_each_frame_from_its_own_rectangle() {
        // A 40x24 atlas: "walk" has 3 frames a facing, "jump" 5, of other sizes and anchors.
        let f = |x, y, w, h, ax, ay| SheetFrame::new([x, y, w, h], [ax, ay]);
        let frames = vec![
            f(0, 0, 8, 12, 4, 11),
            f(8, 0, 8, 12, 4, 11),
            f(16, 0, 9, 12, 4, 11),
            f(0, 12, 6, 10, 3, 9),
            f(6, 12, 6, 10, 3, 9),
            f(12, 12, 6, 10, 3, 9),
            f(25, 0, 10, 14, 5, 13),
            f(25, 14, 10, 10, 5, 9),
        ];
        let clips = vec![
            SheetClip {
                name: "walk".into(),
                runs: vec![vec![0, 1, 2], vec![3, 4, 5]],
            },
            SheetClip {
                name: "jump".into(),
                runs: vec![vec![6, 7, 7, 6, 0], vec![7, 6, 7, 6, 7]],
            },
        ];
        let mut rgba = vec![0u8; 40 * 24 * 4];
        // One opaque texel at (27, 16): frame 7's (2, 2).
        rgba[(16 * 40 + 27) * 4 + 3] = 255;
        let s = SpriteSheet::from_table(
            CanvasTexture(5),
            [40, 24],
            frames,
            clips,
            2,
            DirectionOrder::DOWN_CCW,
        )
        .unwrap()
        .with_bounds(&rgba)
        .unwrap();
        assert_eq!(
            (s.clips(), s.clip_named("jump"), s.clip_named("run")),
            (2, Some(1), None)
        );
        assert_eq!(
            (s.frame_count(0), s.frame_count(1), s.frame_count(9)),
            (3, 5, 5)
        );
        assert_eq!(s.frame_index(1, 1, 0), 7);
        let q = s.quad(0, 0, 2, [100, 50]);
        assert_eq!((q.src, q.dst, q.size), ([16, 0, 9, 12], [96, 39], [9, 12]));
        assert_eq!(q.pivot, [4.0, 11.0]);
        let q = s.quad(1, 0, 1, [100, 50]);
        assert_eq!(
            (q.src, q.dst, q.pivot),
            ([25, 14, 10, 10], [95, 41], [5.0, 9.0])
        );
        // Past a run, the run's last frame; past the clips and facings, the last of each.
        assert_eq!(s.quad(0, 1, 9, [0, 0]).src, [12, 12, 6, 10]);
        assert_eq!(s.frame_index(9, 9, 9), 7);
        assert_eq!(s.quad(9, 9, 9, [0, 0]).src, [25, 14, 10, 10]);
        // Bounds are measured within each frame's rect, shared frames alike.
        assert_eq!(s.opaque_bounds(1, 0, 1), Some([2, 2, 1, 1]));
        assert_eq!(s.opaque_bounds(1, 1, 0), Some([2, 2, 1, 1]));
        assert_eq!(s.opaque_bounds(1, 0, 0), None);
        // Past the run, `opaque_bounds` is `None` while `quad` clamps.
        assert_eq!(s.opaque_bounds(1, 1, 5), None);
        assert_eq!(s.opaque_bounds(0, 0, 3), None, "past the run");
    }

    #[test]
    fn a_frame_table_is_checked() {
        let ok = SheetFrame::new([0, 0, 4, 4], [0, 0]);
        let clip = |name: &str, runs: Vec<Vec<u32>>| SheetClip {
            name: name.into(),
            runs,
        };
        let build = |frames: Vec<SheetFrame>, clips: Vec<SheetClip>, directions: u32| {
            SpriteSheet::from_table(
                CanvasTexture(0),
                [8, 8],
                frames,
                clips,
                directions,
                DirectionOrder::DOWN_CCW,
            )
        };
        let one = || vec![clip("a", vec![vec![0]])];
        assert!(build(vec![ok], one(), 1).is_ok());
        let bad_frames = [
            (SheetFrame::new([6, 0, 4, 4], [0, 0]), "outside"),
            (SheetFrame::new([0, 0, 0, 4], [0, 0]), "empty"),
            (SheetFrame::new([u32::MAX - 1, 0, 4, 4], [0, 0]), "outside"),
            (
                SheetFrame::new([0, 0, 4, 4], [0, MAX_SHEET_ANCHOR + 1]),
                "anchor",
            ),
            (SheetFrame::new([0, 0, 4, 4], [i32::MIN, 0]), "anchor"),
        ];
        for (bad, why) in bad_frames {
            let err = build(vec![ok, bad], one(), 1).unwrap_err();
            assert!(err.contains("frame 1") && err.contains(why), "{err}");
        }
        // An anchor at the limit is accepted.
        let edge = SheetFrame::new([0, 0, 4, 4], [-MAX_SHEET_ANCHOR, MAX_SHEET_ANCHOR]);
        assert!(build(vec![edge], one(), 1).is_ok());
        let cases = [
            (vec![clip("a", vec![vec![1]])], 1, "frame 1"),
            (vec![clip("a", vec![vec![0], vec![0]])], 1, "2 runs"),
            (vec![clip("a", vec![vec![]])], 1, "no frames"),
            (
                vec![clip("b", vec![vec![0, 0], vec![0]])],
                2,
                "clip \"b\" has 1 frames facing 1",
            ),
            (
                vec![clip("a", vec![vec![0]]), clip("a", vec![vec![0]])],
                1,
                "two sprite sheet clips",
            ),
            (vec![], 1, "at least one clip"),
            (vec![clip("a", vec![vec![0]; 3])], 3, "not 3"),
        ];
        for (clips, directions, want) in cases {
            let err = build(vec![ok], clips, directions).unwrap_err();
            assert!(err.contains(want), "{err}");
        }
        // Unnamed clips may repeat.
        assert!(build(
            vec![ok],
            vec![clip("", vec![vec![0]]), clip("", vec![vec![0]])],
            1
        )
        .is_ok());
        // The first failure in table order is the one reported.
        let err = build(
            vec![
                ok,
                SheetFrame::new([9, 9, 1, 1], [0, 0]),
                SheetFrame::new([0, 0, 0, 0], [0, 0]),
            ],
            vec![clip("x", vec![vec![7]])],
            1,
        )
        .unwrap_err();
        assert!(err.contains("frame 1"), "{err}");
        // Counts past u32 are refused: `euc_asset_format`'s `counts_past_u32_are_refused`.
        // The grid keeps its own messages, and refuses an absurd anchor too.
        let err = SpriteSheet::new(
            CanvasTexture(0),
            [8, 8],
            [4, 4],
            1,
            DirectionOrder::DOWN_CCW,
            [MAX_SHEET_ANCHOR + 1, 0],
        )
        .unwrap_err();
        assert!(err.contains("anchor"), "{err}");
    }

    #[test]
    fn with_bounds_is_bounded() {
        let rgba = vec![255u8; 4 * 4 * 4];
        let at = |x: u32, w: u32, h: u32| SheetFrame::new([x, 0, w, h], [0, 0]);
        let frames = |extra: Vec<SheetFrame>| {
            let mut f = vec![at(0, 4, 4), at(0, 4, 3), at(0, 3, 4), at(0, 2, 4)];
            f.extend(extra);
            f
        };
        let clips = |n: u32| {
            vec![SheetClip {
                name: String::new(),
                runs: vec![(0..n).collect()],
            }]
        };
        let sheet = |frames: Vec<SheetFrame>| {
            let n = frames.len() as u32;
            SpriteSheet::from_table(
                CanvasTexture(0),
                [4, 4],
                frames,
                clips(n),
                1,
                DirectionOrder::DOWN_CCW,
            )
            .unwrap()
        };
        // 16 + 12 + 12 + 8 = 48, plus 8 + 8 is 64: exactly 4x. One texel more is past it.
        let at_cap = sheet(frames(vec![at(1, 2, 4), at(2, 2, 4)]));
        assert!(at_cap.clone().with_bounds(&rgba).is_ok());
        let past = sheet(frames(vec![at(1, 2, 4), at(2, 2, 4), at(3, 1, 1)]));
        let err = past.with_bounds(&rgba).unwrap_err();
        assert!(
            err.contains("65 texels") && err.contains("4 times"),
            "{err}"
        );
        // A repeated rect is scanned once and counts once.
        let repeated = sheet(vec![at(0, 4, 4); 1000]);
        assert!(repeated.with_bounds(&rgba).is_ok());
        assert!(
            at_cap.clone().with_bounds(&rgba[4..]).is_err(),
            "a short buffer"
        );
        let long = [rgba.as_slice(), &[0; 4]].concat();
        assert!(at_cap.with_bounds(&long).is_err(), "a long buffer");
    }

    #[test]
    fn quad_does_not_overflow() {
        let far = SheetFrame::new([0, 0, 4, 4], [MAX_SHEET_ANCHOR, -MAX_SHEET_ANCHOR]);
        let s = SpriteSheet::from_table(
            CanvasTexture(0),
            [4, 4],
            vec![far],
            vec![SheetClip {
                name: String::new(),
                runs: vec![vec![0]],
            }],
            1,
            DirectionOrder::DOWN_CCW,
        )
        .unwrap();
        let q = s.quad(0, 0, 0, [i32::MIN, i32::MAX]);
        assert_eq!(q.dst, [i32::MIN, i32::MAX]);
        let q = s.quad(u32::MAX, u32::MAX, u32::MAX, [0, 0]);
        assert_eq!(q.src, [0, 0, 4, 4]);
        assert_eq!(s.frame_count(u32::MAX), 1);
        assert_eq!(s.opaque_bounds(u32::MAX, u32::MAX, u32::MAX), None);
    }

    #[test]
    fn accessors_and_with_texture() {
        let order = DirectionOrder {
            first: 0.25,
            clockwise: true,
        };
        let s = SpriteSheet::new(CanvasTexture(2), [32, 32], [16, 16], 2, order, [1, 2]).unwrap();
        assert_eq!(
            (s.texture(), s.directions(), s.order()),
            (CanvasTexture(2), 2, order)
        );
        let recoloured = s.clone().with_texture(CanvasTexture(9));
        let (a, b) = (s.quad(0, 1, 1, [5, 5]), recoloured.quad(0, 1, 1, [5, 5]));
        assert_eq!(b.texture, CanvasTexture(9));
        assert_eq!(
            CanvasQuad {
                texture: a.texture,
                ..b
            },
            a
        );
    }

    #[test]
    fn from_ir_matches_new_and_bounds() {
        use euc_asset_format::{ClipIr, ClipMode};
        let mut rgba = vec![0u8; 8 * 4 * 4];
        rgba[((2 * 8 + 1) * 4 + 3) as usize] = 255;
        let clip = ClipIr {
            name: "idle".into(),
            durations_ms: vec![100, 100],
            mode: ClipMode::Forward,
            repeat: None,
            events: Vec::new(),
        };
        let ir = SpriteSheetIr {
            rgba: rgba.clone(),
            texture_size: [8, 4],
            directions: 1,
            first: DirectionOrder::DOWN_CCW.first,
            clockwise: false,
            layout: SheetLayout::Grid {
                frame: [4, 4],
                anchor: [2, 4],
            },
            clips: vec![clip.clone()],
            marks: Vec::new(),
        };
        let canvas = Canvas2d::default();
        let sheet = SpriteSheet::from_ir(&canvas, &ir).unwrap();
        // The grid's table, with the clip named from the IR (REND-24).
        let want = SpriteSheet::from_table(
            sheet.texture(),
            [8, 4],
            vec![
                SheetFrame::new([0, 0, 4, 4], [2, 4]),
                SheetFrame::new([4, 0, 4, 4], [2, 4]),
            ],
            vec![SheetClip {
                name: "idle".into(),
                runs: vec![vec![0, 1]],
            }],
            1,
            DirectionOrder::DOWN_CCW,
        )
        .unwrap()
        .with_bounds(&rgba)
        .unwrap();
        assert_eq!(sheet, want);
        assert_eq!(sheet.clip_named("idle"), Some(0));
        assert_eq!(canvas.texture_size(sheet.texture()), Some((8, 4)));
        assert_eq!(sheet.opaque_bounds(0, 0, 0), Some([1, 2, 1, 1]));
        // A sheet that does not divide, or whose clips do not match its rows, uploads nothing.
        let bad = SpriteSheetIr {
            layout: SheetLayout::Grid {
                frame: [3, 4],
                anchor: [2, 4],
            },
            ..ir.clone()
        };
        assert!(SpriteSheet::from_ir(&canvas, &bad).is_err());
        let two = SpriteSheetIr {
            clips: vec![clip.clone(), clip.clone()],
            ..ir.clone()
        };
        let err = SpriteSheet::from_ir(&canvas, &two).unwrap_err();
        assert!(err.contains("clips"), "{err}");
        // Two clips of one name are refused, before anything is uploaded.
        let ir2 = SpriteSheetIr {
            texture_size: [8, 8],
            rgba: vec![0; 8 * 8 * 4],
            clips: vec![clip.clone(), clip.clone()],
            ..ir.clone()
        };
        let err = SpriteSheet::from_ir(&canvas, &ir2).unwrap_err();
        assert!(err.contains("two sprite sheet clips"), "{err}");
        assert_eq!(
            canvas.texture_size(CanvasTexture(sheet.texture().0 + 1)),
            None
        );
    }

    #[test]
    fn from_ir_builds_a_packed_sheet() {
        use euc_asset_format::{ClipIr, ClipMode};
        let clip = |name: &str, frames: usize| ClipIr {
            name: name.into(),
            durations_ms: vec![100; frames],
            mode: ClipMode::Forward,
            repeat: None,
            events: Vec::new(),
        };
        // Two frames share one rect with their own anchors (one exported frame trimmed to two
        // places); the third is elsewhere.
        let frames = vec![
            SheetFrame::new([0, 0, 2, 2], [1, 2]),
            SheetFrame::new([0, 0, 2, 2], [0, 2]),
            SheetFrame::new([2, 0, 3, 1], [1, 1]),
        ];
        let mut rgba = vec![0u8; 5 * 2 * 4];
        rgba[3] = 255;
        rgba[(2 * 4) + 3] = 255;
        let ir = SpriteSheetIr {
            rgba: rgba.clone(),
            texture_size: [5, 2],
            directions: 2,
            first: 0.0,
            clockwise: true,
            layout: SheetLayout::Table {
                frames: frames.clone(),
                runs: vec![vec![vec![0, 2], vec![1, 2]], vec![vec![2], vec![0]]],
            },
            clips: vec![clip("walk", 2), clip("wave", 1)],
            marks: Vec::new(),
        };
        let canvas = Canvas2d::default();
        let sheet = SpriteSheet::from_ir(&canvas, &ir).unwrap();
        let order = DirectionOrder {
            first: 0.0,
            clockwise: true,
        };
        let want = SpriteSheet::from_table(
            sheet.texture(),
            [5, 2],
            frames,
            vec![
                SheetClip {
                    name: "walk".into(),
                    runs: vec![vec![0, 2], vec![1, 2]],
                },
                SheetClip {
                    name: "wave".into(),
                    runs: vec![vec![2], vec![0]],
                },
            ],
            2,
            order,
        )
        .unwrap()
        .with_bounds(&rgba)
        .unwrap();
        assert_eq!(sheet, want);
        for (c, d, f) in [(0, 0, 0), (0, 0, 1), (0, 1, 0), (1, 0, 0), (1, 1, 0)] {
            assert_eq!(sheet.quad(c, d, f, [10, 10]), want.quad(c, d, f, [10, 10]));
        }
        assert_eq!(sheet.clip_named("wave"), Some(1));
        // Frames sharing a rect are scanned once and read the same bounds.
        assert_eq!(sheet.opaque_bounds(0, 0, 0), Some([0, 0, 1, 1]));
        assert_eq!(sheet.opaque_bounds(0, 1, 0), Some([0, 0, 1, 1]));
        assert_eq!(sheet.opaque_bounds(0, 0, 1), Some([0, 0, 1, 1]));
        // A run shorter than its clip's durations is refused before anything is uploaded.
        let mut short = ir.clone();
        let SheetLayout::Table { runs, .. } = &mut short.layout else {
            unreachable!()
        };
        runs[0][1].pop();
        let err = SpriteSheet::from_ir(&canvas, &short).unwrap_err();
        assert!(err.contains("1 frames facing 1 but 2 durations"), "{err}");
        assert_eq!(
            canvas.texture_size(CanvasTexture(sheet.texture().0 + 1)),
            None
        );
    }

    #[test]
    fn a_grid_is_bounded_before_it_is_built() {
        let new = |side: u32| {
            SpriteSheet::new(
                CanvasTexture(0),
                [side, side],
                [1, 1],
                1,
                DirectionOrder::DOWN_CCW,
                [0, 0],
            )
        };
        // 1024 x 1024 one-texel frames is exactly the cap; one more row is past it.
        assert!(new(1024).is_ok());
        let err = SpriteSheet::new(
            CanvasTexture(0),
            [1024, 1025],
            [1, 1],
            1,
            DirectionOrder::DOWN_CCW,
            [0, 0],
        )
        .unwrap_err();
        assert!(err.contains("1049600 frames"), "{err}");
        // 2^32 frames would overflow a u32 frame index; it is refused without allocating.
        let err = new(65_536).unwrap_err();
        assert!(err.contains("4294967296 frames"), "{err}");
    }
}
