//! Rivers on the GPU (ENV-08): their part of `env.water`.
//!
//! A river is shaded as a lake is ([`crate::water_gpu`]); this file is its surface alone: the
//! strip over its sections, the parabola of the current across it, the ripples the current
//! carries, its white water (ENV-40), the edge where a fallen river is dry, and the mouth, where it
//! turns into the water it runs into. `river.rs` has the numbers it takes and says why they are what they are.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::Arc;

use euc_env_water::{
    PlacedRock, RiverSection, RiverSurface, WaterBodyId, WaterBodyKind, ROCK_SLACK,
};
use euc_renderer::{PrepareContext, RenderError, View, ViewId};
use euc_rhi::{
    Buffer, BufferUsage, Device, PipelineHandle, VertexAttribute, VertexBufferLayout, VertexFormat,
    VertexStepMode,
};

use euc_math::WorldPos;

use crate::river::{
    join, river_uniform, About, Lakes, Meetings, Mouth, Placed, RiverShape, Sea, MAX_ROCKS,
    RIVER_UNIFORM_BYTES, VERTEX_FLOATS,
};
use crate::sea_mask::Basin;
use crate::settings::WaterQuality;
use crate::water::{
    seen_box, view_head, Foot, Overlaps, WaterLook, MAX_BODIES, MAX_FALLS, RIPPLES,
};
use crate::water_gpu::{
    filled_buffer, surface_wgsl, view_buffer, SurfaceMesh, SurfacePart, WaterShared,
    WATER_FALLS_WGSL, WATER_PASS, WATER_SIN_COS_WGSL,
};

/// The uniform, the current and the ripples it carries.
const RIVER_WGSL: &str = r#"
struct RiverBody {
    // The river's own origin, from the scene origin; the sky's share of what it mirrors.
    place: vec4<f32>,
    // Its origin from the anchor the ripples' phases are at; how steep each ripple is; how far the
    // river stands over its authored surface.
    ripple: vec4<f32>,
    // Absorption per metre, the surface's roughness; scattering per metre.
    absorption: vec4<f32>,
    scattering: vec4<f32>,
    // The same of the water it runs into, and that water's share of the sky.
    into_absorption: vec4<f32>,
    into_scattering: vec4<f32>,
    // How much of a mouth its end is, how far from the end it comes into that water, how wide it
    // is there, and how steep that water's own ripples are.
    mouth: vec4<f32>,
    // That water's current; how steep the river's ripples are in it; how far from its end that water
    // lies over the river, which is that water altogether from there on.
    into_flow: vec4<f32>,
    // The two copies of the ripples: weight, seconds carried, and where each was put back to.
    copies: array<vec4<f32>, 2>,
    // How much of its white water it shows; the first of its rocks and the one past the last.
    white: vec4<f32>,
    // The ripples of each copy, then the other water's, as a lake's.
    waves: array<vec4<f32>, 48>,
};
struct StillView {
    // The sky the water mirrors (`SKY_FROM_*`), the bits of the scene origin's height, the falls.
    counts: vec4<u32>,
    // The anchor on the foam's pattern, and seconds on its clock.
    foam: vec4<f32>,
    // Each fall's place from the anchor, radius and strength; then the body it is in.
    falls: array<vec4<f32>, 32>,
    // Each rock's place from the anchor, its radius, and the way its slack lies as an angle from x to z.
    rocks: array<vec4<f32>, 64>,
    bodies: array<RiverBody, 64>,
};
@group(1) @binding(0) var<uniform> still: StillView;

struct RiverRipples {
    // How far the normal leans along world x and z.
    slope: vec2<f32>,
    // The mean square slope of the ripples too short for the samples.
    lost: f32,
};

// Sixteen ripples of steepness 1 from `first` on, as `still_ripples` sums a lake's.
fn river_waves(body: u32, first: u32, q: vec2<f32>, sa: vec2<f32>, sb: vec2<f32>) -> RiverRipples {
    var out: RiverRipples;
    let least = 0.1 * max(length(sa), length(sb));
    for (var i = first; i < first + 16u; i = i + 1u) {
        let w = still.bodies[body].waves[i];
        let step = max(max(abs(dot(w.xy, sa)), abs(dot(w.xy, sb))), w.w * least);
        let keep = clamp(3.14159265 / max(step, 1e-6) - 1.0, 0.0, 1.0);
        let s = water_sin_cos(w.z + w.x * q.x + w.y * q.y).x;
        out.slope = out.slope + (keep * s / w.w) * w.xy;
        out.lost = out.lost + 0.5 * (1.0 - keep * keep);
    }
    return out;
}

// What of a mouth the river is where `left` metres are left to its end, `across` it: how far its
// current has turned into the other water's, and how far its look has.
fn river_mouth(body: u32, left: f32, across: f32) -> vec2<f32> {
    let mouth = still.bodies[body].mouth;
    let along = clamp(1.0 - (left - still.bodies[body].into_flow.w) / (2.0 * mouth.z), 0.0, 1.0);
    let turned = mouth.x * along * along * (3.0 - 2.0 * along);
    // Past the shore the other water is at the banks already, and the current runs out into it.
    let shore = clamp((mouth.y + mouth.z - left) / mouth.z, 0.0, 1.0);
    let inside = mouth.x * shore * shore * (3.0 - 2.0 * shore) * across * across;
    return vec2<f32>(turned, 1.0 - (1.0 - turned) * (1.0 - inside));
}

// The current `across` the river where it is `centre` on the centre line.
fn river_flow(body: u32, centre: vec2<f32>, across: f32, turned: f32) -> vec2<f32> {
    return mix(centre * max(1.0 - across * across, 0.0), still.bodies[body].into_flow.xy, turned);
}

// The ripples at `q` metres from the anchor, carried by `flow`, where the neighbouring samples are
// `sa` and `sb` away; `fall` is how steep the river is, and `look` how far it looks as the water
// it runs into.
fn river_ripples(body: u32, q: vec2<f32>, flow: vec2<f32>, fall: f32, look: f32, sa: vec2<f32>, sb: vec2<f32>) -> RiverRipples {
    var out: RiverRipples;
    let own = still.bodies[body].ripple.z * min(1.0 + 4.0 * fall, 3.0);
    let there = still.bodies[body].into_flow.z;
    let steep = sqrt(mix(own * own, there * there, look));
    if (steep > 0.0) {
        for (var i = 0u; i < 2u; i = i + 1u) {
            let copy = still.bodies[body].copies[i];
            let r = river_waves(body, 16u * i, q - flow * copy.y + copy.zw, sa, sb);
            out.slope = out.slope + (steep * copy.x) * r.slope;
            out.lost = out.lost + (steep * steep * copy.x * copy.x) * r.lost;
        }
    }
    let theirs = still.bodies[body].mouth.w * sqrt(look);
    if (theirs > 0.0) {
        let r = river_waves(body, 32u, q, sa, sb);
        out.slope = out.slope + theirs * r.slope;
        out.lost = out.lost + theirs * theirs * r.lost;
    }
    return out;
}

// The share of the surface that is white where the water runs at `speed` over `depth` metres and
// falls by `fall` a metre: it breaks as its Froude number comes to 1, and where it is steep.
fn river_foam_amount(speed: f32, depth: f32, fall: f32) -> f32 {
    let froude = speed / sqrt(9.81 * max(depth, 1e-3));
    let steep = smoothstep(0.2, 0.6, fall) * smoothstep(0.5, 1.5, speed);
    return 1.0 - (1.0 - smoothstep(0.7, 1.3, froude)) * (1.0 - steep);
}

// The share that is white for the river's rocks, where it runs at `speed`: before each, at its
// shoulders and down its slack.
fn river_rock_foam(body: u32, q: vec2<f32>, speed: f32) -> f32 {
    let list = still.bodies[body].white.yz;
    var most = 0.0;
    for (var i = u32(list.x); i < min(u32(list.y), 64u); i = i + 1u) {
        let rock = still.rocks[i];
        let off = (q - rock.xy) / rock.z;
        if (dot(off, off) >= 37.0) {
            continue;
        }
        let turn = water_sin_cos(rock.w);
        let along = dot(off, turn.yx);
        let across = off.x * turn.x - off.y * turn.y;
        let r = length(off);
        let collar = (1.0 - smoothstep(1.0, 1.4, r)) * (1.0 - smoothstep(-0.3, 0.3, along / max(r, 1e-3)));
        let side = max(1.0 - across * across, 0.0);
        let left = max(1.0 - along / 6.0, 0.0);
        most = max(most, max(collar, smoothstep(0.0, 1.0, along) * left * left * side * side));
    }
    return most * smoothstep(0.4, 1.6, speed);
}

// How much of a pixel `wide` metres wide is foam where a share `amount` of the water about it is:
// the pattern goes with the current, as the ripples do.
fn river_foam(body: u32, q: vec2<f32>, flow: vec2<f32>, amount: f32, wide: f32) -> f32 {
    var out = 0.0;
    for (var i = 0u; i < 2u; i = i + 1u) {
        let copy = still.bodies[body].copies[i];
        out = out + copy.x * copy.x * water_foam(q - flow * copy.y + copy.zw + still.foam.xy, amount, wide);
    }
    return out;
}
"#;

const RIVER_DRAW_WGSL: &str = r#"
struct RiverVertex {
    @builtin(position) clip: vec4<f32>,
    // From the scene origin; how far across, from bank to bank -1 to 1.
    @location(0) at: vec4<f32>,
    // The centre line's current, and the surface's fall, along world x and z.
    @location(1) runs: vec4<f32>,
    // On the ground from the ripples' anchor; the depth on the centre line; the way to the end.
    @location(2) rest: vec4<f32>,
    @location(3) cur_clip: vec4<f32>,
    @location(4) prev_clip: vec4<f32>,
    @location(5) @interpolate(flat) body: u32,
};

@vertex
fn vs_river(@location(0) at: vec4<f32>, @location(1) runs: vec4<f32>, @location(2) rest: vec2<f32>, @builtin(instance_index) body: u32) -> RiverVertex {
    let world = vec4<f32>(still.bodies[body].place.xyz + at.xyz, 1.0);
    var out: RiverVertex;
    out.clip = u_view.view_proj * world;
    out.at = vec4<f32>(world.xyz, at.w);
    out.runs = runs;
    out.rest = vec4<f32>(at.xz + still.bodies[body].ripple.xy, rest);
    out.cur_clip = out.clip;
    out.prev_clip = u_view.prev_view_proj * world;
    out.body = body;
    return out;
}

@fragment
fn fs_river(in: RiverVertex, @builtin(front_facing) front: bool) -> WaterOut {
    let body = in.body;
    let q = in.rest.xy;
    let sa = dpdx(q);
    let sb = dpdy(q);
    let across = in.at.w;
    // Fallen, the river has left the banks: dry where a query says so.
    let rise = still.bodies[body].ripple.w;
    if (rise < 0.0 && in.rest.z * (1.0 - across * across) + rise <= 0.0) {
        discard;
    }
    let mouth = river_mouth(body, in.rest.w, across);
    let flow = river_flow(body, in.runs.xy, across, mouth.x);
    let r = river_ripples(body, q, flow, length(in.runs.zw), mouth.y, sa, sb);
    let absorption = mix(still.bodies[body].absorption, still.bodies[body].into_absorption, mouth.y);
    let into = still.bodies[body].into_scattering;
    medium.absorption = absorption.rgb;
    medium.roughness = absorption.w;
    medium.scattering = mix(still.bodies[body].scattering.rgb, into.rgb, mouth.y);
    medium.underside = still.bodies[body].scattering.w;
    medium.shore_m = 0.02;
    medium.sky_share = mix(still.bodies[body].place.w, into.w, mouth.y);
    medium.sky_from = still.counts.x;
    // Level where it is that water, so that what the two mirror meets.
    let fall = in.runs.zw * (1.0 - mouth.y);
    let white = still.bodies[body].white.x;
    if (white > 0.0) {
        // The current and the depth fall off alike toward the banks, so a bank is no whiter. A
        // risen river is deeper.
        let profile = max(1.0 - across * across, 0.0);
        let depth = max(in.rest.z + rise, 0.0) * profile;
        let speed = length(in.runs.xy) * profile;
        var quick = river_foam_amount(speed, depth, length(in.runs.zw));
        let rocks = river_rock_foam(body, q, speed);
        if (rocks > 0.0) {
            quick = 1.0 - (1.0 - quick) * (1.0 - rocks);
        }
        let foot = water_foot(body, q).x;
        let amount = white * (1.0 - (1.0 - quick * (1.0 - mouth.y)) * (1.0 - foot));
        if (amount > 0.0) {
            medium.foam = river_foam(body, q, flow, amount, max(length(sa), length(sb)));
        }
    }
    let up = normalize(vec3<f32>(r.slope.x - fall.x, 1.0, r.slope.y - fall.y));
    return water_shade(in.at.xyz, up, r.lost, front, in.clip, in.cur_clip, in.prev_clip);
}
"#;

struct RiverMesh {
    /// What it was made from.
    sections: Arc<[RiverSection]>,
    shape: RiverShape,
    points: Buffer,
    indices: Buffer,
}

impl RiverMesh {
    fn new(device: &Device, sections: Arc<[RiverSection]>) -> Result<Self, RenderError> {
        let shape = RiverShape::new(&sections);
        let lanes = shape.vertices.iter().flatten();
        let points = lanes.flat_map(|v| v.to_le_bytes()).collect();
        let indices = shape.plan.indices.iter();
        let indices = indices.flat_map(|i| i.to_le_bytes()).collect();
        Ok(Self {
            points: filled_buffer(device, "env.river_points", points, BufferUsage::VERTEX)?,
            indices: filled_buffer(device, "env.river_indices", indices, BufferUsage::INDEX)?,
            sections,
            shape,
        })
    }

    fn destroy(self, device: &Device) {
        device.destroy_buffer(self.points);
        device.destroy_buffer(self.indices);
    }
}

/// A river to draw this frame.
struct Drawn {
    id: WaterBodyId,
    rise_m: f64,
    drop_m: f64,
    look: WaterLook,
    mouth: Option<Mouth>,
    foot: Option<Foot>,
    rocks: Arc<[PlacedRock]>,
    priority: i16,
}

/// The feature's rivers: a mesh a river, and a uniform a view.
#[derive(Default)]
pub(crate) struct Rivers {
    pipeline: Option<(WaterQuality, PipelineHandle)>,
    meshes: HashMap<WaterBodyId, RiverMesh>,
    meetings: Meetings,
    views: HashMap<ViewId, Buffer>,
    frame: Vec<Drawn>,
    time_s: f64,
}

impl Rivers {
    /// To be called with the lakes whose mesh has changed or gone.
    pub fn forget_meetings(&mut self, lakes: &[WaterBodyId]) {
        for id in lakes {
            self.meetings.forget(*id);
        }
    }

    /// Takes the frame's rivers, with the lakes that are drawn, and the sea's level and look: makes
    /// the meshes of new rivers and frees those of rivers that are not in the world any more. A
    /// hidden or dry one may come back, and keeps its own. Returns the heights to draw the lakes
    /// at, or `None` when there is no river to change them.
    #[allow(clippy::too_many_arguments)]
    pub fn set(
        &mut self,
        device: &Device,
        mut rivers: Vec<(RiverSurface, WaterLook)>,
        in_world: &HashMap<WaterBodyId, WaterBodyKind>,
        lakes: Lakes<'_>,
        overlaps: &mut Overlaps,
        sea: Option<Sea>,
        time_s: f64,
    ) -> Result<Option<&[f64]>, RenderError> {
        rivers.retain(|(_, look)| look.visible);
        let changed = rivers.iter().filter_map(|(r, _)| {
            let mesh = self.meshes.get(&r.id)?;
            let same = Arc::ptr_eq(&r.sections, &mesh.sections) || r.sections == mesh.sections;
            (!same).then_some(r.id)
        });
        let flows = |id: &WaterBodyId| in_world.get(id) == Some(&WaterBodyKind::River);
        let left = self.meshes.keys().filter(|id| !flows(id));
        let gone: Vec<WaterBodyId> = changed.chain(left.copied()).collect();
        for id in gone {
            self.meetings.forget(id);
            if let Some(mesh) = self.meshes.remove(&id) {
                mesh.destroy(device);
            }
        }
        self.time_s = time_s;
        self.frame.clear();
        if rivers.is_empty() {
            for (_, buffer) in self.views.drain() {
                device.destroy_buffer(buffer);
            }
            return Ok(None);
        }
        for (river, _) in &rivers {
            if let Entry::Vacant(place) = self.meshes.entry(river.id) {
                place.insert(RiverMesh::new(device, river.sections.clone())?);
            }
        }
        let placed: Vec<_> = rivers
            .iter()
            .map(|(r, look)| Placed {
                id: r.id,
                priority: r.priority,
                rise_m: r.rise_m,
                look: *look,
                shape: &self.meshes[&r.id].shape,
            })
            .collect();
        let about = About {
            lakes,
            rivers: &placed,
            sea,
        };
        self.meetings.settle(&about, overlaps);
        let meetings = &self.meetings;
        self.frame = (0..placed.len())
            .map(|i| Drawn {
                id: placed[i].id,
                rise_m: placed[i].rise_m,
                drop_m: meetings.drop_m(i),
                look: placed[i].look,
                mouth: meetings.mouth(i, &about),
                foot: meetings.fall(i, &about),
                rocks: rivers[i].0.rocks.clone(),
                priority: placed[i].priority,
            })
            .collect();
        Ok(Some(meetings.levels()))
    }

    pub fn is_empty(&self) -> bool {
        self.frame.is_empty()
    }

    pub fn make(
        &mut self,
        ctx: &PrepareContext<'_>,
        water: &WaterShared,
        quality: WaterQuality,
    ) -> Result<(), RenderError> {
        const _: () = assert!(
            RIPPLES == 16 && MAX_BODIES == 64 && MAX_FALLS == 16 && MAX_ROCKS == 64,
            "StillView"
        );
        const _: () = assert!(VERTEX_FLOATS == 10, "vs_river");
        if self.pipeline.is_none_or(|(made, _)| made != quality) {
            let surface =
                format!("{WATER_SIN_COS_WGSL}{RIVER_WGSL}{WATER_FALLS_WGSL}{RIVER_DRAW_WGSL}");
            let source = surface_wgsl(&surface, quality, true);
            let attribute = |location, offset, format| VertexAttribute {
                location,
                offset,
                format,
            };
            let points = VertexBufferLayout {
                stride: 4 * VERTEX_FLOATS as u64,
                step: VertexStepMode::Vertex,
                attributes: vec![
                    attribute(0, 0, VertexFormat::Float32x4),
                    attribute(1, 16, VertexFormat::Float32x4),
                    attribute(2, 32, VertexFormat::Float32x2),
                ],
            };
            let stages = ["vs_river", "fs_river"];
            let pipeline = water.pipeline(ctx, WATER_PASS, &source, stages, vec![points])?;
            self.pipeline = Some((quality, pipeline));
        }
        Ok(())
    }

    /// Where the frame's rivers fall into other water: the nearest the eye first, and no more than a
    /// view draws. `drawn` says whether a view shows the water a fall is in.
    pub fn feet(&self, eye: WorldPos, drawn: impl Fn(Option<WaterBodyId>) -> bool) -> Vec<Foot> {
        let feet = self.frame.iter().filter_map(|d| d.foot);
        let mut feet: Vec<Foot> = feet.filter(|foot| drawn(foot.into)).collect();
        let far = |foot: &Foot| (foot.at[0] - eye.0.x).hypot(foot.at[1] - eye.0.z);
        feet.sort_by(|a, b| far(a).total_cmp(&far(b)));
        feet.truncate(MAX_FALLS);
        feet
    }

    fn drawn(&self) -> impl Iterator<Item = (&Drawn, &RiverMesh)> {
        (self.frame.iter()).filter_map(|d| Some((d, self.meshes.get(&d.id)?)))
    }

    /// The rivers that a query prefers to a sea of this priority and that stand lower anywhere than
    /// `highest_m`, but for those that run out into it (ENV-42).
    pub fn basins(&self, priority: i16, highest_m: f64) -> impl Iterator<Item = Basin> + '_ {
        self.drawn()
            .filter(move |(drawn, mesh)| {
                let runs_out = drawn.mouth.as_ref().is_some_and(Mouth::is_the_seas);
                drawn.priority > priority
                    && !runs_out
                    && mesh.shape.stands_m(drawn.rise_m - drawn.drop_m)[0] < highest_m
            })
            .map(|(drawn, mesh)| {
                let plan = &mesh.shape.plan;
                Basin {
                    low: plan.low,
                    high: plan.high,
                    origin: plan.origin,
                    points: mesh.points,
                    river_rise_m: Some(drawn.rise_m),
                    indices: mesh.indices,
                    count: plan.indices.len() as u32,
                }
            })
    }

    /// The rivers in `view` and how far from the eye each is, in no order.
    pub fn seen(&self, view: &View) -> Vec<(f64, WaterBodyId)> {
        let rivers = self.drawn();
        let seen = rivers.filter_map(|(drawn, mesh)| {
            let far = mesh.shape.seen_from(view, drawn.rise_m - drawn.drop_m)?;
            Some((far, drawn.id))
        });
        seen.collect()
    }

    /// The rocks in `view` in the rivers `seen`, by river: the nearest the eye, and no more than a
    /// view draws.
    fn rocks(&self, view: &View, seen: &[WaterBodyId]) -> Vec<(WaterBodyId, PlacedRock)> {
        let mut near = Vec::new();
        for (drawn, mesh) in self.drawn().filter(|(d, _)| seen.contains(&d.id)) {
            // As low and high as the river stands anywhere.
            let stands = mesh.shape.stands_m(drawn.rise_m - drawn.drop_m);
            for placed in drawn.rocks.iter() {
                let (rock, reach) = (placed.rock, ROCK_SLACK * f64::from(placed.rock.radius_m));
                let low = [rock.x - reach, stands[0], rock.z - reach];
                let high = [rock.x + reach, stands[1], rock.z + reach];
                if seen_box(view, low, high).is_some() {
                    let eye = view.position.0;
                    let far = (rock.x - eye.x).hypot(rock.z - eye.z);
                    near.push((far, drawn.id, *placed));
                }
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(MAX_ROCKS);
        near.sort_by_key(|(_, id, _)| *id);
        near.into_iter()
            .map(|(_, id, placed)| (id, placed))
            .collect()
    }

    /// What the pass draws for the rivers `seen`, at most 64, and the part of the picture they
    /// cover. `feet` are the view's.
    #[allow(clippy::too_many_arguments)]
    pub fn part(
        &mut self,
        device: &Device,
        view: &View,
        seen: &[WaterBodyId],
        sky: u32,
        feet: &[Foot],
        anchor: [f64; 2],
        origin: WorldPos,
    ) -> Option<(SurfacePart, Option<[u32; 4]>)> {
        let (_, pipeline) = self.pipeline.filter(|_| !seen.is_empty())?;
        let label = "env.river_view";
        let buffer = view_buffer(&mut self.views, device, view.id, label, RIVER_UNIFORM_BYTES)?;
        let order: Vec<WaterBodyId> = (self.drawn().map(|(d, _)| d.id))
            .filter(|id| seen.contains(id))
            .collect();
        let place = |id| order.iter().position(|o| *o == id);
        let mut lanes = view_head(sky, origin, anchor, self.time_s, feet, place);
        let rocks = self.rocks(view, seen);
        lanes.extend((0..MAX_ROCKS).map(|i| {
            rocks.get(i).map_or([0.0; 4], |(_, placed)| {
                let (rock, [dx, dz]) = (placed.rock, placed.downstream);
                let turn = dz.atan2(dx) as f32;
                let [x, z] = [rock.x - anchor[0], rock.z - anchor[1]].map(|v| v as f32);
                [x, z, rock.radius_m, turn]
            })
        }));
        let of = |id| {
            let first = rocks.partition_point(|(river, _)| *river < id);
            first..rocks.partition_point(|(river, _)| *river <= id)
        };
        let mut meshes = Vec::with_capacity(seen.len());
        let mut covers: Option<[u32; 4]> = None;
        for (drawn, mesh) in self.drawn().filter(|(d, _)| seen.contains(&d.id)) {
            let (shape, mouth) = (&mesh.shape, drawn.mouth.as_ref());
            let (rise, drop) = (drawn.rise_m, drawn.drop_m);
            lanes.extend(river_uniform(
                shape,
                [rise, drop],
                &drawn.look,
                mouth,
                self.time_s,
                anchor,
                origin,
                of(drawn.id),
            ));
            meshes.push(SurfaceMesh {
                points: Some(mesh.points),
                indices: mesh.indices,
                count: shape.plan.indices.len() as u32,
            });
            let part = shape.screen_part(view, rise - drop);
            covers = [covers, part].into_iter().flatten().reduce(join);
        }
        let bytes = lanes.iter().flatten();
        let bytes = bytes.flat_map(|v| v.to_bits().to_le_bytes()).collect();
        let part = SurfacePart {
            pipeline,
            uniform: (buffer, bytes),
            meshes,
        };
        Some((part, covers))
    }

    pub fn views(&self) -> impl Iterator<Item = &ViewId> {
        self.views.keys()
    }

    pub fn forget_view(&mut self, device: &Device, view: ViewId) {
        if let Some(buffer) = self.views.remove(&view) {
            device.destroy_buffer(buffer);
        }
    }

    pub fn destroy(&mut self, device: &Device) {
        for (_, mesh) in self.meshes.drain() {
            mesh.destroy(device);
        }
    }
}

#[cfg(test)]
mod tests {
    use euc_env_water::{RiverPoint, WaterBody, WaterShape, WaterWorld};
    use euc_math::{DVec3, Rng, StreamId};

    use super::*;
    use crate::river::{twin, Sea};
    use crate::water::{Shape, VIEW_HEAD_BYTES};
    use crate::water_gpu::{probe, WATER_FOAM_WGSL};

    /// The shader's share of white water is the twin's, and the pattern covers that share of the
    /// surface, by the millimetre and by the metre.
    #[test]
    fn foam_covers_its_share() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        const MAIN: &str = "
            @compute @workgroup_size(64)
            fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                if (id.x < arrayLength(&probe_in)) {
                    let a = probe_in[id.x];
                    var out = vec4<f32>(0.0);
                    if (a.w < 0.0) {
                        out.x = river_foam_amount(a.x, a.y, a.z);
                    } else {
                        out = vec4<f32>(water_foam(a.xy, a.z, a.w), water_foam(a.xy + vec2<f32>(64.0, -128.0), a.z, a.w), 0.0, 0.0);
                    }
                    probe_out[id.x] = out;
                }
            }";
        let source = format!("{WATER_SIN_COS_WGSL}{WATER_FOAM_WGSL}{RIVER_WGSL}{MAIN}");
        let uniform = vec![0u8; RIVER_UNIFORM_BYTES as usize];
        let ask = |points: &[[f32; 4]]| {
            let bytes = points.iter().flatten().flat_map(|v| v.to_le_bytes());
            probe(
                &device,
                &source,
                &uniform,
                None,
                &bytes.collect::<Vec<u8>>(),
            )
        };
        let mut rng = Rng::stream(40, StreamId::from_name("env40.foam"));
        let water: Vec<[f32; 4]> = (0..4_096)
            .map(|_| [5.0 * rng.f32(), 3.0 * rng.f32(), rng.f32(), -1.0])
            .collect();
        for ([speed, depth, fall, _], got) in water.iter().zip(ask(&water)) {
            let want = twin::foam_amount(*speed, *depth, *fall);
            assert!(
                (got[0] - want).abs() <= 1e-4,
                "{speed} {depth} {fall}: {got:?}"
            );
        }
        for wide in [0.001, 0.2, 1.0] {
            for amount in [0.0, 0.1, 0.3, 0.5, 0.7, 0.9, 1.0] {
                let points: Vec<_> = (0..16_384)
                    .map(|_| [64.0 * rng.f32(), 64.0 * rng.f32(), amount, wide])
                    .collect();
                let got = ask(&points);
                let cover = got.iter().map(|g| g[0]).sum::<f32>() / got.len() as f32;
                println!("{amount} of the water, {wide} m a pixel: {cover:.3} covered");
                assert!((cover - amount).abs() <= 0.06, "{cover} for {amount}");
                let round = got.iter().map(|g| (g[0] - g[1]).abs()).fold(0.0, f32::max);
                assert!(round <= 1e-2, "{round}");
            }
        }
        assert_eq!(device.take_validation_errors(), Vec::new());
    }

    /// The shader's white water about a rock is the twin's: most before it and at its shoulders, none
    /// past its slack.
    #[test]
    fn a_rocks_foam_is_the_twins() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        const MAIN: &str = "
            @compute @workgroup_size(64)
            fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                if (id.x < arrayLength(&probe_in)) {
                    let a = probe_in[id.x];
                    probe_out[id.x] = vec4<f32>(river_rock_foam(0u, a.xy, a.z), 0.0, 0.0, 0.0);
                }
            }";
        let rock = [12.0f32, -7.0, 1.5, 2.2];
        let mut uniform = vec![0u8; RIVER_UNIFORM_BYTES as usize];
        let mut put = |vec4: usize, lanes: [f32; 4]| {
            let bytes: Vec<u8> = lanes.iter().flat_map(|v| v.to_le_bytes()).collect();
            uniform[16 * vec4..16 * vec4 + 16].copy_from_slice(&bytes);
        };
        // The second of the view's rocks and the first body's only one.
        put(VIEW_HEAD_BYTES as usize / 16 + 1, rock);
        put(
            VIEW_HEAD_BYTES as usize / 16 + MAX_ROCKS + 10,
            [1.0, 1.0, 2.0, 0.0],
        );
        let mut rng = Rng::stream(41, StreamId::from_name("env41.foam"));
        let points: Vec<[f32; 4]> = (0..8_192)
            .map(|_| {
                let [x, z] = [0, 1].map(|k| rock[k] + 24.0 * rng.f32() - 12.0);
                [x, z, 2.5 * rng.f32(), 0.0]
            })
            .collect();
        let source = format!("{WATER_SIN_COS_WGSL}{WATER_FOAM_WGSL}{RIVER_WGSL}{MAIN}");
        let bytes: Vec<u8> = points
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let mut white = 0;
        for (p, got) in points
            .iter()
            .zip(probe(&device, &source, &uniform, None, &bytes))
        {
            let off = [p[0] - rock[0], p[1] - rock[1]];
            let want = twin::rock_foam(rock, off, p[2]);
            assert!((got[0] - want).abs() <= 1e-3, "{p:?}: {got:?} for {want}");
            assert!(off[0].hypot(off[1]) < 6.1 * rock[2] || got[0] == 0.0);
            white += u32::from(want > 0.3);
        }
        assert!(white > 50, "{white}");
        let ahead = |r: f32| [-r * rock[3].cos(), -r * rock[3].sin()].map(|v| v * rock[2]);
        assert_eq!(twin::rock_foam(rock, ahead(1.0), 1.6), 1.0);
        assert_eq!(twin::rock_foam(rock, ahead(1.4), 1.6), 0.0);
        assert_eq!(device.take_validation_errors(), Vec::new());
    }

    /// The current and the ripples of a river that runs into a sea, another river and nothing, by
    /// the shader and by the twin.
    #[test]
    fn the_shaders_river_is_the_twins() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        const MAIN: &str = "
            @compute @workgroup_size(64)
            fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                if (2u * id.x + 1u < arrayLength(&probe_in)) {
                    let a = probe_in[2u * id.x];
                    let b = probe_in[2u * id.x + 1u];
                    let mouth = river_mouth(1u, a.w, a.z);
                    let flow = river_flow(1u, b.xy, a.z, mouth.x);
                    let sa = vec2<f32>(b.w, 0.0);
                    let sb = vec2<f32>(0.0, b.w);
                    let r = river_ripples(1u, a.xy, flow, b.z, mouth.y, sa, sb);
                    probe_out[2u * id.x] = vec4<f32>(r.slope, r.lost, 0.0);
                    probe_out[2u * id.x + 1u] = vec4<f32>(flow, mouth);
                }
            }";
        let mut world = WaterWorld::new(60).unwrap();
        let point = |x: f64, y: f64| RiverPoint {
            pos: WorldPos(DVec3::new(x, y, 0.0)),
            width_m: 10.0,
            depth_m: 1.0,
            speed_mps: 1.5,
        };
        let points = vec![point(0.0, 2.0), point(60.0, 1.0), point(120.0, 0.0)];
        world
            .insert(WaterBodyId(1), WaterBody::new(WaterShape::River { points }))
            .unwrap();
        // One that crosses the end of the first.
        let points = [-40.0, 40.0].map(|z| RiverPoint {
            pos: WorldPos(DVec3::new(120.0, 0.0, z)),
            ..point(0.0, 0.0)
        });
        world
            .insert(
                WaterBodyId(2),
                WaterBody::new(WaterShape::River {
                    points: points.to_vec(),
                }),
            )
            .unwrap();
        let rivers: Vec<_> = world.river_surfaces(0, 0.0).collect();
        let shapes: Vec<_> = rivers
            .iter()
            .map(|r| RiverShape::new(&r.sections))
            .collect();
        let placed: Vec<_> = (rivers.iter().zip(&shapes))
            .map(|(r, shape)| Placed {
                id: r.id,
                priority: r.priority,
                rise_m: r.rise_m,
                look: WaterLook::river(),
                shape,
            })
            .collect();
        let pond = Shape::new(&[[110.0, -9.0], [130.0, -9.0], [130.0, 9.0], [110.0, 9.0]]).unwrap();
        let sea = Sea {
            priority: 0,
            level_m: 0.0,
            highest_m: 0.2,
            look: WaterLook::pool(),
        };
        let lakes = [(WaterBodyId(3), 1, 0.0)];
        let mouths = [
            ("a river", &lakes[..0], &placed[..], None),
            ("a lake", &lakes[..], &placed[..1], None),
            ("the sea", &lakes[..0], &placed[..1], Some(sea)),
            ("nothing", &lakes[..0], &placed[..1], None),
        ];

        let mut rng = Rng::stream(5, StreamId::from_name("env08.ripples"));
        let points: Vec<[[f32; 4]; 2]> = (0..8_000)
            .map(|_| {
                let mut within = |a: f32, b: f32| a + (b - a) * rng.f32();
                let q = [within(-400.0, 400.0), within(-400.0, 400.0)];
                let at = [within(-1.0, 1.0), within(0.0, 40.0)];
                let flow = [within(-3.0, 3.0), within(-3.0, 3.0)];
                let step = 10f32.powf(within(-4.0, 0.5));
                [
                    [q[0], q[1], at[0], at[1]],
                    [flow[0], flow[1], within(0.0, 0.7), step],
                ]
            })
            .collect();
        let bytes = |lanes: &mut dyn Iterator<Item = &[f32; 4]>| -> Vec<u8> {
            lanes.flatten().flat_map(|v| v.to_le_bytes()).collect()
        };
        for (name, stood, rivers, sea) in mouths {
            let lakes = Lakes {
                stood,
                levels: &[0.0][..stood.len()],
                look: &|_| WaterLook::lake(),
                shape: &|_| &pond,
            };
            let about = About { lakes, rivers, sea };
            let mut meetings = Meetings::default();
            meetings.settle(&about, &mut Overlaps::new());
            let mouth = meetings.mouth(0, &about);
            assert_eq!(mouth.is_some(), name != "nothing");
            let body = river_uniform(
                &shapes[0],
                [0.0; 2],
                &WaterLook::river(),
                mouth.as_ref(),
                1_234.5,
                [40.0, 70.0],
                WorldPos(DVec3::new(0.0, 0.0, 0.0)),
                0..0,
            );
            // The second river of the block, the first left empty.
            let mut uniform =
                vec![0u8; VIEW_HEAD_BYTES as usize + 16 * MAX_ROCKS + 16 * body.len()];
            uniform.extend(bytes(&mut body.iter()));
            uniform.resize(RIVER_UNIFORM_BYTES as usize, 0);
            let source = format!("{WATER_SIN_COS_WGSL}{WATER_FOAM_WGSL}{RIVER_WGSL}{MAIN}");
            let got = probe(
                &device,
                &source,
                &uniform,
                None,
                &bytes(&mut points.iter().flatten()),
            );
            let mut worst = [0.0f32; 2];
            for ([a, b], got) in points.iter().zip(got.as_chunks::<2>().0) {
                let at = twin::At {
                    across: a[2],
                    left: a[3],
                    centre: [b[0], b[1]],
                    fall: b[2],
                };
                let (slope, lost) = twin::ripples(&body, at, [a[0], a[1]], b[3]);
                let (flow, mouth) = (twin::flow(&body, at), twin::mouth(&body, at));
                let want = [
                    [slope[0], slope[1], lost, 0.0],
                    [flow[0], flow[1], mouth[0], mouth[1]],
                ];
                for i in 0..2 {
                    for (w, g) in want[i].iter().zip(got[i]) {
                        worst[i] = worst[i].max((w - g).abs());
                    }
                }
            }
            println!(
                "into {name}: the ripples within {:.1e}, the current {:.1e}",
                worst[0], worst[1]
            );
            assert!(worst[0] <= 1e-3 && worst[1] <= 1e-5, "{worst:?}");
        }
        assert_eq!(device.take_validation_errors(), Vec::new());
    }
}
