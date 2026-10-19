//! The crane's open steel as bars: the mast's lattice and the jib's truss, from the scene. The
//! client draws each bar and hides the ones that would stand in front of the camera; the camera
//! tests check its sight of Troy and the pool against the rest.

use euc_math::Vec3;

use crate::scene::{Piece, SceneFile, Shape};

/// One straight bar of square section, between the centres of its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub a: Vec3,
    pub b: Vec3,
    /// The side of its square section, metres.
    pub thick: f32,
}

impl Bar {
    /// How far the bar's steel reaches from its centre line: half its section's diagonal.
    pub fn reach(&self) -> f32 {
        self.thick * std::f32::consts::FRAC_1_SQRT_2
    }

    /// Whether the bar stands upright, as a post.
    pub fn upright(&self) -> bool {
        self.a.x == self.b.x && self.a.z == self.b.z
    }
}

/// How close a bar's centre line may come to the camera before it is hidden, metres.
pub const CLEAR_NEAR_M: f32 = 0.6;
/// How close a bar's centre line may come to the camera's sight of Troy, metres.
pub const SIGHT_CLEAR_M: f32 = 0.3;
/// The sight lines stop this far short of Troy, so the bars he stands beside stay.
pub const SIGHT_STOP_M: f32 = 0.5;
/// Heights on Troy the camera keeps a clear sight of: head and hips.
pub const SIGHT_HEIGHTS_M: [f32; 2] = [1.6, 0.8];

/// Length of the pieces the jib's chords are drawn in, metres.
pub const CHORD_PIECE_M: f32 = 2.0;
/// How near the camera's sight of a falling Troy, past its own reach, a chord piece may come.
pub const CHORD_CLEAR_M: f32 = 0.15;

/// A length of one of the jib's chords, which are beams Troy walks: a piece is cleared only
/// while he falls past it, never while anyone could stand on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChordPiece {
    /// The ends of its top centre line.
    pub from: Vec3,
    pub to: Vec3,
    pub width: f32,
    pub depth: f32,
}

impl ChordPiece {
    /// Its centre line as a bar that reaches its corners.
    pub fn bar(&self) -> Bar {
        let down = Vec3::new(0.0, -0.5 * self.depth, 0.0);
        Bar {
            a: self.from + down,
            b: self.to + down,
            thick: (self.width * self.width + self.depth * self.depth).sqrt()
                * std::f32::consts::FRAC_1_SQRT_2,
        }
    }
}

/// The jib's chords (its `jib` beams) in pieces of about [`CHORD_PIECE_M`].
pub fn chord_pieces(scene: &SceneFile) -> Vec<ChordPiece> {
    let mut pieces = Vec::new();
    for piece in scene.pieces.iter().filter(|p| p.has_tag("jib")) {
        let Shape::Beam {
            from,
            to,
            width,
            depth,
        } = piece.shape
        else {
            continue;
        };
        let (from, to) = (v3(from), v3(to));
        let n = ((to - from).length() / CHORD_PIECE_M).ceil().max(1.0) as usize;
        for k in 0..n {
            let at = |i: usize| from + (to - from) * (i as f32 / n as f32);
            pieces.push(ChordPiece {
                from: at(k),
                to: at(k + 1),
                width,
                depth,
            });
        }
    }
    pieces
}

/// The lowest point of the jib's steel, from its `jib` pieces.
pub fn jib_bottom(scene: &SceneFile) -> Option<f32> {
    scene
        .pieces
        .iter()
        .filter(|p| p.has_tag("jib"))
        .map(|p| match p.shape {
            Shape::Beam {
                from, to, depth, ..
            } => from[1].min(to[1]) as f32 - depth,
            Shape::Box { min, .. } => min[1] as f32,
            Shape::Capsule { a, b, radius } => a[1].min(b[1]) as f32 - radius,
        })
        .reduce(f32::min)
}

/// Whether a chord `piece` is hidden for a camera at `eye`: only while Troy is `falling`, and
/// only across its sight lines to him (from [`sight_ends`]).
pub fn chord_cleared(
    piece: &ChordPiece,
    eye: Vec3,
    sights: Option<&[Vec3; 2]>,
    falling: bool,
) -> bool {
    let bar = piece.bar();
    falling
        && sights.is_some_and(|ends| {
            ends.iter()
                .any(|end| segment_gap(eye, *end, bar.a, bar.b) < bar.reach() + CHORD_CLEAR_M)
        })
}

/// Every lattice bar in the scene: each `lattice` piece (the mast) and the truss under the
/// jib's top chord.
pub fn scene_bars(scene: &SceneFile) -> Vec<Bar> {
    let mut bars = Vec::new();
    for piece in &scene.pieces {
        if piece.has_tag("lattice") {
            bars.extend(box_lattice(piece));
        } else if piece.name == "jib.top_chord" {
            bars.extend(jib_truss(piece));
        }
    }
    bars
}

/// A lattice box such as the mast: four corner posts with rings and diagonals on each face, a
/// bay at a time so the bays next to the camera can be cleared.
pub fn box_lattice(piece: &Piece) -> Vec<Bar> {
    let Shape::Box { min, max } = piece.shape else {
        return Vec::new();
    };
    let (min, max) = (v3(min), v3(max));
    let post = 0.16;
    let inset = post * 0.5;
    let corners = [
        Vec3::new(min.x + inset, 0.0, min.z + inset),
        Vec3::new(max.x - inset, 0.0, min.z + inset),
        Vec3::new(max.x - inset, 0.0, max.z - inset),
        Vec3::new(min.x + inset, 0.0, max.z - inset),
    ];
    let step = 2.2;
    let mut bars = Vec::new();
    let mut y = min.y;
    while y < max.y - 1e-3 {
        let top = (y + step).min(max.y);
        for c in corners {
            bars.push(Bar {
                a: Vec3::new(c.x, y, c.z),
                b: Vec3::new(c.x, top, c.z),
                thick: post,
            });
        }
        y = top;
    }
    let mut y = min.y;
    let mut flip = false;
    while y + step <= max.y + 0.01 {
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            let lift = |p: Vec3, dy: f32| Vec3::new(p.x, y + dy, p.z);
            bars.push(Bar {
                a: lift(a, step),
                b: lift(b, step),
                thick: 0.08,
            });
            let (from, to) = if flip { (a, b) } else { (b, a) };
            bars.push(Bar {
                a: lift(from, 0.0),
                b: lift(to, step),
                thick: 0.06,
            });
        }
        flip = !flip;
        y += step;
    }
    bars
}

/// Diagonals from the jib's top chord to its two bottom chords, and cross bars.
pub fn jib_truss(top_chord: &Piece) -> Vec<Bar> {
    let Some(top) = top_chord.beam_top() else {
        return Vec::new();
    };
    let (from, to) = (top.from.0, top.to.0);
    let y_top = from.y as f32 - 0.4;
    let y_bottom = 169.2 + 0.15;
    let mut x = from.x as f32 + 1.0;
    let end = (to.x as f32 - 2.0).min(60.0);
    let mut flip = false;
    let mut bars = Vec::new();
    let thick = 0.07;
    while x + 2.0 <= end {
        for z in [-1.0f32, 1.0] {
            let (a, b) = if flip {
                (Vec3::new(x, y_top, 0.0), Vec3::new(x + 2.0, y_bottom, z))
            } else {
                (Vec3::new(x, y_bottom, z), Vec3::new(x + 2.0, y_top, 0.0))
            };
            bars.push(Bar { a, b, thick });
        }
        bars.push(Bar {
            a: Vec3::new(x, y_bottom, -1.0),
            b: Vec3::new(x, y_bottom, 1.0),
            thick,
        });
        flip = !flip;
        x += 2.0;
    }
    bars
}

/// The ends of the camera's sight lines to Troy, whose feet are at `feet`: to his head and hips,
/// stopping short of him.
pub fn sight_ends(eye: Vec3, feet: Vec3) -> [Vec3; 2] {
    SIGHT_HEIGHTS_M.map(|h| {
        let d = feet + Vec3::UP * h - eye;
        let len = d.length();
        let keep = ((len - SIGHT_STOP_M) / len.max(1e-6)).max(0.0);
        eye + d * keep
    })
}

/// Whether `bar` is hidden for a camera at `eye`: within arm's reach of it, or across its sight
/// lines to Troy (from [`sight_ends`]). The camera passes through the mast's lattice, and a
/// post at arm's length would fill the frame or stand in front of him.
pub fn cleared(bar: &Bar, eye: Vec3, sights: Option<&[Vec3; 2]>) -> bool {
    segment_gap(eye, eye, bar.a, bar.b) < CLEAR_NEAR_M
        || sights.is_some_and(|ends| {
            ends.iter()
                .any(|end| segment_gap(eye, *end, bar.a, bar.b) < SIGHT_CLEAR_M)
        })
}

/// The closest distance between the segments `p1`..`q1` and `p2`..`q2` (Ericson, *Real-Time
/// Collision Detection*, 5.1.9).
pub fn segment_gap(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> f32 {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let eps = 1e-8;
    let (s, t) = if a <= eps && e <= eps {
        (0.0, 0.0)
    } else if a <= eps {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= eps {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let s = if denom > eps {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let t = (b * s + f) / e;
            if t < 0.0 {
                ((-c / a).clamp(0.0, 1.0), 0.0)
            } else if t > 1.0 {
                (((b - c) / a).clamp(0.0, 1.0), 1.0)
            } else {
                (s, t)
            }
        }
    };
    ((p1 + d1 * s) - (p2 + d2 * t)).length()
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_gaps() {
        let v = Vec3::new;
        let o = Vec3::ZERO;
        // A point and a segment.
        assert!(
            (segment_gap(
                v(0.0, 1.0, 0.0),
                v(0.0, 1.0, 0.0),
                v(-1.0, 0.0, 0.0),
                v(1.0, 0.0, 0.0)
            ) - 1.0)
                .abs()
                < 1e-6
        );
        // Past the segment's end.
        assert!(
            (segment_gap(v(3.0, 0.0, 0.0), v(3.0, 0.0, 0.0), o, v(1.0, 0.0, 0.0)) - 2.0).abs()
                < 1e-6
        );
        // Crossing segments 0.5 apart.
        assert!(
            (segment_gap(
                v(-1.0, 0.0, 0.0),
                v(1.0, 0.0, 0.0),
                v(0.0, -1.0, 0.5),
                v(0.0, 1.0, 0.5)
            ) - 0.5)
                .abs()
                < 1e-6
        );
        // Parallel segments.
        assert!(
            (segment_gap(o, v(1.0, 0.0, 0.0), v(0.5, 0.3, 0.0), v(2.0, 0.3, 0.0)) - 0.3).abs()
                < 1e-6
        );
        // Skew, closest at an end.
        assert!(
            (segment_gap(o, v(1.0, 0.0, 0.0), v(2.0, -1.0, 0.0), v(2.0, 1.0, 0.0)) - 1.0).abs()
                < 1e-6
        );
    }

    #[test]
    fn the_scene_has_the_mast_lattice_and_the_jib_truss() {
        let scene = SceneFile::from_ron(crate::scene::SKELETON_ROW).unwrap();
        let bars = scene_bars(&scene);
        let mast = bars.iter().filter(|b| b.a.x.abs() < 1.2).count();
        let jib = bars.iter().filter(|b| b.a.x > 3.0 && b.a.y > 169.0).count();
        assert!(mast > 300, "{mast} mast bars");
        assert!(jib > 60, "{jib} jib bars");
        // The truss stays under the top chord Troy walks on.
        assert!(bars.iter().all(|b| b.a.y.max(b.b.y) <= 171.0));
        // The top chord and the two bottom chords, in pieces of about 2 m.
        let chords = chord_pieces(&scene);
        let top: Vec<_> = chords.iter().filter(|c| c.from.y == 171.0).collect();
        assert_eq!(top.len(), 30);
        assert!(top
            .iter()
            .all(|c| (c.to - c.from).length() <= CHORD_PIECE_M));
        assert_eq!(chords.len() - top.len(), 2 * 29);
        assert!((jib_bottom(&scene).unwrap() - 168.9).abs() < 1e-4);
        // A chord piece across the sight of Troy clears only while he falls.
        let piece = top[13];
        let eye = Vec3::new(piece.from.x + 1.0, 176.0, 0.0);
        let sights = sight_ends(eye, Vec3::new(piece.from.x + 1.0, 165.0, 0.0));
        assert!(chord_cleared(piece, eye, Some(&sights), true));
        assert!(!chord_cleared(piece, eye, Some(&sights), false));
    }
}
