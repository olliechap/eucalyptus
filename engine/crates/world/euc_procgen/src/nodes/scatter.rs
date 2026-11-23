//! Scatter: points spread over the ground, thinned and filtered by masks and by each other,
//! and turned into placements.
//!
//! Every scatter here is laid out on a lattice in world metres that belongs to the node, not
//! to the tile it happens to run in: a cell of the lattice offers one candidate point at a
//! hashed place, and which candidates survive depends only on the candidates near them. So a
//! tile's points are exactly the whole world's points that fall inside it, and a point's
//! [`OutputElementId`] names the lattice cell it came from, which is still the same after the
//! graph is edited and run again.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_math::det::soft;
use euc_math::{mix64, StreamId};

use super::type_name;
use crate::{
    Field, GenContext, GridRect, NodeDesc, NodeInputs, NodeOutputs, OutputElementId, ParamDesc,
    ParamValue, Params, PinData, PinDesc, PinType, Placement, PlacementSet, PointSet, ProcError,
    ProcNode, ScatterPoint,
};

/// The most cells of its lattice `scatter.poisson@1` will consider in one piece.
pub const MAX_SCATTER_CELLS: u64 = 1 << 26;

fn points_output(set: PointSet) -> NodeOutputs {
    NodeOutputs::new().with("points", PinData::PointSet(Arc::new(set)))
}

/// The value of `field` at the sample whose square holds the world point `(x, z)`.
fn sample(field: &Field, resolution_m: f32, x: f64, z: f64) -> f32 {
    let res = f64::from(resolution_m);
    field.at((x / res).floor() as i64, (z / res).floor() as i64)
}

/// The squared distance between two ground points, written out: Rust leaves the precision of
/// `powi` unspecified, and this crate's output is pinned (PROC-19).
fn distance_sq(ax: f64, az: f64, bx: f64, bz: f64) -> f64 {
    let (dx, dz) = (ax - bx, az - bz);
    dx * dx + dz * dz
}

/// The world rectangle of `rect`: near corner and far corner.
fn bounds(rect: GridRect, resolution_m: f32) -> ([f64; 2], [f64; 2]) {
    let (x1, z1) = rect.end();
    (
        GridRect::world(rect.x, rect.z, resolution_m),
        GridRect::world(x1, z1, resolution_m),
    )
}

/// `scatter.poisson@1`: points no closer together than `spacing_m`, evenly but not regularly
/// spread (a Poisson-disc scatter).
///
/// The node's lattice has cells `spacing_m / √2` across, so a cell can hold at most one
/// point. Each cell offers one candidate at a hashed position with a hashed priority. A
/// candidate is dropped at once where the optional `density` mask (times `density`) says
/// so, by chance; where the optional `exclude` mask is at least `exclude_level`; and within
/// `avoid_radius_m` of a point of the optional `avoid` set. Then, `rounds` times: a candidate
/// with no surviving neighbour of higher priority within the spacing is kept, and candidates
/// within the spacing of a kept point are dropped. One round leaves gaps; three fill most of
/// what can be filled.
///
/// Each point gets a rotation, a scale between `scale_min` and `scale_max`, and one of
/// `variants` variants, all hashed from its cell.
///
/// **Clusters** (PROC-18): with `cluster_max` above 0 and a `cluster_radius_m`, each kept point
/// is a parent with `cluster_min` to `cluster_max` children (hashed from its cell), spread evenly
/// over the disc of that radius around it. A child is dropped where the exclude mask is at
/// least `exclude_level` or near a point of the avoid set, as a parent is; children keep no
/// spacing. Child `i` (from 1) of the parent in lattice cell `(cx, cz)` has the id
/// `OutputElementId::in_cell(node, cx, cz, i)`, the parent index 0; with
/// `cluster_keep_parent` off only the children are output.
///
/// The halo is `(2 · rounds + 1) · spacing_m` plus `avoid_radius_m` and `cluster_radius_m`.
pub struct Poisson;

impl Poisson {
    fn reach_m(params: &Params) -> f32 {
        let spacing = params.f32("spacing_m").unwrap_or(0.0);
        let rounds = params.i64("rounds").unwrap_or(1).max(1) as f32;
        let avoid = params.f32("avoid_radius_m").unwrap_or(0.0);
        let cluster = params.f32("cluster_radius_m").unwrap_or(0.0);
        // A point depends on candidates up to 2 · rounds spacings away, and each of those on
        // avoid points up to the avoid radius beyond it. A child lies within the cluster radius
        // of its parent.
        (2.0 * rounds + 1.0) * spacing + avoid + cluster
    }
}

impl ProcNode for Poisson {
    fn desc(&self) -> NodeDesc {
        let p = |name: &str, value: f64, min: f64, max: f64, help: &str| {
            ParamDesc::new(name, ParamValue::Float(value), help).range(min, max)
        };
        NodeDesc {
            name: type_name("scatter.poisson", 1),
            category: "scatter".into(),
            inputs: vec![
                PinDesc::optional("density", PinType::Mask),
                PinDesc::optional("exclude", PinType::Mask),
                PinDesc::optional("avoid", PinType::PointSet),
            ],
            outputs: vec![PinDesc::new("points", PinType::PointSet)],
            params: vec![
                p("spacing_m", 4.0, 0.05, 10_000.0, "The least distance between two points.").unit("m"),
                ParamDesc::new("rounds", ParamValue::Int(3), "Passes that fill the gaps the pass before left; more is denser and needs a wider halo.").range(1.0, 8.0),
                p("density", 1.0, 0.0, 1.0, "The share of candidates considered at all; multiplies the density mask."),
                p("exclude_level", 0.5, 0.0, 1.0, "No point where the exclude mask is at least this."),
                p("avoid_radius_m", 0.0, 0.0, 10_000.0, "No point this close to a point of the avoid set.").unit("m"),
                p("scale_min", 1.0, 0.001, 1000.0, "The smallest scale a point gets."),
                p("scale_max", 1.0, 0.001, 1000.0, "The largest scale a point gets."),
                ParamDesc::new("variants", ParamValue::Int(1), "How many variants points are dealt between.").range(1.0, 65_536.0),
                ParamDesc::new("cluster_min", ParamValue::Int(0), "The fewest children a point gets when clustering.").range(0.0, 256.0),
                ParamDesc::new("cluster_max", ParamValue::Int(0), "The most children a point gets; 0 is no clusters.").range(0.0, 256.0),
                p("cluster_radius_m", 0.0, 0.0, 10_000.0, "How far from its parent a child can be.").unit("m"),
                ParamDesc::new("cluster_keep_parent", ParamValue::Bool(true), "Output each parent as well as its children."),
            ],
        }
    }

    fn halo_m(&self, params: &Params) -> f32 {
        Self::reach_m(params)
    }

    fn halo_samples(&self, _params: &Params) -> u32 {
        // A candidate at the very edge of the reach reads the mask sample whose square holds it.
        1
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let spacing = params.f64("spacing_m")?;
        let rounds = params.i64("rounds")? as usize;
        let share = params.f32("density")?;
        let exclude_level = params.f32("exclude_level")?;
        let avoid_radius = params.f64("avoid_radius_m")?;
        let (scale_min, scale_max) = (params.f32("scale_min")?, params.f32("scale_max")?);
        if scale_max < scale_min {
            return Err(ProcError::Param {
                name: "scale_max".into(),
                reason: format!("{scale_max} is below scale_min, {scale_min}"),
            });
        }
        let variants = params.i64("variants")? as u64;
        let (cluster_min, cluster_max) = (
            params.i64("cluster_min")? as u64,
            params.i64("cluster_max")? as u64,
        );
        if cluster_max < cluster_min {
            return Err(ProcError::Param {
                name: "cluster_max".into(),
                reason: format!("{cluster_max} is below cluster_min, {cluster_min}"),
            });
        }
        let cluster_radius = params.f64("cluster_radius_m")?;
        let keep_parent = params.bool("cluster_keep_parent")?;
        let clusters = cluster_max > 0 && cluster_radius > 0.0;
        let density = inputs
            .get("density")
            .map(|_| inputs.mask("density"))
            .transpose()?;
        let exclude = inputs
            .get("exclude")
            .map(|_| inputs.mask("exclude"))
            .transpose()?;
        let avoid = inputs
            .get("avoid")
            .map(|_| inputs.points("avoid"))
            .transpose()?;

        // The lattice cells whose candidates can matter: those within the reach of the region.
        let cell = spacing / std::f64::consts::SQRT_2;
        let reach = f64::from(Self::reach_m(params));
        let (min, max) = bounds(ctx.region, ctx.resolution_m);
        let first = |v: f64| ((v - reach) / cell).floor() as i64;
        let last = |v: f64| ((v + reach) / cell).floor() as i64;
        let (cx0, cz0) = (first(min[0]), first(min[1]));
        let (w, h) = (
            (last(max[0]) - cx0 + 1) as usize,
            (last(max[1]) - cz0 + 1) as usize,
        );
        if w as u64 * h as u64 > MAX_SCATTER_CELLS {
            return Err(ProcError::Param {
                name: "spacing_m".into(),
                reason: format!(
                    "{} lattice cells in one piece is over the limit of {MAX_SCATTER_CELLS}; use a larger spacing or smaller tiles",
                    w as u64 * h as u64
                ),
            });
        }

        let hash = ctx.hash_rng();
        let stream = |name: &str| StreamId::from_name(name);
        let (s_x, s_z, s_priority, s_density) = (
            stream("scatter.x"),
            stream("scatter.z"),
            stream("scatter.priority"),
            stream("scatter.density"),
        );
        let unit = |cx: i64, cz: i64, purpose: StreamId| -> f64 {
            (hash.u64(cx as u64, cz as u64, purpose) >> 11) as f64 / (1u64 << 53) as f64
        };
        // Points to stay away from, bucketed by lattice cell.
        let mut avoided: BTreeMap<(i64, i64), Vec<[f64; 2]>> = BTreeMap::new();
        if let Some(avoid) = avoid.filter(|_| avoid_radius > 0.0) {
            let bucket = avoid_radius.max(cell);
            for point in avoid.items() {
                let key = (
                    (point.x / bucket).floor() as i64,
                    (point.z / bucket).floor() as i64,
                );
                avoided.entry(key).or_default().push([point.x, point.z]);
            }
        }
        let near_avoided = |x: f64, z: f64| -> bool {
            if avoided.is_empty() {
                return false;
            }
            let bucket = avoid_radius.max(cell);
            let (bx, bz) = ((x / bucket).floor() as i64, (z / bucket).floor() as i64);
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if let Some(points) = avoided.get(&(bx + dx, bz + dz))
                        && points
                            .iter()
                            .any(|p| distance_sq(p[0], p[1], x, z) < avoid_radius * avoid_radius)
                    {
                        return true;
                    }
                }
            }
            false
        };

        // Candidates: position, priority and whether they start alive. One outside the reach
        // of the region cannot change a point inside it, and its masks may not be there to
        // read, so it starts dead.
        #[derive(Clone, Copy)]
        struct Candidate {
            x: f64,
            z: f64,
            priority: u64,
        }
        let mut candidates = Vec::with_capacity(w * h);
        let mut alive = vec![false; w * h];
        for row in 0..h {
            for column in 0..w {
                let (cx, cz) = (cx0 + column as i64, cz0 + row as i64);
                let x = (cx as f64 + unit(cx, cz, s_x)) * cell;
                let z = (cz as f64 + unit(cx, cz, s_z)) * cell;
                candidates.push(Candidate {
                    x,
                    z,
                    priority: hash.u64(cx as u64, cz as u64, s_priority),
                });
                let in_reach = x >= min[0] - reach
                    && x < max[0] + reach
                    && z >= min[1] - reach
                    && z < max[1] + reach;
                if !in_reach {
                    continue;
                }
                let mut wanted = share;
                if let Some(density) = density {
                    wanted *= sample(density, ctx.resolution_m, x, z).clamp(0.0, 1.0);
                }
                let chosen = (unit(cx, cz, s_density) as f32) < wanted;
                let excluded = exclude
                    .is_some_and(|mask| sample(mask, ctx.resolution_m, x, z) >= exclude_level);
                alive[row * w + column] = chosen && !excluded && !near_avoided(x, z);
            }
        }

        // Rounds. Two candidates within the spacing are at most two cells apart on each axis.
        let mut kept = vec![false; w * h];
        let spacing_sq = spacing * spacing;
        let neighbours = |at: usize, visit: &mut dyn FnMut(usize) -> bool| {
            let (column, row) = ((at % w) as i64, (at / w) as i64);
            let here = candidates[at];
            for dz in -2..=2i64 {
                for dx in -2..=2i64 {
                    let (nc, nr) = (column + dx, row + dz);
                    if (dx == 0 && dz == 0) || nc < 0 || nr < 0 || nc >= w as i64 || nr >= h as i64
                    {
                        continue;
                    }
                    let other = nr as usize * w + nc as usize;
                    let there = candidates[other];
                    if distance_sq(there.x, there.z, here.x, here.z) < spacing_sq && !visit(other) {
                        return false;
                    }
                }
            }
            true
        };
        for _ in 0..rounds {
            // Who wins this round, judged against the state the round began with.
            let winners: Vec<usize> = (0..w * h)
                .filter(|&at| {
                    alive[at]
                        && neighbours(at, &mut |other| {
                            // Beaten by a live neighbour of higher priority (ties by index).
                            !(alive[other]
                                && (candidates[other].priority, other)
                                    > (candidates[at].priority, at))
                        })
                })
                .collect();
            if winners.is_empty() {
                break;
            }
            for &at in &winners {
                kept[at] = true;
                alive[at] = false;
            }
            for &at in &winners {
                neighbours(at, &mut |other| {
                    alive[other] = false;
                    true
                });
            }
        }

        let (s_yaw, s_scale, s_variant) = (
            stream("scatter.yaw"),
            stream("scatter.scale"),
            stream("scatter.variant"),
        );
        let (s_count, s_angle, s_radius) = (
            stream("scatter.cluster.count"),
            stream("scatter.cluster.angle"),
            stream("scatter.cluster.radius"),
        );
        // Child `index`'s own stream of a purpose.
        let child = |purpose: StreamId, index: u64| StreamId(purpose.0 ^ mix64(index));
        let inside = |x: f64, z: f64| x >= min[0] && x < max[0] && z >= min[1] && z < max[1];
        let mut points = Vec::new();
        for (at, candidate) in candidates.iter().enumerate() {
            if !kept[at] {
                continue;
            }
            let (cx, cz) = (cx0 + (at % w) as i64, cz0 + (at / w) as i64);
            let point = |index: u64, x: f64, z: f64| {
                let purpose = |p: StreamId| if index == 0 { p } else { child(p, index) };
                ScatterPoint {
                    id: OutputElementId::in_cell(ctx.node, cx, cz, index as u32),
                    x,
                    z,
                    yaw: (unit(cx, cz, purpose(s_yaw)) * std::f64::consts::TAU) as f32,
                    scale: scale_min
                        + (scale_max - scale_min) * unit(cx, cz, purpose(s_scale)) as f32,
                    variant: (hash.u64(cx as u64, cz as u64, purpose(s_variant)) % variants) as u32,
                }
            };
            if inside(candidate.x, candidate.z) && (keep_parent || !clusters) {
                points.push(point(0, candidate.x, candidate.z));
            }
            // Only a parent within the radius of the region can put a child in it, and only
            // those have every candidate they depend on in the window.
            let near = candidate.x >= min[0] - cluster_radius
                && candidate.x < max[0] + cluster_radius
                && candidate.z >= min[1] - cluster_radius
                && candidate.z < max[1] + cluster_radius;
            if !clusters || !near {
                continue;
            }
            let span = cluster_max - cluster_min + 1;
            let count = cluster_min + hash.u64(cx as u64, cz as u64, s_count) % span;
            for index in 1..=count {
                // Even over the disc: the radius goes as the square root of a uniform draw.
                let angle = unit(cx, cz, child(s_angle, index)) * std::f64::consts::TAU;
                let r = cluster_radius * unit(cx, cz, child(s_radius, index)).sqrt();
                let x = candidate.x + r * soft::cos64(angle);
                let z = candidate.z + r * soft::sin64(angle);
                if !inside(x, z) {
                    continue;
                }
                let excluded = exclude
                    .is_some_and(|mask| sample(mask, ctx.resolution_m, x, z) >= exclude_level);
                if excluded || near_avoided(x, z) {
                    continue;
                }
                points.push(point(index, x, z));
            }
        }
        Ok(points_output(PointSet::new(
            ctx.region,
            ctx.resolution_m,
            points,
        )?))
    }
}

/// `scatter.filter@1`: keeps the points a mask allows (a placement rule).
///
/// A point is kept where the mask, read at the point, is between `min` and `max`. With
/// `by_chance` it is then kept with a probability equal to the mask's value, decided by a
/// hash of the point's id, so the same points survive every run.
pub struct Filter;

impl ProcNode for Filter {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("scatter.filter", 1),
            category: "scatter".into(),
            inputs: vec![
                PinDesc::new("points", PinType::PointSet),
                PinDesc::new("mask", PinType::Mask),
            ],
            outputs: vec![PinDesc::new("points", PinType::PointSet)],
            params: vec![
                ParamDesc::new(
                    "min",
                    ParamValue::Float(0.5),
                    "Points where the mask is below this are dropped.",
                )
                .range(-1.0e9, 1.0e9),
                ParamDesc::new(
                    "max",
                    ParamValue::Float(1.0),
                    "Points where the mask is above this are dropped.",
                )
                .range(-1.0e9, 1.0e9),
                ParamDesc::new(
                    "by_chance",
                    ParamValue::Bool(false),
                    "Also keep each point only with a probability equal to the mask's value there.",
                ),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let points = inputs.points("points")?;
        let mask = inputs.mask("mask")?;
        let (min, max) = (params.f32("min")?, params.f32("max")?);
        let by_chance = params.bool("by_chance")?;
        let hash = ctx.hash_rng();
        let stream = StreamId::from_name("scatter.filter");
        let kept: Vec<ScatterPoint> = points
            .items()
            .iter()
            .filter(|point| {
                let value = sample(mask, ctx.resolution_m, point.x, point.z);
                let chance = !by_chance || hash.f32(point.id.0, 0, stream) < value;
                value >= min && value <= max && chance
            })
            .copied()
            .collect();
        Ok(points_output(PointSet::gather(
            ctx.region,
            ctx.resolution_m,
            [&PointSet::new(points.rect(), points.resolution_m(), kept)?],
        )?))
    }
}

/// `scatter.exclude@1`: drops the points within `radius_m` of any point of `other`: rocks
/// that keep clear of trees. The halo is `radius_m`.
pub struct Exclude;

impl ProcNode for Exclude {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("scatter.exclude", 1),
            category: "scatter".into(),
            inputs: vec![
                PinDesc::new("points", PinType::PointSet),
                PinDesc::new("other", PinType::PointSet),
            ],
            outputs: vec![PinDesc::new("points", PinType::PointSet)],
            params: vec![ParamDesc::new(
                "radius_m",
                ParamValue::Float(2.0),
                "Points this close to a point of the other set are dropped.",
            )
            .range(0.0, 10_000.0)
            .unit("m")],
        }
    }

    fn halo_m(&self, params: &Params) -> f32 {
        params.f32("radius_m").unwrap_or(0.0)
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let points = inputs.points("points")?;
        let other = inputs.points("other")?;
        let radius = params.f64("radius_m")?;
        let bucket = radius.max(1.0e-3);
        let mut buckets: BTreeMap<(i64, i64), Vec<[f64; 2]>> = BTreeMap::new();
        for point in other.items() {
            let key = (
                (point.x / bucket).floor() as i64,
                (point.z / bucket).floor() as i64,
            );
            buckets.entry(key).or_default().push([point.x, point.z]);
        }
        let (min, max) = bounds(ctx.region, ctx.resolution_m);
        let kept: Vec<ScatterPoint> = points
            .items()
            .iter()
            .filter(|point| {
                point.x >= min[0] && point.x < max[0] && point.z >= min[1] && point.z < max[1]
            })
            .filter(|point| {
                let (bx, bz) = (
                    (point.x / bucket).floor() as i64,
                    (point.z / bucket).floor() as i64,
                );
                !(-1..=1).any(|dz| {
                    (-1..=1).any(|dx| {
                        buckets.get(&(bx + dx, bz + dz)).is_some_and(|near| {
                            near.iter().any(|p| {
                                distance_sq(p[0], p[1], point.x, point.z) < radius * radius
                            })
                        })
                    })
                })
            })
            .copied()
            .collect();
        Ok(points_output(PointSet::new(
            ctx.region,
            ctx.resolution_m,
            kept,
        )?))
    }
}

/// `scatter.merge@1`: the points of `a` and of `b` as one set. A point in both (the same id)
/// is taken once.
pub struct Merge;

impl ProcNode for Merge {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("scatter.merge", 1),
            category: "scatter".into(),
            inputs: vec![
                PinDesc::new("a", PinType::PointSet),
                PinDesc::new("b", PinType::PointSet),
            ],
            outputs: vec![PinDesc::new("points", PinType::PointSet)],
            params: vec![],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        _params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let (a, b) = (inputs.points("a")?, inputs.points("b")?);
        Ok(points_output(PointSet::gather(
            ctx.region,
            ctx.resolution_m,
            [a, b],
        )?))
    }
}

/// `scatter.place@1`: points become placements: a template name, a position on the ground,
/// a rotation and a scale.
///
/// `templates` names what to place; a point's variant picks one (variant modulo the number of
/// names). The height is the optional `height` field, read between its four nearest samples,
/// minus `sink_m`; with no height connected it is `−sink_m`. A placement's id derives from its
/// point's id and this node's.
///
/// `align_to_normal` (PROC-18) leans a placement's up axis toward the ground's normal: 0 is
/// upright, 1 the normal of the surface its height is read from (the slope of the same four
/// samples), between them the normalised blend of the two. With no height it is upright.
pub struct Place;

impl ProcNode for Place {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("scatter.place", 1),
            category: "scatter".into(),
            inputs: vec![
                PinDesc::new("points", PinType::PointSet),
                PinDesc::optional("height", PinType::Heightfield),
            ],
            outputs: vec![PinDesc::new("placements", PinType::Placements)],
            params: vec![
                ParamDesc::new(
                    "templates",
                    ParamValue::List(vec![ParamValue::Text("default".into())]),
                    "Names of what to place; a point's variant picks one.",
                ),
                ParamDesc::new(
                    "sink_m",
                    ParamValue::Float(0.0),
                    "How far below the ground each placement sits, to bury its base.",
                )
                .range(-1000.0, 1000.0)
                .unit("m"),
                ParamDesc::new(
                    "align_to_normal",
                    ParamValue::Float(0.0),
                    "0 stands upright, 1 along the ground's normal, between them part of the way.",
                )
                .range(0.0, 1.0),
            ],
        }
    }

    fn halo_samples(&self, _params: &Params) -> u32 {
        // The height between samples reads the next sample along each axis.
        1
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let points = inputs.points("points")?;
        let height = inputs
            .get("height")
            .map(|_| inputs.heightfield("height"))
            .transpose()?;
        let sink = params.f64("sink_m")?;
        let align = params.f64("align_to_normal")?.clamp(0.0, 1.0);
        let mut templates = Vec::new();
        for value in params.list("templates")? {
            match value {
                ParamValue::Text(name) if !name.is_empty() => templates.push(name.as_str()),
                other => {
                    return Err(ProcError::Param {
                        name: "templates".into(),
                        reason: format!("{other:?} is not a template name"),
                    })
                }
            }
        }
        if templates.is_empty() {
            return Err(ProcError::Param {
                name: "templates".into(),
                reason: "needs at least one template name".into(),
            });
        }
        let res = f64::from(ctx.resolution_m);
        let (min, max) = bounds(ctx.region, ctx.resolution_m);
        let mut placements = Vec::new();
        for point in points.items() {
            if !(point.x >= min[0] && point.x < max[0] && point.z >= min[1] && point.z < max[1]) {
                continue;
            }
            let (ground, up) = match height {
                Some(field) => {
                    let (gx, gz) = (point.x / res, point.z / res);
                    let (x0, z0) = (gx.floor() as i64, gz.floor() as i64);
                    let (fx, fz) = ((gx - x0 as f64) as f32, (gz - z0 as f64) as f32);
                    let (h00, h10) = (field.at(x0, z0), field.at(x0 + 1, z0));
                    let (h01, h11) = (field.at(x0, z0 + 1), field.at(x0 + 1, z0 + 1));
                    let near = h00 * (1.0 - fx) + h10 * fx;
                    let far = h01 * (1.0 - fx) + h11 * fx;
                    let up = if align > 0.0 {
                        aligned_up(align, res, [h00, h10, h01, h11], fx, fz)
                    } else {
                        Placement::UPRIGHT
                    };
                    (f64::from(near * (1.0 - fz) + far * fz), up)
                }
                None => (0.0, Placement::UPRIGHT),
            };
            placements.push(Placement {
                id: point.id.derived(ctx.node),
                template: templates[point.variant as usize % templates.len()].to_string(),
                pos: [point.x, ground - sink, point.z],
                yaw: point.yaw,
                scale: point.scale,
                up,
            });
        }
        let set = PlacementSet::new(ctx.region, ctx.resolution_m, placements)?;
        Ok(NodeOutputs::new().with("placements", PinData::Placements(Arc::new(set))))
    }
}

/// The up axis `align` of the way from world Y to the normal of the bilinear surface over the
/// four samples `[h00, h10, h01, h11]` (`res` metres apart) at the fraction `(fx, fz)`: basic
/// operations and a square root only, so every machine gets the same bits.
fn aligned_up(align: f64, res: f64, h: [f32; 4], fx: f32, fz: f32) -> [f32; 3] {
    let [h00, h10, h01, h11] = h.map(f64::from);
    let (fx, fz) = (f64::from(fx), f64::from(fz));
    let slope_x = ((h10 - h00) * (1.0 - fz) + (h11 - h01) * fz) / res;
    let slope_z = ((h01 - h00) * (1.0 - fx) + (h11 - h10) * fx) / res;
    let normal_len = (slope_x * slope_x + 1.0 + slope_z * slope_z).sqrt();
    let normal = [
        -slope_x / normal_len,
        1.0 / normal_len,
        -slope_z / normal_len,
    ];
    let blend = [
        align * normal[0],
        (1.0 - align) + align * normal[1],
        align * normal[2],
    ];
    let len = (blend[0] * blend[0] + blend[1] * blend[1] + blend[2] * blend[2]).sqrt();
    if !(len > 0.0 && len.is_finite()) {
        return Placement::UPRIGHT;
    }
    blend.map(|v| (v / len) as f32)
}
