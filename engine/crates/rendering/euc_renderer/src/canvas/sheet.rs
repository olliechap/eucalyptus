//! Sprite sheets: frames of one size in a canvas texture, with rows for facings.

use euc_asset_pipeline::SpriteSheetIr;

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

/// Frames of one size in a texture: `directions` rows per clip (1, 2, 4, 8 or 16), frames along
/// each row, clips stacked down the texture.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteSheet {
    pub texture: CanvasTexture,
    pub frame: [u32; 2],
    pub columns: u32,
    pub directions: u32,
    pub order: DirectionOrder,
    /// The pixel in a frame that sits on the point a quad is placed at (the feet).
    pub anchor: [i32; 2],
    /// Clips in the texture.
    clips: u32,
    /// Opaque bounds per frame, row by row; empty until [`SpriteSheet::with_bounds`].
    bounds: Vec<Option<[u32; 4]>>,
}

impl SpriteSheet {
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
        let rows = th / fh;
        if rows % directions != 0 {
            return Err(format!(
                "{rows} rows of frames are not whole clips of {directions} directions"
            ));
        }
        Ok(Self {
            texture,
            frame,
            columns: tw / fw,
            directions,
            order,
            anchor,
            clips: rows / directions,
            bounds: Vec::new(),
        })
    }

    /// Uploads a cooked sheet's texture to `canvas` and returns the sheet, with opaque bounds
    /// (APIPE-17). The sheet is checked as [`SpriteSheet::new`] checks it before anything is
    /// uploaded.
    pub fn from_ir(canvas: &Canvas2d, ir: &SpriteSheetIr) -> Result<SpriteSheet, String> {
        let order = DirectionOrder {
            first: ir.first,
            clockwise: ir.clockwise,
        };
        let checked = Self::new(
            CanvasTexture(u32::MAX),
            ir.texture_size,
            ir.frame,
            ir.directions,
            order,
            ir.anchor,
        )?;
        if checked.clips as usize != ir.clips.len() {
            return Err(format!(
                "the sheet's texture holds {} clips but it names {}",
                checked.clips,
                ir.clips.len()
            ));
        }
        let [w, h] = ir.texture_size;
        let texture = canvas.add_texture(w, h, ir.rgba.clone())?;
        let sheet = SpriteSheet { texture, ..checked };
        sheet
            .with_bounds(&ir.rgba)
            .inspect_err(|_| canvas.remove_texture(texture))
    }

    /// The number of clips stacked down the texture.
    pub fn clips(&self) -> u32 {
        self.clips
    }

    /// Opaque bounds of every frame (alpha above 0), from the texture's RGBA.
    pub fn with_bounds(mut self, rgba: &[u8]) -> Result<Self, String> {
        let [fw, fh] = self.frame;
        let (tw, rows) = (self.columns * fw, self.clips * self.directions);
        let need = tw as usize * (rows * fh) as usize * 4;
        if rgba.len() != need {
            return Err(format!(
                "a {tw}x{} RGBA sheet needs {need} bytes, got {}",
                rows * fh,
                rgba.len()
            ));
        }
        let mut bounds = Vec::with_capacity((rows * self.columns) as usize);
        for row in 0..rows {
            for column in 0..self.columns {
                let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
                for y in 0..fh {
                    for x in 0..fw {
                        let (px, py) = (column * fw + x, row * fh + y);
                        let alpha = rgba[(py as usize * tw as usize + px as usize) * 4 + 3];
                        if alpha > 0 {
                            x0 = x0.min(x);
                            y0 = y0.min(y);
                            x1 = x1.max(x + 1);
                            y1 = y1.max(y + 1);
                        }
                    }
                }
                bounds.push((x0 != u32::MAX).then(|| [x0, y0, x1 - x0, y1 - y0]));
            }
        }
        self.bounds = bounds;
        Ok(self)
    }

    /// The row nearest a heading (x right, y down); a zero heading gives row 0.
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

    /// The quad for `clip`, `direction` and `frame`, with its anchor at canvas pixel `at`. Out of
    /// range indices are clamped to the last. The quad turns about its anchor.
    pub fn quad(&self, clip: u32, direction: u32, frame: u32, at: [i32; 2]) -> CanvasQuad {
        let [fw, fh] = self.frame;
        let row = self.row(clip, direction);
        let column = frame.min(self.columns.saturating_sub(1));
        CanvasQuad::new(
            self.texture,
            [column * fw, row * fh, fw, fh],
            [at[0] - self.anchor[0], at[1] - self.anchor[1]],
        )
        .pivoted([self.anchor[0] as f32, self.anchor[1] as f32])
    }

    /// x, y, width and height of the frame's opaque texels, from the frame's top-left, if
    /// computed and not empty.
    pub fn opaque_bounds(&self, clip: u32, direction: u32, frame: u32) -> Option<[u32; 4]> {
        if frame >= self.columns {
            return None;
        }
        let index = self.row(clip, direction) * self.columns + frame;
        self.bounds.get(index as usize).copied().flatten()
    }

    fn row(&self, clip: u32, direction: u32) -> u32 {
        let clip = clip.min(self.clips.saturating_sub(1));
        let direction = direction.min(self.directions.saturating_sub(1));
        clip * self.directions + direction
    }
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

    #[test]
    fn from_ir_matches_new_and_bounds() {
        use euc_asset_pipeline::{ClipIr, ClipMode};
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
            frame: [4, 4],
            directions: 1,
            first: DirectionOrder::DOWN_CCW.first,
            clockwise: false,
            anchor: [2, 4],
            clips: vec![clip.clone()],
        };
        let canvas = Canvas2d::default();
        let sheet = SpriteSheet::from_ir(&canvas, &ir).unwrap();
        let want = SpriteSheet::new(
            sheet.texture,
            [8, 4],
            [4, 4],
            1,
            DirectionOrder::DOWN_CCW,
            [2, 4],
        )
        .unwrap()
        .with_bounds(&rgba)
        .unwrap();
        assert_eq!(sheet, want);
        assert_eq!(canvas.texture_size(sheet.texture), Some((8, 4)));
        assert_eq!(sheet.opaque_bounds(0, 0, 0), Some([1, 2, 1, 1]));
        // A sheet that does not divide, or whose clips do not match its rows, uploads nothing.
        let bad = SpriteSheetIr {
            frame: [3, 4],
            ..ir.clone()
        };
        assert!(SpriteSheet::from_ir(&canvas, &bad).is_err());
        let two = SpriteSheetIr {
            clips: vec![clip.clone(), clip],
            ..ir
        };
        assert!(SpriteSheet::from_ir(&canvas, &two).is_err());
        assert_eq!(
            canvas.texture_size(CanvasTexture(sheet.texture.0 + 1)),
            None
        );
    }
}
