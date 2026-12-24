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
//! - `cast` also keeps each view's map planes, and the next frame's unseen-skinning check counts
//!   a casting character in one of them as seen, so a character out of every view but in a
//!   cascade is skinned and casts (one frame after it enters the map).
//! - Crowd bodies cast through the same hook (CHAR-25). `prepare` publishes every casting body
//!   ([`CrowdMapFrame`]) whether or not any character draws. `cast` culls them against each map
//!   by their clip spheres and appends each map's entries, eight words each and sorted by
//!   (mesh, id), to lighting's data buffer; `record` draws them one instanced draw a mesh with
//!   `char.crowd_map_depth` (`vs_crowd_depth`, the shadow raster bias), reading that buffer as
//!   the crowd list. Crowd bodies are skinned in the vertex stage, so they need no skinning
//!   skip and a body out of every view casts in the same frame.

use std::sync::{Arc, Mutex, MutexGuard};

use euc_geometry::{
    pad_to, sphere_in_planes, CasterMaps, MapCasterDraws, MapCasterPass, MapCasters,
};
use euc_math::{Vec3, WorldPos};
use euc_rhi::{
    BindGroupEntry, BindGroupLayout, BindingResource, Buffer, IndexFormat, PipelineHandle, Sampler,
    Texture,
};

use crate::crowd::{CutDraw, CROWD_WORDS, MAX_CROWD_PARTS};
use crate::feature::DEFORMED;
use crate::part_maps::group3_entries;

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
    /// Crowd bodies (CHAR-25): `char.crowd_map_depth` and the `char.crowd` layout.
    pub crowd_depth: PipelineHandle,
    pub crowd_layout: BindGroupLayout,
    /// Alpha-cut crowd parts (CHAR-35): `char.crowd_map_depth_cut`, the `char.crowd_cut` layout
    /// and the coverage a cut part without a texture binds.
    pub crowd_depth_cut: PipelineHandle,
    pub crowd_cut_layout: BindGroupLayout,
    pub white: Texture,
}

/// One casting crowd body (CHAR-25).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CrowdMapMember {
    pub mesh: u32,
    pub id: u32,
    /// Its clip sphere from the frame's origin; `None`, or not finite, is kept in every map.
    pub sphere: Option<(Vec3, f32)>,
    /// Its entry in the crowd list, as the G-buffer list writes it.
    pub words: [u32; CROWD_WORDS],
}

/// One crowd mesh's draw (CHAR-25).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CrowdMapMesh {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    /// Its atlas.
    pub texture: Texture,
    /// It has an alpha-cut part (CHAR-35): its runs draw the `uncut_count` uncut parts' ranges
    /// in `uncut` instead of the whole mesh.
    pub split: bool,
    pub uncut: [(u32, u32); MAX_CROWD_PARTS],
    pub uncut_count: u8,
}

/// One alpha-cut crowd part's draw (CHAR-35).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CrowdMapCut {
    pub first_index: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    /// Its mesh's atlas.
    pub texture: Texture,
    /// Its coverage and cutoff record.
    pub cut: CutDraw,
}

/// The casting crowd bodies `prepare` published this frame (CHAR-25).
#[derive(Clone, Debug)]
pub(crate) struct CrowdMapFrame {
    pub frame: u64,
    /// The scene origin the spheres are from.
    pub origin: WorldPos,
    /// In id order.
    pub members: Vec<CrowdMapMember>,
    /// By crowd mesh index; `None` for a mesh with no atlas.
    pub meshes: Vec<Option<CrowdMapMesh>>,
    /// Alpha-cut parts (CHAR-35): each casting body's entry for each cut part, its `mesh` the
    /// cut's index in `cuts`; each cut's draw (`None` with no atlas); and `char.crowd_cuts`.
    pub cut_members: Vec<CrowdMapMember>,
    pub cuts: Vec<Option<CrowdMapCut>>,
    pub cut_buffer: Option<Buffer>,
    /// The mesh pool's skinned vertices and the scene's index buffer.
    pub vertices: Buffer,
    pub indices: Buffer,
}

/// One map's crowd draw: `count` entries of `mesh` from record `first` of the data buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CrowdRun {
    pub mesh: u32,
    pub first: u32,
    pub count: u32,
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
    /// The skinned vertices ([`DEFORMED`]) and the scene's index buffer.
    pub vertices: Buffer,
    pub indices: Buffer,
}

/// State shared between the feature and its hook.
#[derive(Debug, Default)]
pub(crate) struct MapShared {
    pub pipelines: Option<MapPipelines>,
    pub frame: Option<MapFrame>,
    /// This frame's casting crowd bodies (CHAR-25).
    pub crowd: Option<CrowdMapFrame>,
    /// Crowd instances `cast` recorded in `crowd_frame`, over every map and view.
    crowd_drawn: u64,
    crowd_frame: Option<u64>,
    /// The maps' planes lighting culled against in `planes_frame`, from `planes_origin`.
    planes: Vec<Planes>,
    planes_frame: Option<u64>,
    planes_origin: WorldPos,
}

impl MapShared {
    /// Crowd instances the hook recorded into lighting's maps in `frame` (CHAR-25).
    pub fn crowd_drawn(&self, frame: u64) -> u64 {
        if self.crowd_frame == Some(frame) {
            self.crowd_drawn
        } else {
            0
        }
    }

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
        // Characters (CHAR-21), when this frame's draws exist.
        let characters = shared
            .frame
            .as_ref()
            .filter(|f| f.frame == maps.frame)
            .map(|frame| {
                let per_map = cull(&frame.draws, maps.planes);
                let casters = per_map.iter().map(|m| casters_in(m)).sum::<u32>();
                CharacterPart {
                    visible: frame.visible,
                    curvature: frame.curvature,
                    vertices: frame.vertices,
                    indices: frame.indices,
                    maps: per_map,
                    casters,
                }
            })
            .filter(|p| p.casters > 0);
        // Crowd bodies (CHAR-25), when this frame's crowd exists.
        let crowd = shared
            .crowd
            .as_ref()
            .filter(|c| c.frame == maps.frame)
            .map(|c| cull_crowd(c, maps, data))
            .filter(|p| p.instances > 0);
        if let Some(part) = &crowd {
            if shared.crowd_frame != Some(maps.frame) {
                shared.crowd_frame = Some(maps.frame);
                shared.crowd_drawn = 0;
            }
            shared.crowd_drawn += u64::from(part.instances);
        }
        if characters.is_none() && crowd.is_none() {
            return None;
        }
        let casters = characters.as_ref().map_or(0, |p| p.casters)
            + crowd.as_ref().map_or(0, |p| p.instances);
        Some(Arc::new(CharacterMapDraws {
            pipelines,
            characters,
            crowd,
            casters,
        }) as Arc<dyn MapCasterDraws>)
    }
}

/// Each map's crowd runs ([`crowd_runs`]) of this frame's casting bodies.
/// Alpha-cut parts' entries are culled and packed after the members' runs, grouped by cut
/// draw, and not counted: `instances` counts members (CHAR-35).
fn cull_crowd(frame: &CrowdMapFrame, maps: &CasterMaps<'_>, data: &mut Vec<u8>) -> CrowdPart {
    let (runs, instances) = crowd_runs(&frame.members, frame.origin, maps, data);
    let cut_runs = match frame.cut_buffer {
        Some(_) if !frame.cut_members.is_empty() => {
            crowd_runs(&frame.cut_members, frame.origin, maps, data).0
        }
        _ => Vec::new(),
    };
    CrowdPart {
        meshes: frame.meshes.clone(),
        vertices: frame.vertices,
        indices: frame.indices,
        runs,
        instances,
        cuts: frame.cuts.clone(),
        cut_runs,
        cut_buffer: frame.cut_buffer,
    }
}

/// Each map's crowd runs: the members whose sphere (from `origin`, moved to the maps' origin)
/// touches it, sorted by (mesh, id), their entries appended to `data` after padding to whole
/// entries. Also the instances over every map.
pub(crate) fn crowd_runs(
    members: &[CrowdMapMember],
    origin: WorldPos,
    maps: &CasterMaps<'_>,
    data: &mut Vec<u8>,
) -> (Vec<Vec<CrowdRun>>, u32) {
    let shift = origin.relative_to(maps.origin);
    let mut runs = Vec::with_capacity(maps.planes.len());
    let mut instances = 0u32;
    let mut kept: Vec<&CrowdMapMember> = Vec::new();
    for planes in maps.planes {
        kept.clear();
        kept.extend(members.iter().filter(|m| {
            m.sphere
                .is_none_or(|(c, r)| sphere_in_map(planes, c + shift, r))
        }));
        kept.sort_by_key(|m| (m.mesh, m.id));
        let mut map_runs: Vec<CrowdRun> = Vec::new();
        if !kept.is_empty() {
            let start = pad_to(data, CROWD_WORDS * 4);
            for (record, m) in (start..).zip(kept.iter()) {
                for word in m.words {
                    data.extend(word.to_le_bytes());
                }
                match map_runs.last_mut() {
                    Some(run) if run.mesh == m.mesh => run.count += 1,
                    _ => map_runs.push(CrowdRun {
                        mesh: m.mesh,
                        first: record,
                        count: 1,
                    }),
                }
            }
            instances += kept.len() as u32;
        }
        runs.push(map_runs);
    }
    (runs, instances)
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

/// One view's characters, per map (CHAR-21).
struct CharacterPart {
    visible: Buffer,
    curvature: Buffer,
    vertices: Buffer,
    indices: Buffer,
    maps: Vec<Vec<MapDraw>>,
    casters: u32,
}

/// One view's crowd bodies, per map (CHAR-25).
struct CrowdPart {
    meshes: Vec<Option<CrowdMapMesh>>,
    vertices: Buffer,
    indices: Buffer,
    runs: Vec<Vec<CrowdRun>>,
    instances: u32,
    /// Alpha-cut parts (CHAR-35): each cut's draw, each map's runs by cut, and the records.
    cuts: Vec<Option<CrowdMapCut>>,
    cut_runs: Vec<Vec<CrowdRun>>,
    cut_buffer: Option<Buffer>,
}

/// One view's character and crowd casters, per map.
struct CharacterMapDraws {
    pipelines: MapPipelines,
    characters: Option<CharacterPart>,
    crowd: Option<CrowdPart>,
    casters: u32,
}

impl MapCasterDraws for CharacterMapDraws {
    fn casters(&self) -> u32 {
        self.casters
    }

    fn reads(&self) -> Vec<&'static str> {
        // Crowd draws read the mesh pool, which is outside the graph.
        if self.characters.is_some() {
            vec![DEFORMED]
        } else {
            Vec::new()
        }
    }

    fn casts_in(&self, map: usize) -> bool {
        let characters = self.characters.as_ref().and_then(|p| p.maps.get(map));
        let has = |runs: &[Vec<CrowdRun>]| runs.get(map).is_some_and(|r| !r.is_empty());
        // Alpha-cut parts (CHAR-35) draw from their own runs.
        let crowd = self
            .crowd
            .as_ref()
            .is_some_and(|p| has(&p.runs) || has(&p.cut_runs));
        characters.is_some_and(|d| !d.is_empty()) || crowd
    }

    fn record(&self, pass: &mut MapCasterPass<'_, '_>) {
        if let Some(part) = &self.characters {
            record_characters(self.pipelines, part, pass);
        }
        if let Some(part) = &self.crowd {
            record_crowd(self.pipelines, part, pass);
        }
    }
}

fn record_characters(p: MapPipelines, part: &CharacterPart, pass: &mut MapCasterPass<'_, '_>) {
    let Some(draws) = part.maps.get(pass.map).filter(|d| !d.is_empty()) else {
        return;
    };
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
                        BindingResource::buffer(part.visible),
                        BindingResource::buffer(part.curvature),
                    ],
                );
                pass.ctx.encoder.set_vertex_buffer(0, part.vertices, 0);
                pass.ctx
                    .encoder
                    .set_index_buffer(part.indices, 0, IndexFormat::U32);
            }
            current = Some(wanted);
        }
        // Group 3 of the cut: the coverage (the normal map is not read by the cut).
        if let Some(coverage) = d.cut.filter(|t| bound != Some(*t)) {
            pass.ctx.bind(
                3,
                "char.map_coverage",
                p.normal_layout,
                group3_entries(
                    p.flat_normal,
                    p.normal_sampler,
                    coverage,
                    None,
                    [p.white; 3],
                ),
            );
            bound = Some(coverage);
        }
        pass.ctx
            .encoder
            .draw_indexed(d.index_count, 1, d.first_index, d.base_vertex, d.index);
    }
}

/// One instanced draw a run, reading lighting's data buffer as the crowd list.
fn record_crowd(p: MapPipelines, part: &CrowdPart, pass: &mut MapCasterPass<'_, '_>) {
    let Some(runs) = part.runs.get(pass.map).filter(|r| !r.is_empty()) else {
        // Cut parts draw from their own runs, whatever the uncut ones hold.
        record_crowd_cuts(p, part, pass);
        return;
    };
    pass.ctx.encoder.set_pipeline(p.crowd_depth);
    pass.bind_view(0);
    pass.ctx.encoder.set_bind_group(1, pass.scene);
    pass.ctx.encoder.set_vertex_buffer(0, part.vertices, 0);
    pass.ctx
        .encoder
        .set_index_buffer(part.indices, 0, IndexFormat::U32);
    for run in runs {
        let Some(Some(mesh)) = part.meshes.get(run.mesh as usize) else {
            continue;
        };
        pass.ctx.bind(
            2,
            "char.crowd_map",
            p.crowd_layout,
            [
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::buffer(pass.data),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Texture(mesh.texture),
                },
            ],
        );
        if mesh.split {
            // A mesh with an alpha-cut part (CHAR-35): the uncut parts from part 0's entries.
            for &(first_index, index_count) in &mesh.uncut[..usize::from(mesh.uncut_count)] {
                pass.ctx.encoder.draw_indexed(
                    index_count,
                    run.count,
                    first_index,
                    mesh.base_vertex,
                    run.first,
                );
            }
        } else {
            pass.ctx.encoder.draw_indexed(
                mesh.index_count,
                run.count,
                mesh.first_index,
                mesh.base_vertex,
                run.first,
            );
        }
    }
    record_crowd_cuts(p, part, pass);
}

/// Each alpha-cut part's runs (CHAR-35) with `char.crowd_map_depth_cut`: its own entries, its
/// coverage and its cutoff record.
fn record_crowd_cuts(p: MapPipelines, part: &CrowdPart, pass: &mut MapCasterPass<'_, '_>) {
    let (Some(runs), Some(records)) = (
        part.cut_runs.get(pass.map).filter(|r| !r.is_empty()),
        part.cut_buffer,
    ) else {
        return;
    };
    pass.ctx.encoder.set_pipeline(p.crowd_depth_cut);
    for run in runs {
        let Some(Some(cut)) = part.cuts.get(run.mesh as usize) else {
            continue;
        };
        pass.ctx.bind(
            2,
            "char.crowd_map",
            p.crowd_layout,
            [
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::buffer(pass.data),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Texture(cut.texture),
                },
            ],
        );
        pass.ctx.bind_sequential(
            3,
            "char.crowd_map_cut",
            p.crowd_cut_layout,
            [
                BindingResource::Texture(p.flat_normal),
                BindingResource::Sampler(p.normal_sampler),
                BindingResource::Texture(cut.cut.coverage.unwrap_or(p.white)),
                BindingResource::Buffer {
                    buffer: records,
                    offset: u64::from(cut.cut.offset),
                    size: Some(16),
                },
                BindingResource::Texture(p.white),
                BindingResource::Texture(p.white),
                BindingResource::Texture(p.white),
            ],
        );
        pass.ctx.encoder.draw_indexed(
            cut.index_count,
            run.count,
            cut.first_index,
            cut.base_vertex,
            run.first,
        );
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

    fn member(mesh: u32, id: u32, centre: Vec3) -> CrowdMapMember {
        CrowdMapMember {
            mesh,
            id,
            sphere: Some((centre, 1.0)),
            words: [id, 1, 2, 3, 4, 5, 6, 7 + mesh],
        }
    }

    #[test]
    fn crowd_casters_are_culled_per_map_and_packed_after_padding() {
        let near = Vec3::new(0.0, 0.0, 0.0);
        let far = Vec3::new(20.0, 20.0, 20.0);
        // In id order, as `prepare` publishes them; mesh 1's member has the lowest id.
        let members = [
            member(1, 2, near),
            member(0, 3, near),
            member(0, 5, far),
            CrowdMapMember {
                sphere: Some((Vec3::new(f32::NAN, 0.0, 0.0), 1.0)),
                ..member(1, 9, near)
            },
        ];
        let planes = [cube(-5.0, 5.0), cube(15.0, 25.0), cube(100.0, 110.0)];
        let maps = CasterMaps {
            frame: 1,
            origin: WorldPos::ORIGIN,
            eye: Vec3::ZERO,
            perspective: false,
            planes: &planes,
        };
        // Another hook's 20 bytes come first.
        let mut data = vec![0xAAu8; 20];
        let (runs, instances) = crowd_runs(&members, WorldPos::ORIGIN, &maps, &mut data);
        let at = |record: u32| -> [u32; CROWD_WORDS] {
            let start = record as usize * CROWD_WORDS * 4;
            std::array::from_fn(|w| {
                let b = &data[start + w * 4..start + w * 4 + 4];
                u32::from_le_bytes([b[0], b[1], b[2], b[3]])
            })
        };
        // Map 0: mesh 0's 3, then mesh 1's 2 and 9 (not finite, kept); from record 1.
        assert_eq!(
            runs[0],
            [
                CrowdRun {
                    mesh: 0,
                    first: 1,
                    count: 1
                },
                CrowdRun {
                    mesh: 1,
                    first: 2,
                    count: 2
                },
            ]
        );
        assert_eq!(at(1), members[1].words);
        assert_eq!(at(2), members[0].words);
        assert_eq!(at(3), members[3].words);
        // Map 1: mesh 0's 5, then 9.
        assert_eq!(
            runs[1],
            [
                CrowdRun {
                    mesh: 0,
                    first: 4,
                    count: 1
                },
                CrowdRun {
                    mesh: 1,
                    first: 5,
                    count: 1
                },
            ]
        );
        assert_eq!(at(4), members[2].words);
        // Map 2: only the member whose sphere is not finite.
        assert_eq!(
            runs[2],
            [CrowdRun {
                mesh: 1,
                first: 6,
                count: 1
            }]
        );
        assert_eq!(instances, 6);
        assert_eq!(data.len(), 7 * CROWD_WORDS * 4);
        assert_eq!(&data[..20], &[0xAA; 20]);

        // A frame made at an origin 100 m along x: its members at 0 are at 100 from the maps'.
        let moved = WorldPos(euc_math::DVec3::new(100.0, 100.0, 100.0));
        let mut data = Vec::new();
        let (runs, _) = crowd_runs(&members[..3], moved, &maps, &mut data);
        assert_eq!(runs[0], []);
        assert_eq!(runs[2].iter().map(|r| r.count).sum::<u32>(), 2);
        assert_eq!(runs[2][0].first, 0);
    }

    #[test]
    fn cut_parts_add_map_entries_but_count_members() {
        use euc_rhi::RawHandle;
        let handle = |index| RawHandle {
            index,
            generation: 1,
        };
        let near = Vec3::new(0.0, 0.0, 0.0);
        let far = Vec3::new(20.0, 20.0, 20.0);
        let members = vec![member(0, 3, near), member(0, 5, far), member(1, 6, near)];
        // Mesh 0 has two cut parts (cut draws 0 and 1): each casting body has one entry each,
        // its slot word changed.
        let cut = |draw: u32, m: &CrowdMapMember| CrowdMapMember {
            mesh: draw,
            words: [m.words[0] + 100 * (draw + 1), 1, 2, 3, 4, 5, 6, 7],
            ..*m
        };
        let cut_members = vec![
            cut(0, &members[0]),
            cut(1, &members[0]),
            cut(0, &members[1]),
            cut(1, &members[1]),
        ];
        let planes = [cube(-5.0, 5.0), cube(15.0, 25.0)];
        let maps = CasterMaps {
            frame: 1,
            origin: WorldPos::ORIGIN,
            eye: Vec3::ZERO,
            perspective: false,
            planes: &planes,
        };
        let texture = euc_rhi::Texture::from_raw(handle(1));
        let mesh = CrowdMapMesh {
            first_index: 0,
            index_count: 30,
            base_vertex: 0,
            texture,
            split: false,
            uncut: [(0, 0); MAX_CROWD_PARTS],
            uncut_count: 0,
        };
        let frame = |cut_members: Vec<CrowdMapMember>| CrowdMapFrame {
            frame: 1,
            origin: WorldPos::ORIGIN,
            members: members.clone(),
            meshes: vec![Some(mesh), Some(mesh)],
            cut_members,
            cuts: Vec::new(),
            cut_buffer: Some(euc_rhi::Buffer::from_raw(handle(2))),
            vertices: euc_rhi::Buffer::from_raw(handle(3)),
            indices: euc_rhi::Buffer::from_raw(handle(4)),
        };
        let (mut plain, mut with_cuts) = (vec![0xAAu8; 20], vec![0xAAu8; 20]);
        let a = cull_crowd(&frame(Vec::new()), &maps, &mut plain);
        let b = cull_crowd(&frame(cut_members.clone()), &maps, &mut with_cuts);
        // The members' runs, bytes and count are those of the call without cut entries.
        assert_eq!(a.runs, b.runs);
        assert_eq!(a.instances, 3);
        assert_eq!(b.instances, a.instances, "members only");
        assert_eq!(&with_cuts[..plain.len()], &plain[..]);
        assert!(a.cut_runs.is_empty());
        // The cut entries follow, grouped by cut draw, with their own words.
        let record = |data: &[u8], r: u32| -> [u32; CROWD_WORDS] {
            let start = r as usize * CROWD_WORDS * 4;
            std::array::from_fn(|w| {
                let b = &data[start + w * 4..start + w * 4 + 4];
                u32::from_le_bytes([b[0], b[1], b[2], b[3]])
            })
        };
        let after = (plain.len() / (CROWD_WORDS * 4)) as u32;
        assert_eq!(
            b.cut_runs[0],
            [
                CrowdRun {
                    mesh: 0,
                    first: after,
                    count: 1
                },
                CrowdRun {
                    mesh: 1,
                    first: after + 1,
                    count: 1
                },
            ]
        );
        assert_eq!(record(&with_cuts, after), cut_members[0].words);
        assert_eq!(record(&with_cuts, after + 1), cut_members[1].words);
        assert_eq!(b.cut_runs[1].iter().map(|r| r.count).sum::<u32>(), 2);
        // No records buffer, no cut runs.
        let mut data = Vec::new();
        let none = cull_crowd(
            &CrowdMapFrame {
                cut_buffer: None,
                ..frame(cut_members)
            },
            &maps,
            &mut data,
        );
        assert!(none.cut_runs.is_empty());
        // Without the cut entries: the members' records alone (`plain` had one padded record).
        assert_eq!(data.len(), plain.len() - CROWD_WORDS * 4);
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
