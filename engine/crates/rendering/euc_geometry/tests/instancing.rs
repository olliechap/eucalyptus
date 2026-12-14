//! Instancing at volume (GEOM-15) on whatever adapter is present (lavapipe in CI): instanced
//! draws per bin, geometry and LOD, per-instance cull data and instance batches. Each test
//! returns early when there is no adapter.

use euc_geometry::{
    batch_draws, draw_lists, select_lod, BatchError, BatchTransform, CullStats, CullStatsReader,
    CullingFeature, DrawListLayout, InstanceBatch, InstanceCullData, InstanceCulling,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{
    DebugView, FrameInput, GeometryId, InstanceDesc, Mat4Ext, MaterialId, MeshData, Renderer,
    RendererDesc, RendererSettings, View, ViewId, FLAG_CAST_SHADOW,
};
use euc_rhi::Device;

const SIZE: u32 = 96;
/// Trees of the test forest: three species of three LODs each.
const SPECIES: usize = 3;
const ERRORS: [f32; 3] = [0.0, 0.02, 0.1];

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn renderer(culling: CullingFeature, max_instances: u32) -> Option<(Renderer, CullStatsReader)> {
    let device = Device::headless_for_test()?;
    let desc = RendererDesc {
        settings: RendererSettings {
            max_instances,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    let mut r = Renderer::new(&device, desc).expect("renderer");
    let stats = culling.stats();
    r.add_feature(Box::new(culling)).unwrap();
    Some((r, stats))
}

/// A geometry of three LODs, each its own cube mesh of `half`.
fn species(r: &mut Renderer, half: f32) -> GeometryId {
    let device = r.device().clone();
    let meshes = r.scene_mut().meshes_mut();
    let lods: Vec<_> = (0..3)
        .map(|_| meshes.upload(&device, &MeshData::cube(half)).unwrap())
        .collect();
    meshes
        .add_geometry(&[
            (lods[0], ERRORS[0]),
            (lods[1], ERRORS[1]),
            (lods[2], ERRORS[2]),
        ])
        .unwrap()
}

/// A camera at `position` looking down −Z.
fn camera(position: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE)
}

fn frame(r: &mut Renderer, stats: &CullStatsReader, view: &View) -> CullStats {
    r.render(&FrameInput {
        views: std::slice::from_ref(view),
        time: 0.0,
    })
    .expect("frame");
    stats.read(r.device(), view.id).expect("stats")
}

/// A seeded grid forest of `rows × rows` trees of [`SPECIES`] kinds ahead of the camera, as
/// batches. Returns the batches and the trees' `(position, species)`.
fn forest(
    r: &mut Renderer,
    rows: usize,
    culling: Option<(&InstanceCulling, InstanceCullData)>,
) -> (Vec<InstanceBatch>, Vec<(Vec3, usize)>) {
    let kinds: Vec<_> = (0..SPECIES)
        .map(|k| species(r, 0.2 + 0.05 * k as f32))
        .collect();
    let mut trees = Vec::new();
    let mut by_kind = vec![Vec::new(); SPECIES];
    let mut state = 0x9e37_79b9_u32;
    for i in 0..rows * rows {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let kind = state as usize % SPECIES;
        let (x, z) = ((i % rows) as f32, (i / rows) as f32);
        let p = Vec3::new((x - rows as f32 / 2.0) * 0.9, -1.5, -2.0 - z * 0.9);
        trees.push((p, kind));
        by_kind[kind].push(BatchTransform::at(at(p.x as f64, p.y as f64, p.z as f64)));
    }
    let batches = kinds
        .iter()
        .zip(&by_kind)
        .map(|(g, transforms)| {
            InstanceBatch::spawn(
                r.scene_mut(),
                *g,
                MaterialId::DEFAULT,
                FLAG_CAST_SHADOW,
                transforms,
                culling,
            )
            .unwrap()
        })
        .collect();
    (batches, trees)
}

fn image(r: &Renderer, view: ViewId) -> Vec<u8> {
    r.capture(view).unwrap().to_rgba8().unwrap()
}

#[test]
fn a_forest_draws_once_per_mesh_and_lod() {
    // Without occlusion every tree in the frustum is kept, so the CPU can say which are.
    let mut culling = CullingFeature::new();
    culling.occlusion = false;
    let Some((mut r, stats)) = renderer(culling, 1 << 20) else {
        return;
    };
    let (batches, trees) = forest(&mut r, 40, None);
    assert_eq!(batches.iter().map(InstanceBatch::len).sum::<usize>(), 1600);
    let view = camera(WorldPos::ORIGIN);
    let s = frame(&mut r, &stats, &view);
    // The CPU twin: the frustum test, the LOD each kept tree picks, then the batcher's draws.
    let planes = view.view_proj(WorldPos::ORIGIN).frustum_planes();
    let kept: Vec<(GeometryId, u32)> = trees
        .iter()
        .filter_map(|(p, kind)| {
            let half = 0.2 + 0.05 * *kind as f32;
            let radius = half * 3f32.sqrt();
            let inside = planes
                .iter()
                .all(|q| q[0] * p.x + q[1] * p.y + q[2] * p.z + q[3] >= -radius);
            let ppm = view.pixels_per_metre(p.length() - radius);
            inside.then(|| {
                let lod = select_lod(&ERRORS, ppm, 1.0) as u32;
                (batches[*kind].geometry, lod)
            })
        })
        .collect();
    let draws = batch_draws(&kept);
    assert_eq!(s.visible as usize, kept.len(), "{s:?}");
    assert!(s.visible > 100, "{s:?}");
    assert_eq!(s.draws as usize, draws.len(), "{s:?} against {draws:?}");
    assert!(s.draws <= (SPECIES * 3) as u32, "{s:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// GEOM-30, module rule 1: the GPU's batched lists are the CPU twin's ([`draw_lists`]): one
/// visible list partitioned by bin, each bin's draws at `bin * stride`, sorted by geometry and
/// LOD. A forest without occlusion keeps exactly the trees the CPU's frustum test keeps, and a
/// mirrored row puts some of them in bin 2. Freezing keeps a copy of the lists to read back.
#[test]
fn the_gpu_lists_are_the_cpu_twins() {
    let mut culling = CullingFeature::new();
    culling.occlusion = false;
    culling.freeze = true;
    let frozen = culling.frozen_lists();
    let Some((mut r, stats)) = renderer(culling, 1 << 20) else {
        return;
    };
    let (batches, trees) = forest(&mut r, 24, None);
    // A mirrored row of the first species, nearer the camera.
    let mirrored: Vec<_> = (0..12)
        .map(|i| {
            let p = Vec3::new(-2.5 + i as f32 * 0.45, -1.0, -1.8);
            (p, 0)
        })
        .collect();
    let mirror = InstanceBatch::spawn(
        r.scene_mut(),
        batches[0].geometry,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &mirrored
            .iter()
            .map(|(p, _)| BatchTransform {
                scale: Vec3::new(-1.0, 1.0, 1.0),
                ..BatchTransform::at(at(p.x as f64, p.y as f64, p.z as f64))
            })
            .collect::<Vec<_>>(),
        None,
    )
    .unwrap();
    let view = camera(WorldPos::ORIGIN);
    let s = frame(&mut r, &stats, &view);
    // Each tree's instance: the batches hold each species' trees in the forest's order.
    let mut next = [0usize; SPECIES];
    let mut instances = Vec::new();
    for (p, kind) in &trees {
        instances.push((*p, *kind, batches[*kind].instances[next[*kind]], 0));
        next[*kind] += 1;
    }
    for ((p, kind), id) in mirrored.iter().zip(&mirror.instances) {
        instances.push((*p, *kind, *id, 2));
    }
    let planes = view.view_proj(WorldPos::ORIGIN).frustum_planes();
    let kept: Vec<(u32, GeometryId, u32)> = instances
        .iter()
        .filter_map(|(p, kind, id, bin)| {
            let half = 0.2 + 0.05 * *kind as f32;
            let radius = half * 3f32.sqrt();
            let inside = planes
                .iter()
                .all(|q| q[0] * p.x + q[1] * p.y + q[2] * p.z + q[3] >= -radius);
            let ppm = view.pixels_per_metre(p.length() - radius);
            let lod = select_lod(&ERRORS, ppm, 1.0) as u32;
            let slot = r.scene().slot(*id)?;
            inside.then_some((*bin, batches[*kind].geometry, slot | lod << 28))
        })
        .collect();
    assert!(kept.iter().any(|k| k.0 == 2) && kept.iter().any(|k| k.0 == 0));
    assert_eq!(s.visible as usize, kept.len(), "{s:?}");
    let layout = DrawListLayout {
        bins: 8,
        capacity: r.scene().capacity(),
        keys: r.scene().meshes().geometry_count() * 4,
        batched: true,
    };
    let meshes = r.scene().meshes();
    let ranges: std::collections::BTreeMap<_, _> = kept
        .iter()
        .map(|(_, g, word)| {
            let lod = (word >> 28) & 3;
            let range = meshes.lod_range(*g, lod as usize).unwrap();
            (
                (*g, lod),
                (range.index_count, range.first_index, range.base_vertex),
            )
        })
        .collect();
    let want = draw_lists(&layout, &kept, &ranges);
    let got = frozen.read(r.device(), view.id).expect("frozen lists");
    assert_eq!(got.counts, want.counts);
    assert_eq!(got.args, want.args);
    assert_eq!(s.draws as usize, want.counts.iter().sum::<u32>() as usize);
    assert_eq!(got.canonical(), want.canonical());
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn batched_and_unbatched_forests_draw_the_same_image() {
    let mut images = Vec::new();
    let mut counts = Vec::new();
    for culling in [
        CullingFeature::new(),
        CullingFeature::new().without_batching(),
    ] {
        let Some((mut r, stats)) = renderer(culling, 1 << 20) else {
            return;
        };
        forest(&mut r, 30, None);
        let view = camera(at(0.0, 0.5, 0.0));
        frame(&mut r, &stats, &view);
        let s = frame(&mut r, &stats, &view);
        images.push(image(&r, view.id));
        r.set_debug_view(DebugView::InstanceIds);
        frame(&mut r, &stats, &view);
        images.push(image(&r, view.id));
        counts.push(s);
        assert_eq!(r.device().take_validation_errors(), Vec::new());
    }
    let (batched, unbatched) = (counts[0], counts[1]);
    assert_eq!(
        (
            batched.tested,
            batched.visible,
            batched.lods,
            batched.frustum_culled
        ),
        (
            unbatched.tested,
            unbatched.visible,
            unbatched.lods,
            unbatched.frustum_culled
        )
    );
    assert!(batched.draws > 0 && batched.draws <= 9, "{batched:?}");
    assert_eq!(unbatched.draws, 0);
    assert!(images[0] == images[2], "the lit images differ");
    assert!(images[1] == images[3], "the instance ids differ");
}

#[test]
fn disoccluded_instances_are_batched_in_the_late_lists() {
    let Some((mut r, stats)) = renderer(CullingFeature::new(), 1024) else {
        return;
    };
    let device = r.device().clone();
    let meshes = r.scene_mut().meshes_mut();
    let wall = meshes.upload(&device, &MeshData::cube(1.0)).unwrap();
    let wall = meshes.single(wall).unwrap();
    let small = meshes.upload(&device, &MeshData::cube(0.2)).unwrap();
    let small = meshes.single(small).unwrap();
    r.scene_mut()
        .spawn(InstanceDesc::new(wall, at(0.0, 0.0, -3.0)))
        .unwrap();
    let hidden: Vec<_> = (0..3)
        .map(|i| BatchTransform::at(at(-0.5 + 0.5 * i as f64, 0.0, -8.0)))
        .collect();
    InstanceBatch::spawn(
        r.scene_mut(),
        small,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &hidden,
        None,
    )
    .unwrap();
    let view = camera(WorldPos::ORIGIN);
    frame(&mut r, &stats, &view);
    let s = frame(&mut r, &stats, &view);
    assert_eq!((s.visible, s.occlusion_culled, s.draws), (1, 3, 1), "{s:?}");
    // A step right shows all three and leaves the wall outside the view: the late pass draws
    // the cubes as one instanced draw.
    let view = camera(at(4.0, 0.0, 0.0));
    let s = frame(&mut r, &stats, &view);
    assert_eq!((s.frustum_culled, s.visible, s.late), (1, 3, 3), "{s:?}");
    assert_eq!(s.draws, 1, "the three cubes in one late draw: {s:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn instances_outside_their_distance_range_are_not_drawn() {
    distance_range(None);
}

/// With the cull table 4 entries wide, the row's 25 entries span 7 rows of its texture, so the
/// cull reads past row 0 (GEOM-28).
#[test]
fn cull_data_past_the_first_row_of_the_table_is_read() {
    distance_range(Some(4));
}

fn distance_range(table_width: Option<u32>) {
    let culling = InstanceCulling::new();
    let mut feature = CullingFeature::new().with_instance_culling(culling.clone());
    if let Some(width) = table_width {
        feature = feature.with_cull_table_width(width);
    }
    let Some((mut r, stats)) = renderer(feature, 1024) else {
        return;
    };
    let tree = species(&mut r, 0.2);
    let range = InstanceCullData {
        lod_bias: 0.0,
        min_distance: 3.0,
        max_distance: 20.0,
        imposter_distance: 0.0,
    };
    let row: Vec<_> = (1..=25)
        .map(|i| BatchTransform::at(at(0.0, -1.0, -(i as f64) * 1.5)))
        .collect();
    let limited = InstanceBatch::spawn(
        r.scene_mut(),
        tree,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &row,
        Some((&culling, range)),
    )
    .unwrap();
    // The same row without cull data, a little to the side, is drawn whole.
    let free: Vec<_> = row
        .iter()
        .map(|t| BatchTransform::at(at(1.0, -1.0, t.position.0.z)))
        .collect();
    InstanceBatch::spawn(
        r.scene_mut(),
        tree,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &free,
        None,
    )
    .unwrap();
    let view = camera(WorldPos::ORIGIN);
    let s = frame(&mut r, &stats, &view);
    let expected = row
        .iter()
        .filter(|t| !range.in_range(t.position.0.length() as f32))
        .count() as u32;
    assert!(expected > 0);
    assert_eq!(s.distance_culled, expected, "{s:?}");
    assert_eq!(s.tested, 50);
    assert_eq!(
        s.frustum_culled + s.occlusion_culled + s.visible + s.distance_culled,
        s.tested,
        "{s:?}"
    );
    // Without the table's entries the row is drawn whole.
    culling.remove(&limited.instances);
    let s = frame(&mut r, &stats, &view);
    assert_eq!(s.distance_culled, 0, "{s:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// TERR-34: per-view draw lists past the binding fail the frame by name, before anything is
/// recorded, instead of the backend refusing their bind groups and nothing being drawn.
#[test]
fn draw_lists_past_the_binding_fail_the_frame() {
    // A bound of 1,000 B holds 83 slots of the visible list and its scratch (12 B a slot),
    // below the scene's capacity, whatever the adapter allows.
    let feature = CullingFeature::new().with_draw_list_bytes(1000);
    let Some((mut r, _stats)) = renderer(feature, 1024) else {
        return;
    };
    let tree = species(&mut r, 0.2);
    let row: Vec<_> = (1..=25)
        .map(|i| BatchTransform::at(at(0.0, -1.0, -(i as f64) * 1.5)))
        .collect();
    InstanceBatch::spawn(
        r.scene_mut(),
        tree,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &row,
        None,
    )
    .unwrap();
    let capacity = r.scene().capacity();
    let view = camera(WorldPos::ORIGIN);
    let err = r
        .render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .unwrap_err()
        .to_string();
    let need = u64::from(capacity) * 12;
    assert!(
        err.contains("geometry.visible") && err.contains(&format!("{need} B")),
        "{err}"
    );
    assert!(
        err.contains("over the test's draw-list bound 1000 B"),
        "{err}"
    );
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn a_lod_bias_picks_coarser_lods_sooner() {
    let culling = InstanceCulling::new();
    let Some((mut r, stats)) = renderer(
        CullingFeature::new().with_instance_culling(culling.clone()),
        1024,
    ) else {
        return;
    };
    let half = 0.5;
    let tree = species(&mut r, half);
    let id = r
        .scene_mut()
        .spawn(InstanceDesc::new(tree, WorldPos::ORIGIN))
        .unwrap();
    let radius = (3.0 * half * half).sqrt();
    for (distance, bias) in [(2.5f32, 0.0f32), (2.5, 2.0), (6.0, -3.0), (1.6, 1.0)] {
        culling.set(id, InstanceCullData::new(bias, 0.0)).unwrap();
        let view = camera(at(0.0, 0.0, distance as f64));
        let s = frame(&mut r, &stats, &view);
        let data = culling.get(id).unwrap_or(InstanceCullData::NONE);
        let ppm = view.pixels_per_metre(distance - radius);
        let expected = select_lod(&ERRORS, ppm, data.threshold_px(1.0));
        let mut lods = [0; 4];
        lods[expected] = 1;
        assert_eq!(s.lods, lods, "at {distance} m with bias {bias}: {s:?}");
    }
    // A bias of 2 at 2.5 m is coarser than none there.
    let ppm = camera(at(0.0, 0.0, 2.5)).pixels_per_metre(2.5 - radius);
    assert!(
        select_lod(
            &ERRORS,
            ppm,
            InstanceCullData::new(2.0, 0.0).threshold_px(1.0)
        ) > select_lod(&ERRORS, ppm, 1.0)
    );
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn cull_data_is_written_only_when_the_slots_or_the_table_change() {
    let culling = InstanceCulling::new();
    let Some((mut r, stats)) = renderer(
        CullingFeature::new().with_instance_culling(culling.clone()),
        1024,
    ) else {
        return;
    };
    let writes = |r: &Renderer| {
        r.feature_counters(CullingFeature::NAME)
            .into_iter()
            .find(|(name, _)| *name == "instance_cull.writes")
            .map_or(0, |(_, n)| n)
    };
    let (batches, _) = forest(
        &mut r,
        8,
        Some((&culling, InstanceCullData::new(1.0, 40.0))),
    );
    let view = camera(WorldPos::ORIGIN);
    for _ in 0..3 {
        frame(&mut r, &stats, &view);
    }
    assert_eq!(writes(&r), 1);
    // Moving an instance keeps its slot.
    let moved = batches[0].instances[0];
    r.scene_mut()
        .set_transform(moved, at(0.0, -1.0, -3.0), Quat::IDENTITY, Vec3::ONE)
        .unwrap();
    frame(&mut r, &stats, &view);
    assert_eq!(writes(&r), 1);
    culling
        .set(moved, InstanceCullData::new(0.0, 10.0))
        .unwrap();
    frame(&mut r, &stats, &view);
    assert_eq!(writes(&r), 2);
    // Despawning a batch moves slots, and drops its entries.
    let before = culling.len();
    let gone = batches[1].len();
    batches
        .into_iter()
        .nth(1)
        .unwrap()
        .despawn(r.scene_mut(), Some(&culling));
    frame(&mut r, &stats, &view);
    assert_eq!(writes(&r), 3);
    assert_eq!(culling.len(), before - gone);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn a_batch_spawns_whole_or_not_at_all() {
    let Some((mut r, _)) = renderer(CullingFeature::new(), 50) else {
        return;
    };
    let tree = species(&mut r, 0.2);
    let transforms: Vec<_> = (0..40)
        .map(|i| BatchTransform::at(at(i as f64, 0.0, -5.0)))
        .collect();
    let first = InstanceBatch::spawn(
        r.scene_mut(),
        tree,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &transforms,
        None,
    )
    .unwrap();
    assert_eq!((first.len(), r.scene().len()), (40, 40));
    // Forty more do not fit in fifty: none of them stay.
    let culling = InstanceCulling::new();
    let full = InstanceBatch::spawn(
        r.scene_mut(),
        tree,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &transforms,
        Some((&culling, InstanceCullData::new(1.0, 30.0))),
    );
    assert!(matches!(full, Err(BatchError::Scene(_))), "{full:?}");
    assert_eq!((r.scene().len(), culling.len()), (40, 0));
    // Cull data that is not valid spawns nothing.
    let bad = InstanceBatch::spawn(
        r.scene_mut(),
        tree,
        MaterialId::DEFAULT,
        FLAG_CAST_SHADOW,
        &transforms[..5],
        Some((&culling, InstanceCullData::new(f32::NAN, 0.0))),
    );
    assert!(matches!(bad, Err(BatchError::CullData(_))), "{bad:?}");
    assert_eq!(r.scene().len(), 40);
}

/// GEOM-19: a shadow view does not test draw distance, so a caster past its `max_distance`
/// still casts while the main view leaves it out.
#[test]
fn a_shadow_view_keeps_a_caster_past_its_draw_distance() {
    let culling = InstanceCulling::new();
    let Some((mut r, stats)) = renderer(
        CullingFeature::new().with_instance_culling(culling.clone()),
        64,
    ) else {
        return;
    };
    let tree = species(&mut r, 0.5);
    let mut desc = InstanceDesc::new(tree, at(0.0, 0.0, -30.0));
    desc.flags = FLAG_CAST_SHADOW;
    let id = r.scene_mut().spawn(desc).unwrap();
    culling.set(id, InstanceCullData::new(0.0, 10.0)).unwrap();
    let main = camera(WorldPos::ORIGIN);
    let shadow =
        View::shadow(ViewId(1), at(0.0, 5.0, -30.0), 6.0, 10.0, 32).looking_at(at(0.0, 0.0, -30.0));
    r.render(&FrameInput {
        views: &[main, shadow],
        time: 0.0,
    })
    .expect("frame");
    let s = stats.read(r.device(), ViewId(0)).unwrap();
    assert_eq!((s.distance_culled, s.visible), (1, 0), "{s:?}");
    let s = stats.read(r.device(), ViewId(1)).unwrap();
    assert_eq!((s.distance_culled, s.visible), (0, 1), "{s:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}
