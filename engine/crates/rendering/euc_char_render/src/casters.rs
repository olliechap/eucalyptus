//! Characters as casters in lighting's own shadow maps (CHAR-21).
//!
//! Lighting's sun cascades and spot and point maps draw the GPU scene's casters, and skip hidden
//! instances; every character instance is hidden, since [`crate::CharacterFeature`] draws it. So
//! characters cast into those maps through geometry's [`MapCasters`] hook (WPART-31), which
//! [`crate::CharacterFeature::casters`] returns for `LightingFeature::with_casters`:
//!
//! - Each frame the feature's `prepare` publishes its draws ([`MapFrame`]): every part draw of
//!   a character that casts and that geometry skinned this frame, with its posed sphere and
//!   whether it is alpha-cut, and the buffers its draws read. Translucent parts cast nothing, as
//!   translucent materials do not.
//! - Lighting calls [`MapCasters::cast`] once a view: each draw's character sphere is culled
//!   against each map, and the kept draws are recorded in that map's depth pass with
//!   `char.map_depth` (no fragment stage) or, for an alpha-cut part, `char.map_depth_cut`
//!   (`fs_char_cut_depth`: the cut's pixels cast nothing). Both read the character's own visible
//!   list, so the hook appends nothing to lighting's buffer, and both carry the renderer's
//!   shadow raster bias, as lighting's own casters do.
//! - The draws read [`crate::DEFORMED`], which `geo.skin` writes earlier in the frame (perhaps on
//!   async compute), so they name it in [`MapCasterDraws::reads`] and lighting's map passes
//!   declare the read.
//! - Crowd bodies (CHAR-07) cast in batches: `cast` appends each map's list of kept draws to
//!   lighting's buffer, and one instanced draw a batch reads its span with `char.crowd_map_depth`
//!   or `char.crowd_map_depth_cut`.
//! - `cast` also keeps each view's map planes, and the next frame's unseen-skinning check counts
//!   a casting character in one of them as seen, so a character out of every view but in a
//!   cascade is skinned and casts (one frame after it enters the map).

use std::sync::{Arc, Mutex, MutexGuard};

use euc_geometry::{
    pad_to, sphere_in_planes, CasterMaps, MapCasterDraws, MapCasterPass, MapCasters,
};
use euc_math::{Vec3, WorldPos};
use euc_rhi::{
    BindGroupLayout, BindingResource, Buffer, IndexFormat, PipelineHandle, Sampler, Texture,
};

use crate::feature::DEFORMED;

/// Frustum planes, `ax + by + cz + d >= 0` inside.
pub(crate) type Planes = [[f32; 4]; 6];

/// The pipelines and fixed bindings the hook draws with, made at registration.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MapPipelines {
    /// Depth only, both faces, the renderer's shadow raster bias.
    pub depth: PipelineHandle,
    /// [`Self::depth`] with the cut's fragment stage (CHAR-20's `fs_char_cut_depth`).
    pub depth_cut: PipelineHandle,
    pub visible_layout: BindGroupLayout,
    pub normal_layout: BindGroupLayout,
    pub normal_sampler: Sampler,
    pub flat_normal: Texture,
    pub crowd: CrowdMapPipelines,
}

/// The same for crowd bodies, skinned in the vertex shader (CHAR-07).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CrowdMapPipelines {
    pub depth: PipelineHandle,
    pub depth_cut: PipelineHandle,
    /// The visible list, the curvatures and the list of draws `cast` appended.
    pub visible_layout: BindGroupLayout,
    /// The maps, and the baked clips.
    pub maps_layout: BindGroupLayout,
}

/// One crowd body's part that casts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CrowdCaster {
    /// Its index in the visible list.
    pub index: u32,
    pub sphere: Option<(Vec3, f32)>,
    pub owner: u64,
}

/// Crowd parts one instanced draw covers.
#[derive(Clone, Debug)]
pub(crate) struct CrowdMapBatch {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    pub clips: Texture,
    pub cut: bool,
    pub coverage: Texture,
    pub casters: Vec<CrowdCaster>,
}

/// The crowd's casters this frame.
#[derive(Clone, Debug)]
pub(crate) struct CrowdMapFrame {
    pub batches: Vec<CrowdMapBatch>,
    /// The mesh pool's skinned vertices.
    pub vertices: Buffer,
}

/// One part draw that casts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MapDraw {
    /// Its index in the visible list: the draw's instance index.
    pub index: u32,
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    /// Its character's posed sphere from the scene origin; `None` when geometry has none, and
    /// then it is kept in every map.
    pub sphere: Option<(Vec3, f32)>,
    /// The coverage texture of an alpha-cut part; `None` for an opaque one.
    pub cut: Option<Texture>,
    /// Its character's instance, for the caster count.
    pub owner: u64,
}

/// What `prepare` made this frame that the hook draws from.
#[derive(Clone, Debug)]
pub(crate) struct MapFrame {
    pub frame: u64,
    pub draws: Vec<MapDraw>,
    /// The character's visible list and every mesh's curvature: group 2.
    pub visible: Buffer,
    pub curvature: Buffer,
    /// The skinned vertices ([`DEFORMED`]), once anything was skinned, and the scene's index
    /// buffer.
    pub vertices: Option<Buffer>,
    pub indices: Buffer,
    pub crowd: CrowdMapFrame,
}

/// State shared between the feature and its hook.
#[derive(Debug, Default)]
pub(crate) struct MapShared {
    pub pipelines: Option<MapPipelines>,
    pub frame: Option<MapFrame>,
    /// The maps' planes lighting culled against in `planes_frame`, from `planes_origin`.
    planes: Vec<Planes>,
    planes_frame: Option<u64>,
    planes_origin: WorldPos,
}

impl MapShared {
    /// The planes of the maps of the frame before `frame`, moved to `origin`: casters touching
    /// them stay skinned. Empty when no lighting cast last frame.
    pub fn last_planes(&self, frame: u64, origin: WorldPos) -> Vec<Planes> {
        if self.planes_frame.is_none_or(|f| f + 1 < frame) {
            return Vec::new();
        }
        let shift = origin.relative_to(self.planes_origin);
        self.planes
            .iter()
            .map(|planes| shift_planes(planes, shift))
            .collect()
    }
}

/// `planes` from an origin `shift` away: a point `p` from the new origin is `p + shift` from the
/// old one.
fn shift_planes(planes: &Planes, shift: Vec3) -> Planes {
    planes.map(|[a, b, c, d]| [a, b, c, d + a * shift.x + b * shift.y + c * shift.z])
}

pub(crate) fn lock(shared: &Mutex<MapShared>) -> MutexGuard<'_, MapShared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

/// [`crate::CharacterFeature::casters`].
pub(crate) struct CharacterCasters(pub Arc<Mutex<MapShared>>);

impl MapCasters for CharacterCasters {
    fn cast(&self, maps: &CasterMaps<'_>, data: &mut Vec<u8>) -> Option<Arc<dyn MapCasterDraws>> {
        let mut shared = lock(&self.0);
        // The maps, for the next frame's skinning check, whatever this frame draws.
        if shared.planes_frame != Some(maps.frame) {
            shared.planes.clear();
            shared.planes_frame = Some(maps.frame);
            shared.planes_origin = maps.origin;
        }
        shared.planes.extend_from_slice(maps.planes);
        let pipelines = shared.pipelines?;
        let frame = shared.frame.as_ref().filter(|f| f.frame == maps.frame)?;
        let per_map = cull(&frame.draws, maps.planes);
        let crowd = cull_crowd(&frame.crowd.batches, maps.planes, data);
        // A character is skinned or a crowd body, never both.
        let casters = per_map.iter().map(|m| casters_in(m)).sum::<u32>()
            + crowd.iter().map(|m| m.casters).sum::<u32>();
        (casters > 0).then(|| {
            Arc::new(CharacterMapDraws {
                pipelines,
                visible: frame.visible,
                curvature: frame.curvature,
                vertices: frame.vertices,
                indices: frame.indices,
                maps: per_map,
                crowd,
                pool: frame.crowd.vertices,
                casters,
            }) as Arc<dyn MapCasterDraws>
        })
    }
}

/// Each map's draws: those whose sphere touches it, opaque ones first, cut ones by texture.
pub(crate) fn cull(draws: &[MapDraw], planes: &[Planes]) -> Vec<Vec<MapDraw>> {
    planes
        .iter()
        .map(|p| {
            let mut kept: Vec<MapDraw> = draws
                .iter()
                .filter(|d| d.sphere.is_none_or(|(c, r)| sphere_in_map(p, c, r)))
                .copied()
                .collect();
            kept.sort_by_key(|d| (d.cut.is_some(), d.cut, d.index));
            kept
        })
        .collect()
}

/// One map's instanced crowd draws.
#[derive(Clone, Debug, Default)]
struct CrowdMap {
    draws: Vec<CrowdMapDraw>,
    /// Bodies in them, each counted once.
    casters: u32,
}

/// A batch's bodies in one map: a span of the list appended to lighting's buffer.
#[derive(Clone, Copy, Debug)]
struct CrowdMapDraw {
    first_index: u32,
    index_count: u32,
    base_vertex: i32,
    clips: Texture,
    cut: bool,
    coverage: Texture,
    first: u32,
    count: u32,
}

/// Culls each batch against each map and appends the draws kept to `data`, as `u32`s.
fn cull_crowd(batches: &[CrowdMapBatch], planes: &[Planes], data: &mut Vec<u8>) -> Vec<CrowdMap> {
    if batches.is_empty() {
        return Vec::new();
    }
    let mut next = pad_to(data, 4);
    planes
        .iter()
        .map(|p| {
            let mut map = CrowdMap::default();
            let mut owners = Vec::new();
            for b in batches {
                let first = next;
                for c in &b.casters {
                    if c.sphere.is_none_or(|(c, r)| sphere_in_map(p, c, r)) {
                        data.extend(c.index.to_le_bytes());
                        owners.push(c.owner);
                        next += 1;
                    }
                }
                if next > first {
                    map.draws.push(CrowdMapDraw {
                        first_index: b.first_index,
                        index_count: b.index_count,
                        base_vertex: b.base_vertex,
                        clips: b.clips,
                        cut: b.cut,
                        coverage: b.coverage,
                        first,
                        count: next - first,
                    });
                }
            }
            owners.sort_unstable();
            owners.dedup();
            map.casters = owners.len() as u32;
            map
        })
        .collect()
}

/// A sphere that is not finite (a broken pose) is kept, as the character's own views keep it.
fn sphere_in_map(planes: &Planes, centre: Vec3, radius: f32) -> bool {
    let finite = centre.x.is_finite() && centre.y.is_finite() && centre.z.is_finite();
    !(finite && radius.is_finite()) || sphere_in_planes(planes, centre, radius)
}

/// Characters among one map's draws.
fn casters_in(draws: &[MapDraw]) -> u32 {
    let mut owners: Vec<u64> = draws.iter().map(|d| d.owner).collect();
    owners.sort_unstable();
    owners.dedup();
    owners.len() as u32
}

/// One view's character casters, per map.
struct CharacterMapDraws {
    pipelines: MapPipelines,
    visible: Buffer,
    curvature: Buffer,
    vertices: Option<Buffer>,
    indices: Buffer,
    maps: Vec<Vec<MapDraw>>,
    crowd: Vec<CrowdMap>,
    /// The vertices crowd bodies draw.
    pool: Buffer,
    casters: u32,
}

impl MapCasterDraws for CharacterMapDraws {
    fn casters(&self) -> u32 {
        self.casters
    }

    fn reads(&self) -> Vec<&'static str> {
        vec![DEFORMED]
    }

    fn record(&self, pass: &mut MapCasterPass<'_, '_>) {
        self.record_skinned(pass);
        self.record_crowd(pass);
    }
}

impl CharacterMapDraws {
    /// One instanced draw a crowd batch.
    fn record_crowd(&self, pass: &mut MapCasterPass<'_, '_>) {
        let Some(map) = self.crowd.get(pass.map) else {
            return;
        };
        let p = self.pipelines;
        let mut current: Option<PipelineHandle> = None;
        for d in &map.draws {
            let wanted = if d.cut {
                p.crowd.depth_cut
            } else {
                p.crowd.depth
            };
            if current != Some(wanted) {
                pass.ctx.encoder.set_pipeline(wanted);
                if current.is_none() {
                    pass.bind_view(0);
                    pass.ctx.encoder.set_bind_group(1, pass.scene);
                    pass.ctx.bind_sequential(
                        2,
                        "char.crowd_map_visible",
                        p.crowd.visible_layout,
                        [
                            BindingResource::buffer(self.visible),
                            BindingResource::buffer(self.curvature),
                            BindingResource::buffer(pass.data),
                        ],
                    );
                    pass.ctx.encoder.set_vertex_buffer(0, self.pool, 0);
                    pass.ctx
                        .encoder
                        .set_index_buffer(self.indices, 0, IndexFormat::U32);
                }
                current = Some(wanted);
            }
            pass.ctx.bind_sequential(
                3,
                "char.crowd_map_maps",
                p.crowd.maps_layout,
                [
                    BindingResource::Texture(p.flat_normal),
                    BindingResource::Sampler(p.normal_sampler),
                    BindingResource::Texture(d.coverage),
                    BindingResource::Texture(d.clips),
                ],
            );
            pass.ctx.encoder.draw_indexed(
                d.index_count,
                d.count,
                d.first_index,
                d.base_vertex,
                d.first,
            );
        }
    }

    fn record_skinned(&self, pass: &mut MapCasterPass<'_, '_>) {
        let (Some(draws), Some(vertices)) = (
            self.maps.get(pass.map).filter(|d| !d.is_empty()),
            self.vertices,
        ) else {
            return;
        };
        let p = self.pipelines;
        let mut current: Option<PipelineHandle> = None;
        let mut bound: Option<Texture> = None;
        for d in draws {
            let wanted = if d.cut.is_some() {
                p.depth_cut
            } else {
                p.depth
            };
            if current != Some(wanted) {
                pass.ctx.encoder.set_pipeline(wanted);
                if current.is_none() {
                    pass.bind_view(0);
                    pass.ctx.encoder.set_bind_group(1, pass.scene);
                    pass.ctx.bind_sequential(
                        2,
                        "char.map_visible",
                        p.visible_layout,
                        [
                            BindingResource::buffer(self.visible),
                            BindingResource::buffer(self.curvature),
                        ],
                    );
                    pass.ctx.encoder.set_vertex_buffer(0, vertices, 0);
                    pass.ctx
                        .encoder
                        .set_index_buffer(self.indices, 0, IndexFormat::U32);
                }
                current = Some(wanted);
            }
            // Group 3 of the cut: the coverage (the normal map is not read by the cut).
            if let Some(coverage) = d.cut.filter(|t| bound != Some(*t)) {
                pass.ctx.bind_sequential(
                    3,
                    "char.map_coverage",
                    p.normal_layout,
                    [
                        BindingResource::Texture(p.flat_normal),
                        BindingResource::Sampler(p.normal_sampler),
                        BindingResource::Texture(coverage),
                    ],
                );
                bound = Some(coverage);
            }
            pass.ctx
                .encoder
                .draw_indexed(d.index_count, 1, d.first_index, d.base_vertex, d.index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(index: u32, centre: Vec3, owner: u64) -> MapDraw {
        MapDraw {
            index,
            first_index: 0,
            index_count: 3,
            base_vertex: 0,
            sphere: Some((centre, 1.0)),
            cut: None,
            owner,
        }
    }

    /// The box `x, y, z` in `[lo, hi]`.
    fn cube(lo: f32, hi: f32) -> Planes {
        [
            [1.0, 0.0, 0.0, -lo],
            [-1.0, 0.0, 0.0, hi],
            [0.0, 1.0, 0.0, -lo],
            [0.0, -1.0, 0.0, hi],
            [0.0, 0.0, 1.0, -lo],
            [0.0, 0.0, -1.0, hi],
        ]
    }

    #[test]
    fn draws_are_culled_per_map_and_characters_counted_once() {
        let draws = [
            draw(0, Vec3::new(0.0, 0.0, 0.0), 7),
            draw(1, Vec3::new(0.0, 0.0, 0.0), 7),
            draw(2, Vec3::new(20.0, 20.0, 20.0), 8),
            MapDraw {
                sphere: Some((Vec3::new(f32::NAN, f32::NAN, f32::NAN), 1.0)),
                ..draw(3, Vec3::ZERO, 9)
            },
        ];
        let maps = cull(
            &draws,
            &[cube(-5.0, 5.0), cube(15.0, 25.0), cube(100.0, 110.0)],
        );
        let indices = |m: &Vec<MapDraw>| m.iter().map(|d| d.index).collect::<Vec<_>>();
        assert_eq!(indices(&maps[0]), [0, 1, 3]);
        assert_eq!(indices(&maps[1]), [2, 3]);
        assert_eq!(indices(&maps[2]), [3]);
        assert_eq!(casters_in(&maps[0]), 2);
        assert_eq!(casters_in(&maps[1]), 2);
    }

    #[test]
    fn last_frames_planes_follow_the_origin_and_expire() {
        let mut shared = MapShared::default();
        assert!(shared.last_planes(1, WorldPos::ORIGIN).is_empty());
        shared.planes = vec![cube(0.0, 10.0)];
        shared.planes_frame = Some(4);
        shared.planes_origin = WorldPos::ORIGIN;
        assert_eq!(
            shared.last_planes(5, WorldPos::ORIGIN),
            vec![cube(0.0, 10.0)]
        );
        assert!(shared.last_planes(6, WorldPos::ORIGIN).is_empty());
        // The origin moved 100 m along x: the box is now at x in [-100, -90].
        let moved = WorldPos(euc_math::DVec3::new(100.0, 0.0, 0.0));
        let planes = shared.last_planes(5, moved)[0];
        assert!(sphere_in_planes(&planes, Vec3::new(-95.0, 5.0, 5.0), 0.1));
        assert!(!sphere_in_planes(&planes, Vec3::new(5.0, 5.0, 5.0), 0.1));
    }
}
