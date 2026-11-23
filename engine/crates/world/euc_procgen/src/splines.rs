//! Splines as generated values: highways, roads, rivers, paths and rail lines (PROC-09).
//!
//! A [`GenSpline`] is a polyline of control points with a width and a bank at each, the same
//! data a terrain spline (`euc_terrain::SplineRoad`) is drawn through, plus what a generator
//! knows about it: what kind of line it is, a tag naming the node's role for it (`"highway"`),
//! and its lanes and speed. The bake turns each into a terrain spline (PROC-10).
//!
//! A [`SplineSet`] holds the splines that reach a rectangle of the lattice. A spline is never
//! cut: every piece that a spline's bounds touch holds the whole of it, so a node that reads
//! splines sees the same lines whatever tile it runs in. A set is kept in id order.

use crate::{GridRect, OutputElementId, ProcError};

/// What kind of line a spline is. The same kinds as a terrain spline's.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum SplineClass {
    Road,
    River,
    Path,
    Rail,
}

impl SplineClass {
    pub(crate) fn code(self) -> u8 {
        match self {
            SplineClass::Road => 0,
            SplineClass::River => 1,
            SplineClass::Path => 2,
            SplineClass::Rail => 3,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => SplineClass::Road,
            1 => SplineClass::River,
            2 => SplineClass::Path,
            3 => SplineClass::Rail,
            _ => return None,
        })
    }
}

/// One control point.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SplineVertex {
    /// World `[x, y, z]` in metres; `y` is up. For a road, `y` is the road surface.
    pub pos: [f64; 3],
    /// Width in metres, edge to edge.
    pub width_m: f32,
    /// Bank in radians; positive lowers the right edge, facing the way the spline runs.
    pub bank_rad: f32,
}

/// One generated spline.
#[derive(Clone, PartialEq, Debug)]
pub struct GenSpline {
    pub id: OutputElementId,
    pub class: SplineClass,
    /// What the line is for, as the node that made it names it (`"highway"`). The bake picks a
    /// road style by it.
    pub tag: String,
    /// Traffic lanes in each direction; 0 for a line with no traffic (a river).
    pub lanes_each_way: u8,
    /// Speed limit in metres per second; 0 for none.
    pub speed_limit_mps: f32,
    /// At least two control points, in the order the line runs.
    pub points: Vec<SplineVertex>,
}

impl GenSpline {
    /// The ground rectangle the line covers with its width: `[x, z]` of the near corner and of
    /// the far corner, both included.
    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for point in &self.points {
            let half = f64::from(point.width_m) * 0.5;
            min[0] = min[0].min(point.pos[0] - half);
            min[1] = min[1].min(point.pos[2] - half);
            max[0] = max[0].max(point.pos[0] + half);
            max[1] = max[1].max(point.pos[2] + half);
        }
        (min, max)
    }

    /// The length of the centre line through the control points, in metres along the ground.
    pub fn length_m(&self) -> f64 {
        self.points
            .windows(2)
            .map(|pair| {
                let dx = pair[1].pos[0] - pair[0].pos[0];
                let dz = pair[1].pos[2] - pair[0].pos[2];
                (dx * dx + dz * dz).sqrt()
            })
            .sum()
    }

    /// The widest the line is anywhere, in metres.
    pub fn max_width_m(&self) -> f32 {
        self.points.iter().fold(0.0, |w, p| w.max(p.width_m))
    }

    fn check(&self) -> Result<(), ProcError> {
        let bad = |reason: &str| {
            Err(ProcError::Field(format!(
                "spline {:#x}: {reason}",
                self.id.0
            )))
        };
        if self.points.len() < 2 {
            return bad("fewer than two points");
        }
        for point in &self.points {
            if !point.pos.iter().all(|v| v.is_finite()) {
                return bad("a point is not a number");
            }
            if !(point.width_m > 0.0 && point.width_m.is_finite()) {
                return bad("a width is not positive");
            }
            if !point.bank_rad.is_finite() {
                return bad("a bank is not a number");
            }
        }
        if !(self.speed_limit_mps >= 0.0 && self.speed_limit_mps.is_finite()) {
            return bad("the speed limit is not a number of at least 0");
        }
        Ok(())
    }

    /// The spline's bytes for hashing and bit comparison, appended to `out`.
    pub(crate) fn write_bits(&self, out: &mut Vec<u8>) {
        out.extend(self.id.0.to_le_bytes());
        out.push(self.class.code());
        out.extend((self.tag.len() as u32).to_le_bytes());
        out.extend(self.tag.as_bytes());
        out.push(self.lanes_each_way);
        out.extend(self.speed_limit_mps.to_bits().to_le_bytes());
        out.extend((self.points.len() as u64).to_le_bytes());
        for point in &self.points {
            for value in point.pos {
                out.extend(value.to_bits().to_le_bytes());
            }
            out.extend(point.width_m.to_bits().to_le_bytes());
            out.extend(point.bank_rad.to_bits().to_le_bytes());
        }
    }
}

/// The splines that reach a rectangle of the lattice, whole, in id order.
#[derive(Clone, PartialEq, Debug)]
pub struct SplineSet {
    rect: GridRect,
    resolution_m: f32,
    splines: Vec<GenSpline>,
}

impl SplineSet {
    /// A set over `rect` at `resolution_m`. Refused if a spline has fewer than two points, a
    /// value that is not a number or a width that is not positive, or shares its id with
    /// another. Splines that do not reach the rectangle are left out; one that reaches it is
    /// kept whole.
    pub fn new(
        rect: GridRect,
        resolution_m: f32,
        mut splines: Vec<GenSpline>,
    ) -> Result<Self, ProcError> {
        for spline in &splines {
            spline.check()?;
        }
        splines.retain(|spline| Self::reaches(spline, rect, resolution_m));
        splines.sort_by_key(|spline| spline.id);
        if let Some(pair) = splines.windows(2).find(|pair| pair[0].id == pair[1].id) {
            return Err(ProcError::Field(format!(
                "two splines share the id {:#x}",
                pair[0].id.0
            )));
        }
        Ok(Self {
            rect,
            resolution_m,
            splines,
        })
    }

    pub fn empty(rect: GridRect, resolution_m: f32) -> Self {
        Self {
            rect,
            resolution_m,
            splines: Vec::new(),
        }
    }

    pub fn rect(&self) -> GridRect {
        self.rect
    }

    pub fn resolution_m(&self) -> f32 {
        self.resolution_m
    }

    /// The splines, in id order.
    pub fn splines(&self) -> &[GenSpline] {
        &self.splines
    }

    pub fn len(&self) -> usize {
        self.splines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.splines.is_empty()
    }

    /// Whether `spline`, with its width, reaches the world rectangle of `rect`.
    pub fn reaches(spline: &GenSpline, rect: GridRect, resolution_m: f32) -> bool {
        let (x1, z1) = rect.end();
        let near = GridRect::world(rect.x, rect.z, resolution_m);
        let far = GridRect::world(x1, z1, resolution_m);
        let (min, max) = spline.bounds();
        max[0] >= near[0] && min[0] < far[0] && max[1] >= near[1] && min[1] < far[1]
    }

    /// The splines of every part that reach `rect`, as one set. A spline two parts both hold
    /// (the same id) is taken once.
    pub fn gather<'a>(
        rect: GridRect,
        resolution_m: f32,
        parts: impl IntoIterator<Item = &'a Self>,
    ) -> Result<Self, ProcError> {
        let mut splines: Vec<GenSpline> = Vec::new();
        for part in parts {
            splines.extend(
                part.splines
                    .iter()
                    .filter(|spline| Self::reaches(spline, rect, resolution_m))
                    .cloned(),
            );
        }
        splines.sort_by_key(|spline| spline.id);
        splines.dedup_by(|b, a| a.id == b.id);
        Self::new(rect, resolution_m, splines)
    }

    /// True when both sets cover the same rectangle with the same splines, to the bit.
    pub fn same_bits(&self, other: &Self) -> bool {
        self.rect == other.rect && self.content_hash() == other.content_hash()
    }

    /// BLAKE3 over the rectangle and every spline's bits, in id order.
    pub fn content_hash(&self) -> [u8; 32] {
        let mut bytes = Vec::new();
        bytes.extend(self.rect.x.to_le_bytes());
        bytes.extend(self.rect.z.to_le_bytes());
        bytes.extend(self.rect.w.to_le_bytes());
        bytes.extend(self.rect.h.to_le_bytes());
        bytes.extend(self.resolution_m.to_bits().to_le_bytes());
        for spline in &self.splines {
            spline.write_bits(&mut bytes);
        }
        *blake3::hash(&bytes).as_bytes()
    }

    /// Bytes of data held, for cache accounting.
    pub(crate) fn byte_size(&self) -> u64 {
        self.splines
            .iter()
            .map(|spline| 48 + spline.tag.len() as u64 + spline.points.len() as u64 * 32)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: u64, from: [f64; 2], to: [f64; 2], width: f32) -> GenSpline {
        let vertex = |p: [f64; 2]| SplineVertex {
            pos: [p[0], 0.0, p[1]],
            width_m: width,
            bank_rad: 0.0,
        };
        GenSpline {
            id: OutputElementId(id),
            class: SplineClass::Road,
            tag: "highway".into(),
            lanes_each_way: 2,
            speed_limit_mps: 30.0,
            points: vec![vertex(from), vertex(to)],
        }
    }

    #[test]
    fn a_set_is_in_id_order_and_refuses_bad_splines() {
        let rect = GridRect::new(0, 0, 10, 10);
        let set = SplineSet::new(
            rect,
            1.0,
            vec![
                line(9, [0.0, 0.0], [5.0, 5.0], 2.0),
                line(2, [1.0, 1.0], [3.0, 1.0], 2.0),
            ],
        )
        .expect("set");
        let ids: Vec<u64> = set.splines().iter().map(|s| s.id.0).collect();
        assert_eq!(ids, [2, 9]);
        assert!((set.splines()[0].length_m() - 2.0).abs() < 1e-12);
        let twice = vec![
            line(1, [0.0; 2], [1.0, 0.0], 1.0),
            line(1, [0.0; 2], [2.0, 0.0], 1.0),
        ];
        assert!(SplineSet::new(rect, 1.0, twice).is_err());
        let mut short = line(3, [0.0; 2], [1.0, 0.0], 1.0);
        short.points.pop();
        assert!(SplineSet::new(rect, 1.0, vec![short]).is_err());
        let mut thin = line(3, [0.0; 2], [1.0, 0.0], 1.0);
        thin.points[1].width_m = 0.0;
        assert!(SplineSet::new(rect, 1.0, vec![thin]).is_err());
        let mut nan = line(3, [0.0; 2], [1.0, 0.0], 1.0);
        nan.points[0].pos[1] = f64::NAN;
        assert!(SplineSet::new(rect, 1.0, vec![nan]).is_err());
    }

    #[test]
    fn gather_keeps_whole_splines_that_reach_the_rectangle() {
        let whole = SplineSet::new(
            GridRect::new(0, 0, 100, 100),
            2.0,
            vec![
                line(1, [10.0, 10.0], [190.0, 10.0], 4.0),
                line(2, [10.0, 150.0], [20.0, 190.0], 4.0),
                // Its centre stays out of the rectangle below; its width reaches in.
                line(3, [61.0, 10.0], [61.0, 30.0], 4.0),
            ],
        )
        .expect("set");
        let part = GridRect::new(0, 0, 30, 30); // world 0..60
        let gathered = SplineSet::gather(part, 2.0, [&whole]).expect("gathers");
        let ids: Vec<u64> = gathered.splines().iter().map(|s| s.id.0).collect();
        assert_eq!(ids, [1, 3]);
        assert_eq!(gathered.splines()[0], whole.splines()[0], "never cut");
        // Two overlapping parts give each spline once.
        let again = SplineSet::gather(part, 2.0, [&whole, &whole]).expect("gathers");
        assert!(again.same_bits(&gathered));
    }
}
