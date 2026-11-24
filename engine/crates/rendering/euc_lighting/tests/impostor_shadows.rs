//! Impostors in lighting's shadow maps (LGT-19) on whatever adapter is present (lavapipe in CI):
//! the sun's cascades and the spot and point maps switch GPU scene instances to their impostors
//! at the distance and with the band geometry's instance cull uses, measured from the view's
//! camera. Numbers, no goldens. Each test returns early without an adapter that runs the GPU
//! cull.

use euc_geometry::{
    BatchTransform, CullingFeature, ImpostorFeature, Impostors, InstanceBatch, InstanceCullData,
    InstanceCulling,
};
use euc_geometry_build::impostor::{
    BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
};
use euc_geometry_format::impostor::{Impostor, ImpostorLayout};
use euc_lighting::shadow::{
    cascade_splits, fit_cascades, point_shadow, split_near, spot_shadow, ShadowMap,
};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    LightingStats, CASCADE_SHADOWS, LOCAL_SHADOWS,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameInput, GeometryId, Mat4Ext, MaterialId, MeshData, Projection, Renderer, RendererDesc,
    View, ViewId, FLAG_CAST_SHADOW,
};
use euc_rhi::Device;

const SIZE: u32 = 64;
/// The impostor distance of every slab.
const SWITCH_M: f32 = 30.0;
/// `lighting.shadow`'s pullback behind each cascade (`feature.rs`).
const PULLBACK_M: f32 = 100.0;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// A box of `half` extents with flat faces, as geometry's impostor tests bake.
fn slab(half: [f32; 3]) -> MeshData {
    let mut mesh = MeshData::default();
    let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ];
    for (n, u, v) in faces {
        let base = mesh.positions.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = [0, 1, 2].map(|i| (n[i] + u[i] * a + v[i] * b) * half[i]);
            mesh.positions.push(p);
            mesh.normals.push(n);
        }
        mesh.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    mesh
}

fn bake(mesh: &MeshData) -> Impostor {
    let sections = [BakeSection {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: 0,
    }];
    let bake_mesh = BakeMesh {
        positions: &mesh.positions,
        normals: &mesh.normals,
        indices: &mesh.indices,
        sections: &sections,
        ..BakeMesh::default()
    };
    let material = BakeMaterial {
        base_color: [0.8, 0.8, 0.8, 1.0],
        roughness: 0.6,
        ..BakeMaterial::default()
    };
    let settings = ImpostorSettings {
        layout: ImpostorLayout::Sphere,
        frames: 16,
        atlas_px: 1024,
        ..ImpostorSettings::default()
    };
    let bake = ImpostorBake::new(&bake_mesh, &[material], &settings).unwrap();
    let frames = (0..bake.frame_count())
        .map(|i| bake.render_frame(i))
        .collect();
    bake.assemble(frames).unwrap().0
}

const HALF: [f32; 3] = [0.6, 1.0, 0.4];

/// The slab's bounding radius before scale.
fn radius() -> f32 {
    Vec3::new(HALF[0], HALF[1], HALF[2]).length()
}

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    impostors: Impostors,
    culling: InstanceCulling,
    geometry: GeometryId,
    impostor: euc_geometry::ImpostorId,
}

/// Geometry's culling feature (instance culling and impostors, a band of `band_m`), its
/// impostor feature, and lighting with the impostors; one baked slab with its impostor.
fn rig(band_m: f32, settings: LightingSettings) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    if !device.caps().gpu_driven() {
        return None;
    }
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let impostors = Impostors::new();
    let culling = InstanceCulling::new();
    let mut cull = CullingFeature::new()
        .with_instance_culling(culling.clone())
        .with_impostors(impostors.clone());
    cull.occlusion = false;
    cull.imposter_fade_m = band_m;
    r.add_feature(Box::new(cull)).unwrap();
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .unwrap();
    let feature = LightingFeature::new().with_impostors(impostors.clone());
    let lighting = feature.handle();
    r.add_feature(Box::new(feature)).unwrap();
    lighting.set_settings(settings);
    lighting.request_capture(&[CASCADE_SHADOWS, LOCAL_SHADOWS]);
    let mesh = slab(HALF);
    let handle = r.scene_mut().meshes_mut().upload(&device, &mesh).unwrap();
    let geometry = r.scene_mut().meshes_mut().single(handle).unwrap();
    let impostor = impostors.register(bake(&mesh)).unwrap();
    impostors
        .set_geometry_impostor(geometry, Some(impostor))
        .unwrap();
    Some(Rig {
        r,
        lighting,
        impostors,
        culling,
        geometry,
        impostor,
    })
}

fn settings(cascades: u32, distance_m: f32, resolution: u32) -> LightingSettings {
    LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        cascades,
        shadow_distance_m: distance_m,
        shadow_resolution: resolution,
        contact_shadows: false,
        ..LightingSettings::default()
    }
}

/// The sun, slanted so shadows fall to one side.
fn sun_dir() -> Vec3 {
    Vec3::new(-0.4, -1.0, -0.3).normalize_or_zero()
}

impl Rig {
    fn spawn(&mut self, transforms: &[BatchTransform], distance: f32) -> InstanceBatch {
        let data = InstanceCullData::NONE.with_impostor(distance);
        InstanceBatch::spawn(
            self.r.scene_mut(),
            self.geometry,
            MaterialId::DEFAULT,
            FLAG_CAST_SHADOW,
            transforms,
            Some((&self.culling, data)),
        )
        .unwrap()
    }

    /// Renders `view` a few frames (pipelines, then the kit and the switch) and returns the
    /// last frame's stats.
    fn render(&mut self, view: &View) -> LightingStats {
        for _ in 0..3 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(view),
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        self.lighting.stats()
    }

    /// Layer `layer` of a captured shadow array: reverse-Z depth, 0 where nothing was drawn.
    fn depth(&self, view: &View, name: &str, layer: u32) -> Vec<f32> {
        self.lighting
            .read_capture_layer(self.r.device(), view.id, name, layer)
            .expect("capture")
            .to_f32()
            .expect("depth texels")
            .iter()
            .map(|t| t[0])
            .collect()
    }
}

/// A camera at 2 m looking down -Z.
fn camera() -> View {
    View::perspective(ViewId(0), at(0.0, 2.0, 0.0), 1.0, SIZE, SIZE).looking_at(at(0.0, 2.0, -1.0))
}

/// 24 slabs ahead of the camera, 3 m apart from 4 m out, each turned and scaled its own way.
fn slab_row() -> Vec<BatchTransform> {
    (0..24)
        .map(|i| BatchTransform {
            position: at(
                if i % 2 == 0 { -1.2 } else { 1.2 },
                1.0,
                -4.0 - 3.0 * i as f64,
            ),
            rotation: Quat::from_axis_angle(Vec3::new(0.1, 1.0, 0.2), i as f32 * 0.9),
            scale: Vec3::new(1.0, 1.1, 0.9) * (0.9 + (i % 3) as f32 * 0.1),
        })
        .collect()
}

/// What `maps` cast of `row` from `eye` with a band of `band_m`: (meshes, fading meshes,
/// impostors) summed over the maps, each map counting what its frustum holds. The CPU twin,
/// from geometry's `InstanceCullData`.
fn twin(row: &[BatchTransform], maps: &[ShadowMap], eye: Vec3, band_m: f32) -> (u32, u32, u32) {
    let data = InstanceCullData::NONE.with_impostor(SWITCH_M);
    let (mut meshes, mut fading, mut impostors) = (0, 0, 0);
    for map in maps {
        let planes = map.view_proj.frustum_planes();
        for t in row {
            let c = t.position.relative_to(WorldPos::ORIGIN);
            let r = radius() * t.scale.x.max(t.scale.y).max(t.scale.z);
            if planes
                .iter()
                .any(|q| q[0] * c.x + q[1] * c.y + q[2] * c.z + q[3] < -r)
            {
                continue;
            }
            let d = (c - eye).length();
            let fade = data.fade(d, band_m);
            meshes += u32::from(data.draws_mesh(d) || fade != 0);
            fading += u32::from(fade != 0);
            impostors += u32::from(data.draws_impostor(d));
        }
    }
    (meshes, fading, impostors)
}

/// The cascades lighting fits for `view` with `settings`, as `build_view` does.
fn cascades_of(view: &View, settings: &LightingSettings) -> Vec<ShadowMap> {
    let near = match view.projection {
        Projection::Perspective { near, .. } | Projection::Orthographic { near, .. } => near,
    };
    let distance = settings.shadow_distance_m.max(near * 2.0);
    let splits = cascade_splits(split_near(near, distance), distance, settings.cascades);
    fit_cascades(
        view,
        WorldPos::ORIGIN,
        sun_dir(),
        &splits,
        near,
        settings.shadow_resolution,
        PULLBACK_M,
    )
}

#[test]
fn cascades_switch_casters_at_the_impostor_distance() {
    for band_m in [8.0, 0.0] {
        let settings = settings(2, 120.0, 512);
        let Some(mut rig) = rig(band_m, settings) else {
            return;
        };
        rig.lighting
            .set_light(1, LightDesc::directional(sun_dir(), 20_000.0));
        let row = slab_row();
        rig.spawn(&row, SWITCH_M);
        let view = camera();
        let stats = rig.render(&view);
        let maps = cascades_of(&view, &settings);
        assert_eq!(stats.cascades, 2);
        let eye = view.position.relative_to(WorldPos::ORIGIN);
        let (meshes, fading, impostors) = twin(&row, &maps, eye, band_m);
        eprintln!(
            "band {band_m} m: {meshes} meshes ({fading} fading) and {impostors} impostors over \
             two cascades; lighting: {} impostors, {} fading, {} draws",
            stats.shadow_impostors, stats.shadow_fading, stats.shadow_draws
        );
        assert!(impostors > 10 && meshes > 10, "the row spans the switch");
        assert_eq!(stats.shadow_meshes, meshes);
        assert_eq!(stats.shadow_impostors, impostors);
        assert_eq!(stats.shadow_fading, fading);
        if band_m > 0.0 {
            assert!(fading > 0, "some slabs are in the band");
        }
        // The cascades are written: the near one holds meshes, the far one impostors too.
        for layer in 0..2 {
            let depth = rig.depth(&view, CASCADE_SHADOWS, layer);
            assert!(depth.iter().any(|d| *d > 0.0), "cascade {layer} is empty");
        }
        // Frames that change nothing build the switch once.
        let key = rig.impostors.caster_switch_key();
        rig.render(&view);
        assert_eq!(rig.impostors.caster_switch_key(), key);
    }
}

/// Covered texels (depth above 0) and their depths in metres along the light.
fn coverage(depth: &[f32], depth_m: f32) -> Vec<Option<f32>> {
    depth
        .iter()
        .map(|d| (*d > 0.0).then(|| (1.0 - d) * depth_m))
        .collect()
}

/// One slab 40 m out, half as large again, under the sun in one cascade 48 m long at 2048
/// texels, cast as its mesh (`impostor` false: its geometry has no impostor) or its impostor.
/// Returns its texels.
fn far_slab(impostor: bool) -> Option<(Vec<Option<f32>>, ShadowMap)> {
    let settings = settings(1, 48.0, 2048);
    let mut rig = rig(0.0, settings)?;
    rig.lighting
        .set_light(1, LightDesc::directional(sun_dir(), 20_000.0));
    if !impostor {
        rig.impostors
            .set_geometry_impostor(rig.geometry, None)
            .unwrap();
    }
    let t = BatchTransform {
        position: at(0.5, 1.0, -40.0),
        rotation: Quat::from_axis_angle(Vec3::Y, 0.6),
        scale: Vec3::new(1.5, 1.5, 1.5),
    };
    rig.spawn(&[t], SWITCH_M);
    let view = camera();
    let stats = rig.render(&view);
    assert_eq!(stats.shadow_impostors, u32::from(impostor));
    assert_eq!(stats.shadow_meshes, u32::from(!impostor));
    let map = cascades_of(&view, &settings).remove(0);
    let texels = coverage(&rig.depth(&view, CASCADE_SHADOWS, 0), map.depth_m);
    let _ = rig.impostor;
    Some((texels, map))
}

#[test]
fn a_far_casters_impostor_shadow_covers_its_mesh_shadow() {
    let Some((mesh, map)) = far_slab(false) else {
        return;
    };
    let Some((impostor, _)) = far_slab(true) else {
        return;
    };
    let (mut both, mut either, mut sum, mut nearer) = (0usize, 0usize, 0.0f32, 0usize);
    for (m, i) in mesh.iter().zip(&impostor) {
        if m.is_some() || i.is_some() {
            either += 1;
        }
        if let (Some(m), Some(i)) = (m, i) {
            both += 1;
            sum += i - m;
            if i - m < -map.texel_m {
                nearer += 1;
            }
        }
    }
    let iou = both as f32 / either.max(1) as f32;
    let mean = sum / both.max(1) as f32;
    let mesh_texels = mesh.iter().flatten().count();
    let impostor_texels = impostor.iter().flatten().count();
    let texels = mean / map.texel_m;
    eprintln!(
        "far slab in a {:.1} cm cascade: {mesh_texels} mesh and {impostor_texels} impostor \
         texels, IoU {iou:.3}, the impostor {:.1} cm ({texels:.2} texels) further from the sun \
         on average, nearer by over a texel on {nearer} of {both}",
        map.texel_m * 100.0,
        mean * 100.0,
    );
    assert!(
        mesh_texels > 1000,
        "the slab covers enough texels to compare"
    );
    // GEOM-22's bounds for the same comparison in a shadow view; the bias is in texels.
    assert!(iou > 0.95, "IoU {iou}");
    assert!(
        texels > -0.5 && texels < 3.0,
        "mean depth difference {texels} texels"
    );
    assert!(
        (nearer as f32) < 0.05 * both as f32,
        "{nearer} of {both} nearer"
    );
}

/// The slab of [`far_slab`] in a spot light's map (perspective, 1024 texels, about 4 cm at the
/// slab) from 30 m above and beside it: each texel's distance from the light, `None` where
/// nothing was drawn, and the map.
fn spot_slab(impostor: bool) -> Option<(Vec<Option<f32>>, ShadowMap)> {
    let settings = LightingSettings {
        local_resolution: 1024,
        ..settings(0, 48.0, 512)
    };
    let mut rig = rig(0.0, settings)?;
    let target = Vec3::new(0.5, 1.0, -40.0);
    let light = target + Vec3::new(6.0, 30.0, 4.0);
    let pos = at(light.x as f64, light.y as f64, light.z as f64);
    let (outer, range) = (0.5, 60.0);
    let spot = LightDesc::spot(pos, target - light, 1.0e5, range, 0.3, outer).with_shadows(true);
    rig.lighting.set_light(7, spot);
    if !impostor {
        rig.impostors
            .set_geometry_impostor(rig.geometry, None)
            .unwrap();
    }
    let t = BatchTransform {
        position: at(target.x as f64, target.y as f64, target.z as f64),
        rotation: Quat::from_axis_angle(Vec3::Y, 0.6),
        scale: Vec3::new(1.5, 1.5, 1.5),
    };
    rig.spawn(&[t], SWITCH_M);
    let view = camera();
    let stats = rig.render(&view);
    assert_eq!(stats.local_shadow_layers, 1);
    assert_eq!(stats.shadow_impostors, u32::from(impostor));
    let map = spot_shadow(pos, WorldPos::ORIGIN, target - light, outer, range, 1024);
    let inverse = map.view_proj.inverse().expect("invertible");
    let depth = rig.depth(&view, LOCAL_SHADOWS, 0);
    let distances = depth
        .iter()
        .enumerate()
        .map(|(i, d)| {
            (*d > 0.0).then(|| {
                let (x, y) = ((i % 1024) as f32 + 0.5, (i / 1024) as f32 + 0.5);
                let ndc = Vec3::new(x / 512.0 - 1.0, 1.0 - y / 512.0, *d);
                (inverse.project_point(ndc) - light).length()
            })
        })
        .collect();
    Some((distances, map))
}

#[test]
fn a_far_casters_impostor_shadow_in_a_spot_map() {
    // A perspective map's texels grow with distance from the light: the impostor's bias is in
    // them, so it lies just behind its mesh from the light, as in the cascades.
    let Some((mesh, map)) = spot_slab(false) else {
        return;
    };
    let Some((impostor, _)) = spot_slab(true) else {
        return;
    };
    let (mut both, mut either, mut sum, mut nearer) = (0usize, 0usize, 0.0f32, 0usize);
    for (m, i) in mesh.iter().zip(&impostor) {
        either += usize::from(m.is_some() || i.is_some());
        if let (Some(m), Some(i)) = (m, i) {
            both += 1;
            let texel = map.texel_m * m;
            sum += (i - m) / texel;
            nearer += usize::from(i - m < -texel);
        }
    }
    let iou = both as f32 / either.max(1) as f32;
    let mean = sum / both.max(1) as f32;
    eprintln!(
        "far slab in a spot map: {} mesh texels, IoU {iou:.3}, the impostor {mean:.2} texels \
         further from the light on average, nearer by over a texel on {nearer} of {both}",
        mesh.iter().flatten().count()
    );
    assert!(both > 1000, "the slab covers enough texels to compare");
    assert!(iou > 0.95, "IoU {iou}");
    // Measured on lavapipe: 1.8 texels behind, nearer on 12.5%; with the bias in texels at one
    // metre (before LGT-19), 3.7 texels in front and nearer on 30%.
    assert!(
        mean > 0.0 && mean < 3.0,
        "mean depth difference {mean} texels"
    );
    assert!(
        (nearer as f32) < 0.15 * both as f32,
        "{nearer} of {both} nearer"
    );
}

#[test]
fn local_maps_switch_too() {
    let settings = LightingSettings {
        local_resolution: 256,
        ..settings(0, 100.0, 512)
    };
    let row = slab_row();
    let view = camera();
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    // A spot high over the middle of the row, and a point light beside it.
    let spot_pos = at(0.0, 40.0, -40.0);
    let down = Vec3::new(0.0, -1.0, 0.0);
    let spot = LightDesc::spot(spot_pos, down, 1.0e6, 120.0, 0.6, 0.9).with_shadows(true);
    let lamp_pos = at(3.0, 3.0, -30.0);
    let lamp = LightDesc::point(lamp_pos, 1.0e5, 60.0).with_shadows(true);
    for (light, maps) in [
        (
            spot,
            vec![spot_shadow(
                spot_pos,
                WorldPos::ORIGIN,
                down,
                0.9,
                120.0,
                256,
            )],
        ),
        (
            lamp,
            point_shadow(lamp_pos, WorldPos::ORIGIN, 60.0, 256).to_vec(),
        ),
    ] {
        let Some(mut rig) = rig(8.0, settings) else {
            return;
        };
        rig.lighting.set_light(7, light);
        rig.spawn(&row, SWITCH_M);
        let stats = rig.render(&view);
        assert_eq!(stats.local_shadow_layers, maps.len() as u32);
        let (meshes, fading, impostors) = twin(&row, &maps, eye, 8.0);
        eprintln!(
            "{} map(s): {meshes} meshes ({fading} fading), {impostors} impostors; lighting: {} \
             impostors, {} fading",
            maps.len(),
            stats.shadow_impostors,
            stats.shadow_fading
        );
        assert!(impostors > 0 && meshes > 0);
        assert_eq!(stats.shadow_meshes, meshes);
        assert_eq!(stats.shadow_impostors, impostors);
        assert_eq!(stats.shadow_fading, fading);
        let written = (0..maps.len() as u32)
            .filter(|l| rig.depth(&view, LOCAL_SHADOWS, *l).iter().any(|d| *d > 0.0))
            .count();
        assert!(written > 0, "the local maps are written");
    }
}

/// One slab `past_m` beyond its impostor distance in one 1024-texel cascade: its texels with
/// a band of `band_m`, cast as its mesh alone when `mesh_only`.
fn band_slab(past_m: f32, band_m: f32, mesh_only: bool) -> Option<(Vec<f32>, LightingStats)> {
    let settings = settings(1, 48.0, 1024);
    let mut rig = rig(band_m, settings)?;
    rig.lighting
        .set_light(1, LightDesc::directional(sun_dir(), 20_000.0));
    if mesh_only {
        rig.impostors
            .set_geometry_impostor(rig.geometry, None)
            .unwrap();
    }
    let view = camera();
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    // Straight ahead, so its distance is its bounds' centre's.
    let centre = Vec3::new(0.0, 2.0, -(SWITCH_M + past_m));
    let t = BatchTransform {
        position: at(centre.x as f64, centre.y as f64, centre.z as f64),
        rotation: Quat::from_axis_angle(Vec3::Y, 0.6),
        scale: Vec3::ONE,
    };
    assert!(((centre - eye).length() - SWITCH_M - past_m).abs() < 1e-3);
    rig.spawn(&[t], SWITCH_M);
    let stats = rig.render(&view);
    Some((rig.depth(&view, CASCADE_SHADOWS, 0), stats))
}

#[test]
fn the_band_splits_the_shadow() {
    let band = 8.0;
    for past in [1.0f32, 4.0, 7.0] {
        let fade = InstanceCullData::NONE
            .with_impostor(SWITCH_M)
            .fade(SWITCH_M + past, band);
        let Some((mesh, _)) = band_slab(past, band, true) else {
            return;
        };
        let Some((impostor, _)) = band_slab(past, 0.0, false) else {
            return;
        };
        let Some((fading, stats)) = band_slab(past, band, false) else {
            return;
        };
        assert_eq!((stats.shadow_fading, stats.shadow_impostors), (1, 1));
        let (mut gaps, mut neither, mut differ, mut kept) = (0, 0, 0, 0);
        for ((m, i), f) in mesh.iter().zip(&impostor).zip(&fading) {
            if *m > 0.0 && *i > 0.0 && *f == 0.0 {
                gaps += 1;
            }
            if *f > 0.0 && f.to_bits() != m.to_bits() && f.to_bits() != i.to_bits() {
                neither += 1;
            }
            if *m > 0.0 && *i > 0.0 && m.to_bits() != i.to_bits() {
                differ += 1;
                kept += usize::from(f.to_bits() == m.to_bits());
            }
        }
        let share = kept as f32 / differ.max(1) as f32;
        let want = 1.0 - fade as f32 / 16.0;
        eprintln!(
            "{past} m into the band (fade {fade}): {gaps} gaps, {neither} texels of neither, the \
             mesh keeps {share:.3} of {differ} (want {want:.3})"
        );
        assert!(differ > 200, "enough texels differ: {differ}");
        assert_eq!(gaps, 0, "no texel both cover is left empty");
        assert_eq!(
            neither, 0,
            "every texel holds the mesh's or the impostor's depth"
        );
        assert!((share - want).abs() < 0.08, "share {share}, want {want}");
    }
}

#[test]
fn without_impostors_the_maps_are_unchanged() {
    // Lighting without impostors, then with them while no instance switches, then with an
    // instance that would switch but `geo.imposters` off: the same maps, bit for bit.
    let row = slab_row();
    let view = camera();
    let spot_pos = at(0.0, 40.0, -40.0);
    let spot = LightDesc::spot(spot_pos, Vec3::new(0.0, -1.0, 0.0), 1.0e6, 120.0, 0.6, 0.9)
        .with_shadows(true);
    let settings = settings(2, 120.0, 512);
    let maps = |rig: &mut Rig| {
        rig.lighting
            .set_light(1, LightDesc::directional(sun_dir(), 20_000.0));
        rig.lighting.set_light(7, spot);
        let stats = rig.render(&view);
        assert_eq!((stats.shadow_impostors, stats.shadow_fading), (0, 0));
        [
            rig.depth(&view, CASCADE_SHADOWS, 0),
            rig.depth(&view, CASCADE_SHADOWS, 1),
            rig.depth(&view, LOCAL_SHADOWS, 0),
        ]
    };
    let Some(mut plain) = rig(8.0, settings) else {
        return;
    };
    // No impostor map at all, and instances with no impostor distance.
    plain
        .impostors
        .set_geometry_impostor(plain.geometry, None)
        .unwrap();
    plain.spawn(&row, 0.0);
    let base = maps(&mut plain);
    assert!(base.iter().all(|m| m.iter().any(|d| *d > 0.0)));

    let Some(mut none_switch) = rig(8.0, settings) else {
        return;
    };
    none_switch.spawn(&row, 0.0);
    assert_eq!(maps(&mut none_switch), base);

    let Some(mut off) = rig(8.0, settings) else {
        return;
    };
    off.r.apply_settings(&|key| {
        (key == euc_geometry::IMPOSTERS).then_some(SettingValue::Bool(false))
    });
    off.spawn(&row, SWITCH_M);
    assert_eq!(maps(&mut off), base);
}

#[test]
fn an_orthographic_view_casts_meshes() {
    let settings = settings(1, 120.0, 512);
    let Some(mut rig) = rig(8.0, settings) else {
        return;
    };
    rig.lighting
        .set_light(1, LightDesc::directional(sun_dir(), 20_000.0));
    rig.spawn(&slab_row(), SWITCH_M);
    let mut view = camera();
    view.projection = Projection::Orthographic {
        height: 40.0,
        near: 0.1,
        far: 200.0,
    };
    let stats = rig.render(&view);
    assert!(stats.shadow_draws > 0);
    assert_eq!((stats.shadow_impostors, stats.shadow_fading), (0, 0));
}
