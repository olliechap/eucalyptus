//! Foliage types, scatter rules and hand placements as data (TERR-08). The cook
//! (`euc_terrain_cook::FoliageScatter`) turns them into each cell's instance list; ground
//! cover runs the same rules on the GPU (TERR-09).

use euc_math::{det, Quat, WorldPos};

use crate::{CollisionClass, FoliageTier, ShadowMode, SplineKind, TerrainError, TerrainLayerId};

/// Set in [`crate::FoliageInstance::flags`] on an instance that was placed by hand (or by a
/// procgen graph's placements) rather than scattered by a rule.
pub const FOLIAGE_FLAG_PLACED: u8 = 1;

/// The least and greatest [`FoliageType::min_spacing_m`].
pub const MIN_FOLIAGE_SPACING_M: f32 = 0.25;
pub const MAX_FOLIAGE_SPACING_M: f32 = 32.0;

/// The least and greatest scale an instance can store (the `MTFL` scale code's range).
pub const MIN_FOLIAGE_SCALE: f32 = 0.0625;
pub const MAX_FOLIAGE_SCALE: f32 = 15.9;

/// What one kind of tree, bush or rock is. A world's types are a table, and each type's place in
/// it is its [`id`](Self::id): instances, edit logs and saves name a type by that number, and where
/// a rule plants its trees depends on it. [`foliage_table`] builds the table from types written in
/// any order. What scatters or bakes them refuses one that is out of place, so adding or moving a
/// type cannot renumber another and bring its felled trees back (TERR-42).
#[derive(Clone, PartialEq, Debug)]
pub struct FoliageType {
    /// The type's number for the life of the world: its place in the table. Give a new type the
    /// next number. A type taken out of the world keeps its entry, with no rule and no placement.
    /// Never give a used number to another type: nothing here can see that it was used.
    pub id: u16,
    pub name: String,
    /// The cook scatters `Persistent` types only; `GroundCover` is scattered on the GPU.
    pub tier: FoliageTier,
    /// Instances are scaled uniformly between these, both within
    /// [`MIN_FOLIAGE_SCALE`]..=[`MAX_FOLIAGE_SCALE`].
    pub scale_range: (f32, f32),
    /// 0 grows straight up, 1 along the ground's normal, between leans part of the way.
    pub align_to_normal: f32,
    /// No two instances of this type are nearer than this; an instance of this type and one
    /// of another keep the mean of their two spacings apart.
    pub min_spacing_m: f32,
    /// Not drawn from this distance on; 0 is no limit (TERR-18 draws).
    pub cull_distance_m: f32,
    /// What the author wants of the type. The game gives a `Solid` one its shape
    /// (`FoliageColliders`, with the `physics` feature), and `FoliageColliders::check` holds the
    /// two against each other. `Soft` has no effect yet.
    pub collision: CollisionClass,
    pub shadows: ShadowMode,
}

impl FoliageType {
    /// A type of scale 1, upright, solid, casting shadows, with no cull distance.
    pub fn new(id: u16, name: &str, tier: FoliageTier, min_spacing_m: f32) -> FoliageType {
        FoliageType {
            id,
            name: name.to_string(),
            tier,
            scale_range: (1.0, 1.0),
            align_to_normal: 0.0,
            min_spacing_m,
            cull_distance_m: 0.0,
            collision: CollisionClass::Solid,
            shadows: ShadowMode::All,
        }
    }

    pub fn validate(&self) -> Result<(), TerrainError> {
        let bad = TerrainError::BadFoliage;
        let (lo, hi) = self.scale_range;
        let in_scale = |s: f32| (MIN_FOLIAGE_SCALE..=MAX_FOLIAGE_SCALE).contains(&s);
        if !in_scale(lo) || !in_scale(hi) || lo > hi {
            return Err(bad(
                "a type's scale range is out of order or out of 1/16 to 16",
            ));
        }
        if !(0.0..=1.0).contains(&self.align_to_normal) {
            return Err(bad("a type's normal alignment is not between 0 and 1"));
        }
        if !(MIN_FOLIAGE_SPACING_M..=MAX_FOLIAGE_SPACING_M).contains(&self.min_spacing_m) {
            return Err(bad("a type's spacing is not between 0.25 and 32 m"));
        }
        if !(self.cull_distance_m.is_finite() && self.cull_distance_m >= 0.0) {
            return Err(bad("a type's cull distance is negative or not finite"));
        }
        Ok(())
    }
}

/// Sorts types written in any order into a world's table. Refuses two types with one id, and a gap
/// in the ids.
pub fn foliage_table(mut types: Vec<FoliageType>) -> Result<Vec<FoliageType>, TerrainError> {
    types.sort_by_key(|t| t.id);
    let bad = |message| Err(TerrainError::BadFoliageTable(message));
    for (place, t) in types.iter().enumerate() {
        let id = usize::from(t.id);
        if id < place {
            // Every place before this one has its own type.
            let other = &types[id].name;
            return bad(format!("{other:?} and {:?} both have id {id}", t.name));
        }
        if id > place {
            return bad(format!(
                "no type has id {place}, and {:?} has {id}: a type taken out of the world keeps its \
                 entry, with no rule and no placement",
                t.name
            ));
        }
    }
    Ok(types)
}

/// Whether every type is at the place its id says. What names types by their place calls it: it
/// cannot sort the table for a caller whose rules already name places.
pub fn check_foliage_table(types: &[FoliageType]) -> Result<(), TerrainError> {
    match types
        .iter()
        .enumerate()
        .find(|(place, t)| usize::from(t.id) != *place)
    {
        None => Ok(()),
        Some((place, t)) => Err(TerrainError::BadFoliageTable(format!(
            "{:?} has id {} and is at place {place}: a type's place is its id",
            t.name, t.id
        ))),
    }
}

/// A piecewise-linear function from a measure (a weight, degrees, metres) to a density
/// factor in 0 to 1, held at its first and last point. No points is 1 everywhere.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct DensityCurve {
    points: Vec<[f32; 2]>,
}

/// Most points a [`DensityCurve`] can have.
pub const MAX_CURVE_POINTS: usize = 16;

impl DensityCurve {
    /// 1 everywhere.
    pub fn one() -> DensityCurve {
        DensityCurve { points: Vec::new() }
    }

    /// Points `[x, y]`, `x` strictly ascending, `y` in 0 to 1, all finite; at most
    /// [`MAX_CURVE_POINTS`].
    pub fn new(points: Vec<[f32; 2]>) -> Result<DensityCurve, TerrainError> {
        let bad = TerrainError::BadFoliage;
        if points.len() > MAX_CURVE_POINTS {
            return Err(bad("a density curve has more than 16 points"));
        }
        if points
            .iter()
            .any(|[x, y]| !x.is_finite() || !(0.0..=1.0).contains(y))
        {
            return Err(bad("a density curve point is not finite or not in 0 to 1"));
        }
        if points.windows(2).any(|w| w[0][0] >= w[1][0]) {
            return Err(bad("a density curve's points are not in ascending order"));
        }
        Ok(DensityCurve { points })
    }

    /// 1 below `x0`, falling linearly to 0 at `x1`: "up to x0, none past x1".
    pub fn falling(x0: f32, x1: f32) -> Result<DensityCurve, TerrainError> {
        DensityCurve::new(vec![[x0, 1.0], [x1, 0.0]])
    }

    /// 0 below `x0`, rising linearly to 1 at `x1`: "none up to x0, all past x1".
    pub fn rising(x0: f32, x1: f32) -> Result<DensityCurve, TerrainError> {
        DensityCurve::new(vec![[x0, 0.0], [x1, 1.0]])
    }

    pub fn points(&self) -> &[[f32; 2]] {
        &self.points
    }

    /// The factor at `x`. NaN reads the first point.
    pub fn at(&self, x: f32) -> f32 {
        let Some(first) = self.points.first() else {
            return 1.0;
        };
        if x.is_nan() || x <= first[0] {
            return first[1];
        }
        for pair in self.points.windows(2) {
            let ([x0, y0], [x1, y1]) = (pair[0], pair[1]);
            if x <= x1 {
                return y0 + (y1 - y0) * ((x - x0) / (x1 - x0));
            }
        }
        self.points[self.points.len() - 1][1]
    }
}

/// Gradient noise over the ground, turned into a factor by `curve` (over the noise value, −1
/// to 1).
#[derive(Clone, PartialEq, Debug)]
pub struct ScatterNoise {
    pub seed: u64,
    /// Metres per noise period.
    pub scale_m: f32,
    pub curve: DensityCurve,
}

/// Where and how densely one foliage type grows. The density at a point is
/// `density_per_m2` times every curve's factor there.
#[derive(Clone, PartialEq, Debug)]
pub struct ScatterRule {
    /// Index of the type in the world's table.
    pub type_index: u16,
    /// Instances per square metre where every factor is 1, before spacing thins them.
    pub density_per_m2: f32,
    /// Factor from the weights (0 to 1) of the listed layers: the greatest over the list. An
    /// empty list is 1; a layer not in the list adds nothing.
    pub layer_weights: Vec<(TerrainLayerId, DensityCurve)>,
    /// Factor from the ground's slope in degrees.
    pub slope_deg: DensityCurve,
    /// Factor from the ground's world height in metres.
    pub altitude_m: DensityCurve,
    /// Factor from the distance in metres to the edge of the nearest spline of a kind
    /// (negative on it): "no trees within 6 m of roads".
    pub spline_distance: Option<(SplineKind, DensityCurve)>,
    pub noise: Option<ScatterNoise>,
    /// The rule's own random stream. Two rules of one type need different seeds.
    pub seed: u64,
}

impl ScatterRule {
    /// A rule with no curves: `density_per_m2` everywhere there is ground.
    pub fn new(type_index: u16, density_per_m2: f32, seed: u64) -> ScatterRule {
        ScatterRule {
            type_index,
            density_per_m2,
            layer_weights: Vec::new(),
            slope_deg: DensityCurve::one(),
            altitude_m: DensityCurve::one(),
            spline_distance: None,
            noise: None,
            seed,
        }
    }

    pub fn validate(&self) -> Result<(), TerrainError> {
        let bad = TerrainError::BadFoliage;
        if !(self.density_per_m2.is_finite() && self.density_per_m2 >= 0.0) {
            return Err(bad("a rule's density is negative or not finite"));
        }
        if let Some(noise) = &self.noise
            && !(noise.scale_m.is_finite() && noise.scale_m > 0.0)
        {
            return Err(bad("a rule's noise scale is not a positive length"));
        }
        Ok(())
    }
}

/// One instance placed by hand or by a procgen graph: kept as given, never thinned.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct FoliagePlacement {
    pub type_index: u16,
    pub position: WorldPos,
    pub rotation: Quat,
    pub scale: f32,
}

/// A turn of `yaw` radians about up, then a lean from up towards the unit vector `up` by
/// `align` (0 to 1): the cook leans a scattered instance towards the ground normal by its
/// type's `align_to_normal`, and a procgen bake turns a placement's `up` and `yaw` into a
/// rotation with `align` 1 (PROC-21). Only basic operations and `det::soft`, so the bits are the same on every
/// machine.
pub fn foliage_rotation(yaw: f64, up: [f64; 3], align: f64) -> Quat {
    let half = yaw * 0.5;
    let (ys, yc) = (det::soft::sin64(half), det::soft::cos64(half));
    // The leaned up vector, then the shortest turn from up to it: (v × up-ish, 1 + v.y).
    let v = [up[0] * align, 1.0 - align + up[1] * align, up[2] * align];
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let v = if len > 1e-9 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [0.0, 1.0, 0.0]
    };
    // Rotation from (0, 1, 0) to v: axis (v.z, 0, -v.x), w = 1 + v.y, normalised.
    let (tx, tz, tw) = (v[2], -v[0], 1.0 + v[1]);
    let tl = (tx * tx + tz * tz + tw * tw).sqrt();
    let (tx, tz, tw) = if tl > 1e-9 {
        (tx / tl, tz / tl, tw / tl)
    } else {
        (0.0, 0.0, 1.0)
    };
    // tilt * yaw, with tilt = (tx, 0, tz, tw) and yaw = (0, ys, 0, yc).
    let x = tw * 0.0 + tx * yc + 0.0 * 0.0 - tz * ys;
    let y = tw * ys - tx * 0.0 + 0.0 * yc + tz * 0.0;
    let z = tw * 0.0 + tx * ys - 0.0 * 0.0 + tz * yc;
    let w = tw * yc - tx * 0.0 - 0.0 * ys - tz * 0.0;
    Quat {
        x: x as f32,
        y: y as f32,
        z: z as f32,
        w: w as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::Vec3;

    #[test]
    fn foliage_rotation_is_unit_and_leans_to_up() {
        let n = {
            let v = [0.3f64, 0.9, -0.2];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            [v[0] / l, v[1] / l, v[2] / l]
        };
        for yaw in [0.0, 1.0, 2.5, 6.0] {
            for align in [0.0, 0.5, 1.0] {
                let q = foliage_rotation(yaw, n, align);
                let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
                assert!((len - 1.0).abs() < 1e-6);
                let up = q.rotate(Vec3::Y);
                let want = Vec3::new(
                    (n[0] * align) as f32,
                    (1.0 - align + n[1] * align) as f32,
                    (n[2] * align) as f32,
                )
                .normalize_or_zero();
                assert!((up - want).length() < 1e-5, "{up:?} {want:?}");
                // The yaw turns the instance's forward about its up.
                if align == 0.0 {
                    let fwd = q.rotate(Vec3::Z);
                    let want = Vec3::new(yaw.sin() as f32, 0.0, yaw.cos() as f32);
                    assert!((fwd - want).length() < 1e-5, "{fwd:?} {want:?}");
                }
            }
        }
    }

    #[test]
    fn curves_are_linear_and_held_at_their_ends() {
        assert_eq!(DensityCurve::one().at(-1e9), 1.0);
        let c = DensityCurve::new(vec![[0.0, 0.0], [10.0, 1.0], [20.0, 0.5]]).unwrap();
        assert_eq!(c.at(-5.0), 0.0);
        assert_eq!(c.at(5.0), 0.5);
        assert_eq!(c.at(10.0), 1.0);
        assert_eq!(c.at(15.0), 0.75);
        assert_eq!(c.at(99.0), 0.5);
        assert_eq!(c.at(f32::NAN), 0.0);
        let f = DensityCurve::falling(30.0, 40.0).unwrap();
        assert_eq!((f.at(0.0), f.at(35.0), f.at(45.0)), (1.0, 0.5, 0.0));
        let r = DensityCurve::rising(2.0, 6.0).unwrap();
        assert_eq!((r.at(0.0), r.at(4.0), r.at(10.0)), (0.0, 0.5, 1.0));
    }

    #[test]
    fn foliage_table_sorts_and_refuses_repeats_and_gaps() {
        let ty = |id: u16| FoliageType::new(id, &format!("t{id}"), FoliageTier::Persistent, 1.0);
        let table = foliage_table(vec![ty(2), ty(0), ty(1)]).unwrap();
        assert_eq!(table, [ty(0), ty(1), ty(2)]);
        assert_eq!(check_foliage_table(&table), Ok(()));
        assert_eq!(foliage_table(Vec::new()), Ok(Vec::new()));
        assert_eq!(check_foliage_table(&[]), Ok(()));

        let message = |types| foliage_table(types).unwrap_err().to_string();
        let mut other = ty(1);
        other.name = "elm".into();
        let twice = message(vec![ty(1), ty(0), other]);
        assert!(
            twice.contains("\"t1\" and \"elm\" both have id 1"),
            "{twice}"
        );
        for types in [vec![ty(3), ty(0), ty(1)], vec![ty(3)]] {
            let gap = message(types);
            assert!(gap.contains("\"t3\" has 3"), "{gap}");
            assert!(gap.contains("keeps its entry"), "{gap}");
        }
        let moved = check_foliage_table(&[ty(1), ty(0)]).unwrap_err();
        assert!(moved
            .to_string()
            .contains("\"t1\" has id 1 and is at place 0"));

        // Every id there is, and one type more.
        let mut all: Vec<FoliageType> = (0..=u16::MAX).rev().map(ty).collect();
        assert_eq!(foliage_table(all.clone()).unwrap().len(), 65_536);
        all.push(ty(7));
        assert!(foliage_table(all).is_err());
    }

    #[test]
    fn curves_and_types_out_of_range_are_refused() {
        for points in [
            vec![[0.0, 1.5]],
            vec![[0.0, -0.1]],
            vec![[f32::NAN, 0.5]],
            vec![[1.0, 0.5], [1.0, 0.6]],
            vec![[2.0, 0.5], [1.0, 0.6]],
            (0..17).map(|i| [i as f32, 0.5]).collect(),
        ] {
            assert!(DensityCurve::new(points).is_err());
        }
        let good = FoliageType::new(0, "pine", FoliageTier::Persistent, 4.0);
        assert_eq!(good.validate(), Ok(()));
        let mut t = good.clone();
        t.min_spacing_m = 0.1;
        assert!(t.validate().is_err());
        t = good.clone();
        t.scale_range = (2.0, 1.0);
        assert!(t.validate().is_err());
        t = good.clone();
        t.scale_range = (0.5, 20.0);
        assert!(t.validate().is_err());
        t = good.clone();
        t.align_to_normal = 1.5;
        assert!(t.validate().is_err());
        t = good;
        t.cull_distance_m = f32::INFINITY;
        assert!(t.validate().is_err());
        let mut rule = ScatterRule::new(0, 0.1, 1);
        assert_eq!(rule.validate(), Ok(()));
        rule.density_per_m2 = f32::NAN;
        assert!(rule.validate().is_err());
        rule.density_per_m2 = 0.1;
        rule.noise = Some(ScatterNoise {
            seed: 1,
            scale_m: 0.0,
            curve: DensityCurve::one(),
        });
        assert!(rule.validate().is_err());
    }
}
