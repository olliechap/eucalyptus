//! The draw list: what a UI frame asks a renderer to draw, in order.
//!
//! The UI does not depend on the renderer. A render feature (or the CPU rasteriser in
//! [`crate::raster`]) reads these commands, the glyph atlas pages and the image store.

use crate::geom::{Color, Rect};

/// An image the UI can draw. Images live in an [`ImageStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageId(pub u32);

/// One draw command. Coordinates are physical pixels, origin top left.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCmd {
    /// A filled axis-aligned rectangle.
    Rect {
        rect: Rect,
        color: Color,
    },
    /// A filled rectangle with rounded corners and an optional border drawn inside its edge.
    RoundedRect {
        rect: Rect,
        radius: f32,
        color: Color,
        border_width: f32,
        border_color: Color,
    },
    /// An image, sampled over `uv` (0..1 on each axis) and multiplied by `tint`.
    Image {
        rect: Rect,
        image: ImageId,
        uv: Rect,
        tint: Color,
    },
    /// A glyph quad. `uv` is in texels of atlas page `page`; the atlas holds coverage only,
    /// so the quad is drawn in `color` with the coverage as alpha.
    Glyph {
        rect: Rect,
        page: u16,
        uv: Rect,
        color: Color,
    },
    /// A circle outline or disc, used by the dead-zone view.
    Circle {
        center: (f32, f32),
        radius: f32,
        color: Color,
        /// Zero fills the disc; otherwise the ring's width.
        stroke: f32,
    },
    /// Intersects the clip rectangle with `rect` until the matching [`DrawCmd::PopClip`].
    PushClip(Rect),
    PopClip,
}

/// The commands for one UI frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawList {
    pub cmds: Vec<DrawCmd>,
    /// The glyph atlas generation these commands refer to. A renderer re-uploads all atlas
    /// pages when it changes, and the changed pages when the atlas revision changes.
    pub atlas_generation: u64,
}

impl DrawList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.cmds.clear();
    }

    pub fn push(&mut self, cmd: DrawCmd) {
        self.cmds.push(cmd);
    }

    pub fn len(&self) -> usize {
        self.cmds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    /// A filled box, rounded and bordered when asked. Transparent boxes add nothing.
    pub fn rounded(
        &mut self,
        rect: Rect,
        radius: f32,
        color: Color,
        border_width: f32,
        border: Color,
    ) {
        let has_border = border_width > 0.0 && border.a > 0.0;
        if color.a <= 0.0 && !has_border {
            return;
        }
        if radius <= 0.0 && !has_border {
            self.push(DrawCmd::Rect { rect, color });
        } else {
            self.push(DrawCmd::RoundedRect {
                rect,
                radius,
                color,
                border_width: if has_border { border_width } else { 0.0 },
                border_color: border,
            });
        }
    }

    /// Counts commands of each kind: (boxes, glyphs, images, clips).
    pub fn stats(&self) -> (usize, usize, usize, usize) {
        let mut out = (0, 0, 0, 0);
        for cmd in &self.cmds {
            match cmd {
                DrawCmd::Rect { .. } | DrawCmd::RoundedRect { .. } | DrawCmd::Circle { .. } => {
                    out.0 += 1
                }
                DrawCmd::Glyph { .. } => out.1 += 1,
                DrawCmd::Image { .. } => out.2 += 1,
                DrawCmd::PushClip(_) => out.3 += 1,
                DrawCmd::PopClip => {}
            }
        }
        out
    }
}

/// An RGBA8 image held for the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiImage {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA8, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

impl UiImage {
    /// The texel at `(x, y)`, clamped to the edge.
    pub fn texel(&self, x: i64, y: i64) -> [u8; 4] {
        if self.width == 0 || self.height == 0 {
            return [0; 4];
        }
        let x = x.clamp(0, i64::from(self.width) - 1) as usize;
        let y = y.clamp(0, i64::from(self.height) - 1) as usize;
        let i = (y * self.width as usize + x) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

/// Images by id. Content loading fills it; widgets refer to images by [`ImageId`].
///
/// Every change bumps a revision, so a renderer uploads only the images that changed.
#[derive(Clone, Debug, Default)]
pub struct ImageStore {
    images: Vec<UiImage>,
    revisions: Vec<u64>,
    revision: u64,
}

impl ImageStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an image. Returns `None` when the pixel data does not match the size.
    pub fn add(&mut self, width: u32, height: u32, rgba: Vec<u8>) -> Option<ImageId> {
        if rgba.len() != width as usize * height as usize * 4 {
            return None;
        }
        self.images.push(UiImage {
            width,
            height,
            rgba,
        });
        self.revision += 1;
        self.revisions.push(self.revision);
        Some(ImageId(self.images.len() as u32 - 1))
    }

    /// Replaces an image's pixels (and size). Returns false for an unknown id or pixel data
    /// that does not match the size.
    pub fn set(&mut self, id: ImageId, width: u32, height: u32, rgba: Vec<u8>) -> bool {
        let i = id.0 as usize;
        if i >= self.images.len() || rgba.len() != width as usize * height as usize * 4 {
            return false;
        }
        self.images[i] = UiImage {
            width,
            height,
            rgba,
        };
        self.revision += 1;
        self.revisions[i] = self.revision;
        true
    }

    pub fn get(&self, id: ImageId) -> Option<&UiImage> {
        self.images.get(id.0 as usize)
    }

    pub fn len(&self) -> usize {
        self.images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// Bumps whenever any image is added or replaced.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The revision at which `id` last changed, or `None` for an unknown id.
    pub fn image_revision(&self, id: ImageId) -> Option<u64> {
        self.revisions.get(id.0 as usize).copied()
    }
}
