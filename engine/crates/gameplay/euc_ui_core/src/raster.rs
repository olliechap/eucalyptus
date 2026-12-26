//! A CPU rasteriser for draw lists, for pixel tests and tools.
//!
//! It is a reference, not the shipping path: shapes are signed-distance boxes and discs with
//! one pixel of anti-aliasing, glyphs are drawn from the atlas coverage, images are sampled
//! nearest. A GPU render feature should match it to within a few levels per channel.

use crate::draw::{
    arc_distance, arc_frame, box_shadow_area, box_shadow_coverage, field_coverage, line_area,
    line_distance, shadow_area, shadow_coverage, turned_area, turned_sample, DrawCmd, DrawList,
    ImageStore,
};
use crate::geom::{Color, Rect};
use crate::shape::{
    gradient_axis, gradient_color, image_lod, rounded_box_distance, smooth_sample, triangulate,
    Clip,
};
use crate::text::GlyphAtlas;

/// An RGBA8 image the rasteriser draws into. Alpha is straight (not premultiplied).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Canvas {
    pub fn new(width: u32, height: u32, clear: Color) -> Self {
        Self {
            width,
            height,
            pixels: vec![clear.to_rgba8(); width as usize * height as usize],
        }
    }

    /// The pixel at `(x, y)`, or transparent black outside the canvas.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0; 4];
        }
        self.pixels[(y * self.width + x) as usize]
    }

    /// Pixels whose colour differs from `color` by more than `tolerance` in any channel.
    pub fn count_not(&self, area: Rect, color: Color, tolerance: u8) -> usize {
        let want = color.to_rgba8();
        let (x0, y0, x1, y1) = self.bounds(area, self.full());
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                let p = self.pixel(x, y);
                if p.iter().zip(want).any(|(a, b)| a.abs_diff(b) > tolerance) {
                    n += 1;
                }
            }
        }
        n
    }

    /// Draws every command in order.
    pub fn draw(&mut self, list: &DrawList, atlas: &GlyphAtlas, images: &ImageStore) {
        let mut clips = vec![Clip::new(self.full())];
        for cmd in &list.cmds {
            let clip = clips.last().copied().unwrap_or(Clip::new(self.full()));
            match cmd {
                DrawCmd::Rect { rect, color } => self.fill(*rect, clip, |_, _| (*color, 1.0)),
                // No materials here: the quad is its tint.
                DrawCmd::Material { rect, tint, .. } => self.fill(*rect, clip, |_, _| (*tint, 1.0)),
                DrawCmd::RoundedRect {
                    rect,
                    radius,
                    color,
                    border_width,
                    border_color,
                } => self.rounded(*rect, clip, *radius, *color, *border_width, *border_color),
                DrawCmd::BoxShadow {
                    rect,
                    radius,
                    blur,
                    color,
                } => self.fill(box_shadow_area(*rect, *blur), clip, |x, y| {
                    (*color, box_shadow_coverage(*rect, *radius, *blur, x, y))
                }),
                DrawCmd::Circle {
                    center,
                    radius,
                    color,
                    stroke,
                } => {
                    let r = radius + stroke * 0.5 + 1.0;
                    let area = Rect::new(center.0 - r, center.1 - r, r * 2.0, r * 2.0);
                    self.fill(area, clip, |x, y| {
                        let d = ((x - center.0).powi(2) + (y - center.1).powi(2)).sqrt() - radius;
                        let d = if *stroke > 0.0 {
                            d.abs() - stroke * 0.5
                        } else {
                            d
                        };
                        (*color, (0.5 - d).clamp(0.0, 1.0))
                    });
                }
                DrawCmd::Glyph {
                    rect,
                    page,
                    uv,
                    color,
                } => {
                    let Some(page) = atlas.pages().get(usize::from(*page)) else {
                        continue;
                    };
                    if rect.w <= 0.0 || rect.h <= 0.0 {
                        continue;
                    }
                    self.fill(*rect, clip, |x, y| {
                        let u = uv.x + (x - rect.x) / rect.w * uv.w;
                        let v = uv.y + (y - rect.y) / rect.h * uv.h;
                        let c = page.coverage(u.max(0.0) as u32, v.max(0.0) as u32);
                        (*color, f32::from(c) / 255.0)
                    });
                }
                DrawCmd::FieldGlyph {
                    rect,
                    page,
                    uv,
                    color,
                    range,
                    blur,
                } => {
                    let Some(page) = atlas.pages().get(usize::from(*page)) else {
                        continue;
                    };
                    self.fill(*rect, clip, |x, y| {
                        let c = field_coverage(*rect, *uv, *range, *blur, x, y, |u, v| {
                            page.texel(u, v)
                        });
                        (*color, c)
                    });
                }
                DrawCmd::GlyphShadow {
                    rect,
                    page,
                    uv,
                    color,
                    blur,
                } => {
                    let Some(page) = atlas.pages().get(usize::from(*page)) else {
                        continue;
                    };
                    if rect.w <= 0.0 || rect.h <= 0.0 {
                        continue;
                    }
                    self.fill(shadow_area(*rect, *blur), clip, |x, y| {
                        let c =
                            shadow_coverage(*rect, *uv, *blur, x, y, |u, v| page.coverage(u, v));
                        (*color, c)
                    });
                }
                DrawCmd::Arc {
                    center,
                    radius,
                    width,
                    start,
                    sweep,
                    color,
                } => {
                    if *sweep <= 0.0 || *width <= 0.0 {
                        continue;
                    }
                    let (frame, full) = arc_frame(*start, *sweep);
                    let r = radius + width * 0.5 + 1.0;
                    let area = Rect::new(center.0 - r, center.1 - r, r * 2.0, r * 2.0);
                    self.fill(area, clip, |x, y| {
                        let d =
                            arc_distance(x - center.0, y - center.1, *radius, *width, frame, full);
                        (*color, (0.5 - d).clamp(0.0, 1.0))
                    });
                }
                DrawCmd::Image {
                    rect,
                    image,
                    uv,
                    tint,
                } => {
                    let Some(img) = images.get(*image) else {
                        continue;
                    };
                    if rect.w <= 0.0 || rect.h <= 0.0 {
                        continue;
                    }
                    let lod = image_lod(img.width, img.height, img.levels(), *rect, *uv);
                    self.fill(*rect, clip, |x, y| {
                        let u = uv.x + (x - rect.x) / rect.w * uv.w;
                        let v = uv.y + (y - rect.y) / rect.h * uv.h;
                        if !img.mips.is_empty() {
                            return tinted(smooth_sample(img, u, v, lod), *tint, 1.0);
                        }
                        let t = img.texel(
                            (u * img.width as f32).floor() as i64,
                            (v * img.height as f32).floor() as i64,
                        );
                        tinted(Color::rgba8(t[0], t[1], t[2], t[3]), *tint, 1.0)
                    });
                }
                DrawCmd::TurnedImage {
                    rect,
                    pivot,
                    angle,
                    image,
                    uv,
                    tint,
                    mask,
                } => {
                    let Some(img) = images.get(*image) else {
                        continue;
                    };
                    if rect.w <= 0.0 || rect.h <= 0.0 {
                        continue;
                    }
                    let area = turned_area(*rect, *pivot, *angle, *mask);
                    let lod = image_lod(img.width, img.height, img.levels(), *rect, *uv);
                    self.fill(area, clip, |x, y| {
                        let Some(((u, v), cover)) =
                            turned_sample(*rect, *pivot, *angle, *uv, *mask, x, y)
                        else {
                            return (Color::TRANSPARENT, 0.0);
                        };
                        if !img.mips.is_empty() {
                            return tinted(smooth_sample(img, u, v, lod), *tint, cover);
                        }
                        let t = img.texel(
                            (u * img.width as f32).floor() as i64,
                            (v * img.height as f32).floor() as i64,
                        );
                        tinted(Color::rgba8(t[0], t[1], t[2], t[3]), *tint, cover)
                    });
                }
                DrawCmd::Occlude(_) => {}
                DrawCmd::Line {
                    from,
                    to,
                    width,
                    color,
                } => {
                    if *width <= 0.0 {
                        continue;
                    }
                    self.fill(line_area(*from, *to, *width), clip, |x, y| {
                        let d = line_distance(x, y, *from, *to, *width);
                        (*color, (0.5 - d).clamp(0.0, 1.0))
                    });
                }
                DrawCmd::Gradient {
                    rect,
                    radius,
                    from,
                    to,
                    direction,
                } => {
                    let radius = radius.clamp(0.0, rect.w.min(rect.h).max(0.0) * 0.5);
                    let axis = gradient_axis(*rect, *direction);
                    self.fill(*rect, clip, |x, y| {
                        let c = gradient_color(*rect, axis, *from, *to, x, y);
                        let d = rounded_box_distance(*rect, radius, x, y);
                        (c, (0.5 - d).clamp(0.0, 1.0))
                    });
                }
                DrawCmd::Polygon { points, color } => {
                    for t in triangulate(points) {
                        self.fill(t.area(), clip, |x, y| (*color, t.coverage(x, y)));
                    }
                }
                DrawCmd::PushRoundedClip { rect, radius } => {
                    clips.push(clip.rounded(*rect, *radius));
                }
                DrawCmd::PushClip(rect) => clips.push(clip.intersect(*rect)),
                DrawCmd::PopClip => {
                    if clips.len() > 1 {
                        clips.pop();
                    }
                }
            }
        }
    }

    fn full(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width as f32, self.height as f32)
    }

    fn bounds(&self, area: Rect, clip: Rect) -> (u32, u32, u32, u32) {
        let r = area.intersect(clip).intersect(self.full());
        if r.is_empty() {
            return (0, 0, 0, 0);
        }
        (
            r.x.floor().max(0.0) as u32,
            r.y.floor().max(0.0) as u32,
            (r.right().ceil() as u32).min(self.width),
            (r.bottom().ceil() as u32).min(self.height),
        )
    }

    /// Blends `shade(px, py)` into every pixel of `area` inside `clip`. The closure gets the
    /// pixel centre and returns a colour and a coverage.
    fn fill(&mut self, area: Rect, clip: Clip, mut shade: impl FnMut(f32, f32) -> (Color, f32)) {
        let (x0, y0, x1, y1) = self.bounds(area, clip.rect);
        let clip_area = clip.rect.intersect(area);
        for y in y0..y1 {
            for x in x0..x1 {
                let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                if !clip_area.contains(cx, cy) {
                    continue;
                }
                let (color, coverage) = shade(cx, cy);
                let coverage = coverage * clip.coverage(cx, cy);
                if coverage > 0.0 {
                    let i = (y * self.width + x) as usize;
                    blend(&mut self.pixels[i], color, coverage);
                }
            }
        }
    }

    fn rounded(
        &mut self,
        rect: Rect,
        clip: Clip,
        radius: f32,
        color: Color,
        border_width: f32,
        border: Color,
    ) {
        let radius = radius.clamp(0.0, rect.w.min(rect.h) * 0.5);
        let inner = rect.inset(border_width.max(0.0));
        let inner_radius = (radius - border_width).max(0.0);
        let coverage = |r: Rect, rad: f32, x: f32, y: f32| {
            if r.is_empty() {
                0.0
            } else {
                (0.5 - rounded_box_distance(r, rad, x, y)).clamp(0.0, 1.0)
            }
        };
        if border_width <= 0.0 {
            self.fill(rect, clip, |x, y| (color, coverage(rect, radius, x, y)));
            return;
        }
        // Fill under the inner shape, then the border in the ring between the two.
        self.fill(inner, clip, |x, y| {
            (color, coverage(inner, inner_radius, x, y))
        });
        self.fill(rect, clip, |x, y| {
            let ring = coverage(rect, radius, x, y) - coverage(inner, inner_radius, x, y);
            (border, ring.max(0.0))
        });
    }
}

/// An image's colour times a tint, as a colour and a coverage.
fn tinted(c: Color, tint: Color, cover: f32) -> (Color, f32) {
    (
        Color::rgba(c.r * tint.r, c.g * tint.g, c.b * tint.b, 1.0),
        c.a * tint.a * cover,
    )
}

fn blend(dst: &mut [u8; 4], src: Color, coverage: f32) {
    let a = (src.a * coverage).clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let d = Color::rgba8(dst[0], dst[1], dst[2], dst[3]);
    let out_a = a + d.a * (1.0 - a);
    let mix = |s: f32, d_c: f32| {
        if out_a <= 0.0 {
            0.0
        } else {
            (s * a + d_c * d.a * (1.0 - a)) / out_a
        }
    };
    *dst = Color::rgba(mix(src.r, d.r), mix(src.g, d.g), mix(src.b, d.b), out_a).to_rgba8();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::DrawList;

    #[test]
    fn boxes_borders_clips_and_images() {
        let mut list = DrawList::new();
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        let white = Color::WHITE;
        list.rounded(Rect::new(2.0, 2.0, 16.0, 16.0), 4.0, red, 2.0, white);
        list.push(DrawCmd::PushClip(Rect::new(20.0, 0.0, 4.0, 4.0)));
        list.rounded(Rect::new(18.0, 0.0, 12.0, 12.0), 0.0, red, 0.0, white);
        list.push(DrawCmd::PopClip);
        let mut images = ImageStore::new();
        let img = images.add(1, 1, vec![0, 0, 255, 255]).unwrap();
        list.push(DrawCmd::Image {
            rect: Rect::new(0.0, 24.0, 4.0, 4.0),
            image: img,
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            tint: white,
        });
        let mut canvas = Canvas::new(32, 32, Color::BLACK);
        canvas.draw(&list, &GlyphAtlas::default(), &images);
        assert_eq!(canvas.pixel(10, 10), [255, 0, 0, 255], "fill");
        assert_eq!(canvas.pixel(10, 2), [255, 255, 255, 255], "border");
        assert_eq!(
            canvas.pixel(2, 2),
            [0, 0, 0, 255],
            "rounded corner stays clear"
        );
        assert_eq!(canvas.pixel(21, 1), [255, 0, 0, 255], "inside the clip");
        assert_eq!(canvas.pixel(21, 6), [0, 0, 0, 255], "clipped away");
        assert_eq!(canvas.pixel(1, 25), [0, 0, 255, 255], "image");
        assert!(canvas.count_not(Rect::new(0.0, 0.0, 32.0, 32.0), Color::BLACK, 0) > 0);
    }

    #[test]
    fn a_material_quad_rasterises_as_its_tint() {
        let mut list = DrawList::new();
        let green = Color::rgba(0.0, 1.0, 0.0, 1.0);
        list.push(DrawCmd::PushClip(Rect::new(0.0, 0.0, 6.0, 32.0)));
        list.push(DrawCmd::Material {
            rect: Rect::new(2.0, 2.0, 8.0, 8.0),
            material: 7,
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            tint: green,
        });
        list.push(DrawCmd::PopClip);
        let mut canvas = Canvas::new(16, 16, Color::BLACK);
        canvas.draw(&list, &GlyphAtlas::default(), &ImageStore::new());
        assert_eq!(canvas.pixel(3, 3), [0, 255, 0, 255], "tint");
        assert_eq!(canvas.pixel(7, 3), [0, 0, 0, 255], "clipped");
        assert_eq!(canvas.pixel(1, 1), [0, 0, 0, 255], "outside");
    }
}
