//! Gradients, polygons, rounded clips and smooth images (UI-46): the arithmetic the CPU
//! rasteriser and `ui.wgsl` share, term for term.

use crate::draw::UiImage;
use crate::geom::{Color, Rect};

/// Rounded clips that cut the corners of one command at once, at most. See [`Clip::rounded`].
pub const ROUND_CLIPS: usize = 2;

/// The clip in force at one point of a draw list: a rectangle, and the rounded boxes whose
/// corners can still show inside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    /// What a pixel's centre must be inside.
    pub rect: Rect,
    /// The rounded boxes, oldest first: each a box and its corner radius.
    rounds: [Option<(Rect, f32)>; ROUND_CLIPS],
}

impl Clip {
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            rounds: [None; ROUND_CLIPS],
        }
    }

    /// This clip cut to `rect` as well.
    pub fn intersect(&self, rect: Rect) -> Self {
        let mut out = Self::new(self.rect.intersect(rect));
        for (r, radius) in self.rounds.into_iter().flatten() {
            if corners_touch(r, radius, out.rect) {
                out.add(r, radius);
            }
        }
        out
    }

    /// This clip cut to `rect` with corners of `radius` as well. A rounded box whose corners
    /// all lie outside what is left is dropped, so nested panels cost nothing; of the ones that
    /// still cut a corner, the innermost [`ROUND_CLIPS`] do.
    pub fn rounded(&self, rect: Rect, radius: f32) -> Self {
        let mut out = self.intersect(rect);
        let radius = radius.clamp(0.0, rect.w.min(rect.h).max(0.0) * 0.5);
        if corners_touch(rect, radius, out.rect) {
            out.add(rect, radius);
        }
        out
    }

    fn add(&mut self, rect: Rect, radius: f32) {
        if let Some(free) = self.rounds.iter_mut().find(|r| r.is_none()) {
            *free = Some((rect, radius));
        } else {
            self.rounds.rotate_left(1);
            self.rounds[ROUND_CLIPS - 1] = Some((rect, radius));
        }
    }

    /// The rounded boxes in force.
    pub fn rounds(&self) -> impl Iterator<Item = (Rect, f32)> + '_ {
        self.rounds.iter().copied().flatten()
    }

    /// How much of the pixel centred on `(x, y)` the rounded boxes let through. The rectangle
    /// is tested on its own.
    pub fn coverage(&self, x: f32, y: f32) -> f32 {
        self.rounds()
            .map(|(r, radius)| (0.5 - rounded_box_distance(r, radius, x, y)).clamp(0.0, 1.0))
            .fold(1.0, |a, b| a * b)
    }
}

/// Whether any of the four corner squares of a rounded box reaches into `region`.
fn corners_touch(rect: Rect, radius: f32, region: Rect) -> bool {
    radius > 0.0
        && [
            (rect.x, rect.y),
            (rect.right() - radius, rect.y),
            (rect.x, rect.bottom() - radius),
            (rect.right() - radius, rect.bottom() - radius),
        ]
        .into_iter()
        .any(|(x, y)| !region.intersect(Rect::new(x, y, radius, radius)).is_empty())
}

/// Signed distance from `(x, y)` to a rounded box: negative inside.
pub fn rounded_box_distance(rect: Rect, radius: f32, x: f32, y: f32) -> f32 {
    let (cx, cy) = rect.center();
    let qx = (x - cx).abs() - rect.w * 0.5 + radius;
    let qy = (y - cy).abs() - rect.h * 0.5 + radius;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - radius
}

/// A gradient's direction over `rect` divided by its length, so that the dot product with a
/// point's offset from the middle, plus a half, runs from 0 to 1. The length is CSS's: the
/// corners the direction points from and to get exactly the end colours. No direction gives
/// zeros.
pub fn gradient_axis(rect: Rect, direction: (f32, f32)) -> (f32, f32) {
    let len = (direction.0 * direction.0 + direction.1 * direction.1).sqrt();
    if !(len > 0.0 && len.is_finite()) {
        return (0.0, 0.0);
    }
    let (dx, dy) = (direction.0 / len, direction.1 / len);
    let span = (rect.w * dx).abs() + (rect.h * dy).abs();
    if span <= 0.0 {
        return (0.0, 0.0);
    }
    (dx / span, dy / span)
}

/// A gradient's colour at pixel centre `(x, y)`: `from` to `to` along `axis`
/// ([`gradient_axis`]), mixed with premultiplied alpha as CSS does so a fade to transparent
/// keeps its colour, then dithered by up to half an 8-bit step so a faint one has no bands.
pub fn gradient_color(
    rect: Rect,
    axis: (f32, f32),
    from: Color,
    to: Color,
    x: f32,
    y: f32,
) -> Color {
    let (cx, cy) = rect.center();
    let t = if axis == (0.0, 0.0) {
        0.0
    } else {
        ((x - cx) * axis.0 + (y - cy) * axis.1 + 0.5).clamp(0.0, 1.0)
    };
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let a = lerp(from.a, to.a);
    if a <= 0.0 {
        return Color::TRANSPARENT;
    }
    let n = dither(x, y);
    let mix = |f: f32, g: f32| (lerp(f * from.a, g * to.a) / a + n).clamp(0.0, 1.0);
    Color::rgba(
        mix(from.r, to.r),
        mix(from.g, to.g),
        mix(from.b, to.b),
        if a < 1.0 { (a + n).clamp(0.0, 1.0) } else { a },
    )
}

/// Interleaved gradient noise at a pixel centre, within half an 8-bit step either way.
fn dither(x: f32, y: f32) -> f32 {
    let f = (0.067_110_56 * x + 0.005_837_15 * y).fract();
    ((52.982_918 * f).fract() - 0.5) / 255.0
}

/// One triangle of a polygon. Its corners go clockwise on a y-down screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    pub points: [(f32, f32); 3],
    /// Whether the side from corner `i` to the next is a side of the polygon, which gets one
    /// pixel of anti-aliasing, or a cut through it, which must not show.
    pub outer: [bool; 3],
}

impl Triangle {
    /// The part of the pixel centred on `(x, y)` this triangle fills. On a cut every pixel
    /// belongs to exactly one of the two triangles beside it, so a see through polygon has no
    /// seams.
    pub fn coverage(&self, x: f32, y: f32) -> f32 {
        let mut c = 1.0_f32;
        for i in 0..3 {
            let (d, ahead) = side(self.points[i], self.points[(i + 1) % 3], x, y);
            if self.outer[i] {
                c = c.min((d + 0.5).clamp(0.0, 1.0));
            } else if d < 0.0 || (d == 0.0 && !ahead) {
                return 0.0;
            }
        }
        c
    }

    /// The box the triangle can touch, with a pixel for its edges.
    pub fn area(&self) -> Rect {
        let [a, b, c] = self.points;
        let (x0, y0) = (a.0.min(b.0).min(c.0) - 1.0, a.1.min(b.1).min(c.1) - 1.0);
        let (x1, y1) = (a.0.max(b.0).max(c.0) + 1.0, a.1.max(b.1).max(c.1) + 1.0);
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// The signed distance from `(x, y)` to the line from `a` to `b`, positive on its inner side
/// (the right hand of the way it goes, on a y-down screen), and whether the line runs in its
/// canonical order. Both directions of one line do the same sums and differ only in sign.
fn side(a: (f32, f32), b: (f32, f32), x: f32, y: f32) -> (f32, bool) {
    let ahead = a.0 < b.0 || (a.0 == b.0 && a.1 <= b.1);
    let (p, q) = if ahead { (a, b) } else { (b, a) };
    let (ex, ey) = (q.0 - p.0, q.1 - p.1);
    let len = (ex * ex + ey * ey).sqrt().max(1.0e-6);
    let d = (ex * (y - p.1) - ey * (x - p.0)) / len;
    (if ahead { d } else { -d }, ahead)
}

fn cross(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// Cuts a polygon into triangles by ear clipping. The points go round it either way, and it may
/// be concave. A polygon that crosses itself still ends, with some of it filled twice or not at
/// all. Fewer than three different points, or one that is not finite, give nothing.
pub fn triangulate(points: &[(f32, f32)]) -> Vec<Triangle> {
    if points.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return Vec::new();
    }
    let mut ring: Vec<(f32, f32)> = points.to_vec();
    ring.dedup();
    while ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    // Points along a straight side add nothing but slivers.
    let mut i = 0;
    while ring.len() >= 3 && i < ring.len() {
        let n = ring.len();
        if cross(ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]) == 0.0 {
            ring.remove(i);
            i = i.saturating_sub(1);
        } else {
            i += 1;
        }
    }
    if ring.len() < 3 {
        return Vec::new();
    }
    let doubled: f32 = (1..ring.len() - 1)
        .map(|i| cross(ring[0], ring[i], ring[i + 1]))
        .sum();
    if doubled < 0.0 {
        ring.reverse();
    }
    // Each point with whether the side to the next one is a side of the polygon.
    let mut ring: Vec<((f32, f32), bool)> = ring.into_iter().map(|p| (p, true)).collect();
    let mut out = Vec::with_capacity(ring.len() - 2);
    while ring.len() > 3 {
        let n = ring.len();
        let at = |i: usize| ring[i % n].0;
        let convex = |i: usize| cross(at(i + n - 1), at(i), at(i + 1)) > 0.0;
        let ear = |i: usize| {
            let (a, b, c) = (at(i + n - 1), at(i), at(i + 1));
            convex(i)
                && !ring.iter().any(|&(p, _)| {
                    p != a
                        && p != b
                        && p != c
                        && cross(a, b, p) >= 0.0
                        && cross(b, c, p) >= 0.0
                        && cross(c, a, p) >= 0.0
                })
        };
        let i = (0..n)
            .find(|&i| ear(i))
            .or_else(|| (0..n).find(|&i| convex(i)))
            .unwrap_or(0);
        let prev = (i + n - 1) % n;
        let triangle = Triangle {
            points: [ring[prev].0, ring[i].0, ring[(i + 1) % n].0],
            outer: [ring[prev].1, ring[i].1, false],
        };
        if convex(i) {
            out.push(triangle);
        }
        ring[prev].1 = false;
        ring.remove(i);
    }
    let last = Triangle {
        points: [ring[0].0, ring[1].0, ring[2].0],
        outer: [ring[0].1, ring[1].1, ring[2].1],
    };
    if cross(last.points[0], last.points[1], last.points[2]) > 0.0 {
        out.push(last);
    }
    out
}

/// The smaller versions of an image, each half the last down to one pixel: a box filter in
/// linear light, weighted by alpha so clear pixels do not bleed their colour in.
pub(crate) fn mip_chain(width: u32, height: u32, rgba: &[u8]) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let (mut w, mut h) = (width as usize, height as usize);
    while w > 1 || h > 1 {
        let from: &[u8] = out.last().map_or(rgba, Vec::as_slice);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut level = Vec::with_capacity(nw * nh * 4);
        for y in 0..nh {
            // Every source row and column goes to exactly one texel, odd sizes too.
            let rows = y * h / nh..(y + 1) * h / nh;
            for x in 0..nw {
                let cols = x * w / nw..(x + 1) * w / nw;
                let (mut rgb, mut alpha, mut n) = ([0.0_f32; 3], 0.0_f32, 0.0_f32);
                for sy in rows.clone() {
                    for sx in cols.clone() {
                        let t = &from[(sy * w + sx) * 4..][..4];
                        let a = f32::from(t[3]) / 255.0;
                        for (sum, &v) in rgb.iter_mut().zip(t) {
                            *sum += decode(f32::from(v) / 255.0) * a;
                        }
                        alpha += a;
                        n += 1.0;
                    }
                }
                let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                for sum in rgb {
                    level.push(if alpha > 0.0 {
                        byte(encode(sum / alpha))
                    } else {
                        0
                    });
                }
                level.push(byte(alpha / n));
            }
        }
        out.push(level);
        (w, h) = (nw, nh);
    }
    out
}

fn decode(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Which smaller version of an image to read, in levels, for `uv` of it drawn over `rect`:
/// 0 at its own size and above.
pub fn image_lod(width: u32, height: u32, levels: u32, rect: Rect, uv: Rect) -> f32 {
    let across = (uv.w * width as f32 / rect.w).abs();
    let down = (uv.h * height as f32 / rect.h).abs();
    let most = levels.saturating_sub(1) as f32;
    across.max(down).max(1.0).log2().clamp(0.0, most)
}

/// An image with smaller versions read at `(u, v)` (0..1): bilinear in the two versions either
/// side of `lod`, mixed with premultiplied alpha.
pub fn smooth_sample(image: &UiImage, u: f32, v: f32, lod: f32) -> Color {
    let base = lod.floor();
    let a = bilinear(image, base as usize, u, v);
    let b = if lod > base {
        bilinear(image, base as usize + 1, u, v)
    } else {
        a
    };
    let c: [f32; 4] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * (lod - base));
    if c[3] <= 0.0 {
        return Color::TRANSPARENT;
    }
    Color::rgba(c[0] / c[3], c[1] / c[3], c[2] / c[3], c[3])
}

/// One level read bilinearly, clamped to its edge, premultiplied.
fn bilinear(image: &UiImage, level: usize, u: f32, v: f32) -> [f32; 4] {
    let (w, h, pixels) = image.level(level);
    let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    let at = |dx: i64, dy: i64| -> [f32; 4] {
        let cx = (fx as i64 + dx).clamp(0, i64::from(w) - 1) as usize;
        let cy = (fy as i64 + dy).clamp(0, i64::from(h) - 1) as usize;
        let i = (cy * w as usize + cx) * 4;
        let t = &pixels[i..i + 4];
        let a = f32::from(t[3]) / 255.0;
        [
            f32::from(t[0]) / 255.0 * a,
            f32::from(t[1]) / 255.0 * a,
            f32::from(t[2]) / 255.0 * a,
            a,
        ]
    };
    let (p, q, r, s) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
    std::array::from_fn(|i| {
        let top = p[i] + (q[i] - p[i]) * tx;
        let bottom = r[i] + (s[i] - r[i]) * tx;
        top + (bottom - top) * ty
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(triangles: &[Triangle]) -> f32 {
        triangles
            .iter()
            .map(|t| cross(t.points[0], t.points[1], t.points[2]) * 0.5)
            .sum()
    }

    #[test]
    fn a_polygon_is_cut_into_triangles_that_fill_it_once() {
        // An L, both ways round, with a point along a side and one repeated.
        let mut l = vec![
            (0.0, 0.0),
            (10.0, 0.0),
            (20.0, 0.0),
            (20.0, 8.0),
            (8.0, 8.0),
            (8.0, 8.0),
            (8.0, 20.0),
            (0.0, 20.0),
        ];
        for _ in 0..2 {
            let cut = triangulate(&l);
            assert_eq!(cut.len(), 4);
            assert!((area(&cut) - 256.0).abs() < 1e-3);
            assert_eq!(cut.iter().flat_map(|t| t.outer).filter(|o| *o).count(), 6);
            for y in 0..22 {
                for x in 0..22 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let filled: f32 = cut.iter().map(|t| t.coverage(px, py)).sum();
                    let inside = px < 20.0 && py < 20.0 && (px < 8.0 || py < 8.0);
                    let want = if inside { 1.0 } else { 0.0 };
                    assert!((filled - want).abs() < 1e-4, "({x}, {y}): {filled}");
                }
            }
            l.reverse();
        }
    }

    #[test]
    fn a_cut_through_pixel_centres_leaves_no_seam() {
        // The square's diagonal runs exactly through pixel centres.
        let cut = triangulate(&[(0.0, 0.0), (16.0, 0.0), (16.0, 16.0), (0.0, 16.0)]);
        assert_eq!(cut.len(), 2);
        for i in 0..256 {
            let (x, y) = ((i % 16) as f32 + 0.5, (i / 16) as f32 + 0.5);
            let hits = cut.iter().filter(|t| t.coverage(x, y) > 0.0).count();
            assert_eq!(hits, 1, "({x}, {y})");
        }
    }

    #[test]
    fn bad_polygons_give_nothing_and_crossed_ones_end() {
        assert!(triangulate(&[]).is_empty());
        assert!(triangulate(&[(0.0, 0.0), (1.0, 0.0)]).is_empty());
        assert!(triangulate(&[(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)]).is_empty());
        assert!(triangulate(&[(0.0, 0.0), (f32::NAN, 1.0), (2.0, 0.0)]).is_empty());
        let star: Vec<(f32, f32)> = (0..5)
            .map(|i| {
                let a = i as f32 * 2.0 * std::f32::consts::TAU / 5.0;
                (a.cos() * 50.0, a.sin() * 50.0)
            })
            .collect();
        assert!(triangulate(&star).len() <= 3);
    }

    #[test]
    fn a_gradient_reaches_its_colours_and_fades_without_darkening() {
        let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
        let at = |dir, from, to, x, y| {
            gradient_color(rect, gradient_axis(rect, dir), from, to, x, y).to_rgba8()
        };
        let (red, blue) = (
            Color::rgba(1.0, 0.0, 0.0, 1.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
        );
        let near = |a: [u8; 4], b: [u8; 4], by: u8| {
            assert!(
                a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= by),
                "{a:?} {b:?}"
            );
        };
        near(at((1.0, 0.0), red, blue, 0.0, 25.0), [255, 0, 0, 255], 1);
        near(at((1.0, 0.0), red, blue, 100.0, 9.0), [0, 0, 255, 255], 1);
        near(at((0.0, 3.0), red, blue, 9.0, 25.0), [128, 0, 128, 255], 1);
        // A diagonal reaches the end colours exactly in the corners.
        near(at((1.0, 1.0), red, blue, 0.0, 0.0), [255, 0, 0, 255], 1);
        near(at((1.0, 1.0), red, blue, 100.0, 50.0), [0, 0, 255, 255], 1);
        // Fading to transparent black stays white.
        let clear = Color::TRANSPARENT;
        near(
            at((1.0, 0.0), Color::WHITE, clear, 50.0, 25.0),
            [255, 255, 255, 128],
            1,
        );
        near(at((0.0, 0.0), red, blue, 80.0, 25.0), [255, 0, 0, 255], 1);
    }

    #[test]
    fn a_faint_gradient_is_dithered_between_its_steps() {
        let rect = Rect::new(0.0, 0.0, 512.0, 16.0);
        let axis = gradient_axis(rect, (1.0, 0.0));
        let to = Color::rgba(0.0, 0.0, 0.0, 4.0 / 255.0);
        // Half way between two alpha steps, about half the pixels take each.
        let taken: Vec<u8> = (0..16)
            .flat_map(|y| (188..196).map(move |x| (x, y)))
            .map(|(x, y)| {
                let c = gradient_color(
                    rect,
                    axis,
                    Color::TRANSPARENT,
                    to,
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                );
                c.to_rgba8()[3]
            })
            .collect();
        let ones = taken.iter().filter(|a| **a == 1).count();
        assert!((40..=88).contains(&ones), "{ones} of 128");
        assert!(taken.iter().all(|a| (1..=2).contains(a)));
    }

    #[test]
    fn a_rounded_clip_cuts_corners_only_where_they_reach() {
        let outer = Rect::new(0.0, 0.0, 100.0, 100.0);
        let clip = Clip::new(Rect::new(0.0, 0.0, 200.0, 200.0)).rounded(outer, 20.0);
        assert_eq!(clip.rounds().count(), 1);
        assert_eq!(clip.coverage(1.0, 1.0), 0.0);
        assert_eq!(clip.coverage(50.0, 1.0), 1.0);
        // A plain clip that still reaches the corner keeps it; one in the middle drops it.
        assert_eq!(
            clip.intersect(Rect::new(0.0, 5.0, 50.0, 50.0))
                .rounds()
                .count(),
            1
        );
        assert_eq!(
            clip.intersect(Rect::new(30.0, 30.0, 40.0, 40.0))
                .rounds()
                .count(),
            0
        );
        // Two that both cut: a card scrolled half out of a rounded panel.
        let card = clip.rounded(Rect::new(0.0, 80.0, 100.0, 60.0), 10.0);
        assert_eq!(card.rounds().count(), 2);
        assert_eq!(card.coverage(1.0, 99.0), 0.0, "the panel's corner");
        assert_eq!(card.coverage(1.0, 80.5), 0.0, "the card's corner");
        // A third takes the oldest one's place.
        let third = card.rounded(Rect::new(0.0, 85.0, 100.0, 60.0), 6.0);
        assert_eq!(third.rounds().count(), ROUND_CLIPS);
    }

    #[test]
    fn mips_average_in_linear_light_and_ignore_clear_pixels() {
        // Black beside white, over red beside clear green.
        let rgba = [
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [0, 0, 0, 255],
            [255, 255, 255, 255],
        ]
        .concat();
        let half = mip_chain(2, 2, &rgba);
        assert_eq!(half, vec![vec![188, 188, 188, 255]]);
        let clear = [[255, 0, 0, 255], [0, 255, 0, 0]].concat();
        assert_eq!(mip_chain(2, 1, &clear), vec![vec![255, 0, 0, 128]]);
        // Odd sizes use every pixel.
        let sizes: Vec<usize> = mip_chain(5, 3, &[255; 60]).iter().map(Vec::len).collect();
        assert_eq!(sizes, [2 * 4, 4]);
    }

    #[test]
    fn the_level_follows_the_drawn_size() {
        let whole = Rect::new(0.0, 0.0, 1.0, 1.0);
        let lod = |px: f32| image_lod(256, 256, 9, Rect::new(0.0, 0.0, px, px), whole);
        assert_eq!(lod(512.0), 0.0);
        assert_eq!(lod(256.0), 0.0);
        assert_eq!(lod(64.0), 2.0);
        assert_eq!(lod(0.1), 8.0);
    }
}
