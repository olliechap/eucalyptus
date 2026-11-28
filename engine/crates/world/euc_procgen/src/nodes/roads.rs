//! Road and spline nodes that may run anywhere (PROC-09): designer-placed anchor points, and
//! splines drawn into a mask. Highway routing is a global, cook-only node in
//! `euc_procgen_nodes_offline` (`road.highway@3`).

use std::sync::Arc;

use crate::nodes::type_name;
use crate::{
    Field, GenContext, GridRect, NodeDesc, NodeInputs, NodeOutputs, OutputElementId, ParamDesc,
    ParamValue, Params, PinData, PinDesc, PinType, PointSet, ProcError, ProcNode, ScatterPoint,
};

/// `points.anchors@1`: points a designer places by hand, as a list of `[x, z]` pairs in world
/// metres. Each piece holds the anchors inside it. An anchor's id comes from its place in the
/// list, so moving one keeps its id (and the ids of the highways that join it).
pub struct Anchors;

fn anchor_list(params: &Params) -> Result<Vec<[f64; 2]>, ProcError> {
    let bad = |reason: String| ProcError::Param {
        name: "points".into(),
        reason,
    };
    params
        .list("points")?
        .iter()
        .enumerate()
        .map(|(index, entry)| match entry {
            ParamValue::List(pair) if pair.len() == 2 => {
                match (pair[0].as_f64(), pair[1].as_f64()) {
                    (Some(x), Some(z)) if x.is_finite() && z.is_finite() => Ok([x, z]),
                    _ => Err(bad(format!("entry {index} is not two numbers"))),
                }
            }
            _ => Err(bad(format!("entry {index} is not an [x, z] pair"))),
        })
        .collect()
}

impl ProcNode for Anchors {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("points.anchors", 1),
            category: "roads".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("points", PinType::PointSet)],
            params: vec![ParamDesc::new(
                "points",
                ParamValue::List(Vec::new()),
                "Anchor points as [x, z] pairs in world metres",
            )],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let (x1, z1) = ctx.region.end();
        let near = GridRect::world(ctx.region.x, ctx.region.z, ctx.resolution_m);
        let far = GridRect::world(x1, z1, ctx.resolution_m);
        let points = anchor_list(params)?
            .into_iter()
            .enumerate()
            .filter(|(_, [x, z])| *x >= near[0] && *x < far[0] && *z >= near[1] && *z < far[1])
            .map(|(index, [x, z])| ScatterPoint {
                id: OutputElementId::in_cell(ctx.node, 0, 0, index as u32),
                x,
                z,
                yaw: 0.0,
                scale: 1.0,
                variant: 0,
            })
            .collect();
        let set = PointSet::new(ctx.region, ctx.resolution_m, points)?;
        Ok(NodeOutputs::new().with("points", PinData::PointSet(Arc::new(set))))
    }
}

/// `mask.splines@1`: 1 under the splines (their width, plus `widen_m` each side), falling to 0
/// over `falloff_m` with a smoothstep. `tag` keeps only splines with that tag; empty keeps
/// all. The centre line is the polyline through the control points, with the width running
/// linearly between them.
pub struct SplineMask;

/// Edge of the square bins segments are sorted into, in samples. Bins only skip work: every
/// sample still sees every segment that can reach it.
const BIN: i64 = 16;

struct Segment {
    a: [f64; 2],
    b: [f64; 2],
    /// Half widths at `a` and `b`, widened.
    half_a: f64,
    half_b: f64,
}

impl Segment {
    /// The mask value the segment gives at `p`.
    fn value(&self, p: [f64; 2], falloff: f64) -> f64 {
        let (dx, dz) = (self.b[0] - self.a[0], self.b[1] - self.a[1]);
        let len2 = dx * dx + dz * dz;
        let t = if len2 > 0.0 {
            (((p[0] - self.a[0]) * dx + (p[1] - self.a[1]) * dz) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (cx, cz) = (self.a[0] + dx * t, self.a[1] + dz * t);
        let d = ((p[0] - cx) * (p[0] - cx) + (p[1] - cz) * (p[1] - cz)).sqrt();
        let half = self.half_a + (self.half_b - self.half_a) * t;
        if d <= half {
            1.0
        } else if falloff > 0.0 && d < half + falloff {
            let s = (d - half) / falloff;
            1.0 - s * s * (3.0 - 2.0 * s)
        } else {
            0.0
        }
    }
}

impl ProcNode for SplineMask {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("mask.splines", 1),
            category: "roads".into(),
            inputs: vec![PinDesc::new("splines", PinType::SplineSet)],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![
                ParamDesc::new(
                    "widen_m",
                    ParamValue::Float(0.0),
                    "Metres added to each side of the splines' width",
                )
                .range(0.0, 256.0)
                .unit("m"),
                ParamDesc::new(
                    "falloff_m",
                    ParamValue::Float(0.0),
                    "Metres over which the mask falls from 1 to 0 beside the splines",
                )
                .range(0.0, 1024.0)
                .unit("m"),
                ParamDesc::new(
                    "tag",
                    ParamValue::Text(String::new()),
                    "Only splines with this tag; empty for all",
                ),
            ],
        }
    }

    fn halo_m(&self, params: &Params) -> f32 {
        let widen = params.f32("widen_m").unwrap_or(0.0).max(0.0);
        let falloff = params.f32("falloff_m").unwrap_or(0.0).max(0.0);
        widen + falloff
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let splines = inputs.splines("splines")?;
        let widen = params.f64("widen_m")?.max(0.0);
        let falloff = params.f64("falloff_m")?.max(0.0);
        let tag = params.text("tag")?;
        let res = f64::from(ctx.resolution_m);
        let rect = ctx.region;

        let segments: Vec<Segment> = splines
            .splines()
            .iter()
            .filter(|spline| tag.is_empty() || spline.tag == tag)
            .flat_map(|spline| {
                spline.points.windows(2).map(move |pair| Segment {
                    a: [pair[0].pos[0], pair[0].pos[2]],
                    b: [pair[1].pos[0], pair[1].pos[2]],
                    half_a: f64::from(pair[0].width_m) * 0.5 + widen,
                    half_b: f64::from(pair[1].width_m) * 0.5 + widen,
                })
            })
            .collect();

        // Bins over the piece, each listing the segments whose reach overlaps it.
        let across = (i64::from(rect.w) + BIN - 1) / BIN;
        let down = (i64::from(rect.h) + BIN - 1) / BIN;
        let mut bins: Vec<Vec<u32>> = vec![Vec::new(); (across * down).max(0) as usize];
        for (index, segment) in segments.iter().enumerate() {
            let reach = segment.half_a.max(segment.half_b) + falloff;
            let lo = |a: f64, b: f64| ((a.min(b) - reach) / res).floor();
            let hi = |a: f64, b: f64| ((a.max(b) + reach) / res).ceil();
            let to_bin = |v: f64, origin: i64, count: i64| -> i64 {
                let v = v.clamp(-1e15, 1e15) as i64;
                (v - origin).div_euclid(BIN).clamp(-1, count)
            };
            let bx0 = to_bin(lo(segment.a[0], segment.b[0]), rect.x, across).max(0);
            let bx1 = to_bin(hi(segment.a[0], segment.b[0]), rect.x, across).min(across - 1);
            let bz0 = to_bin(lo(segment.a[1], segment.b[1]), rect.z, down).max(0);
            let bz1 = to_bin(hi(segment.a[1], segment.b[1]), rect.z, down).min(down - 1);
            for bz in bz0..=bz1 {
                for bx in bx0..=bx1 {
                    bins[(bz * across + bx) as usize].push(index as u32);
                }
            }
        }

        let field = Field::from_fn(rect, |x, z| {
            let bin = ((z - rect.z) / BIN) * across + (x - rect.x) / BIN;
            let p = [x as f64 * res, z as f64 * res];
            let mut value = 0.0f64;
            for &index in &bins[bin as usize] {
                value = value.max(segments[index as usize].value(p, falloff));
                if value >= 1.0 {
                    break;
                }
            }
            value as f32
        });
        Ok(NodeOutputs::new().with("mask", PinData::Mask(Arc::new(field))))
    }
}
