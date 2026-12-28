//! WPART-27: the HLOD proxy render feature over a real `HlodRuntime`, streaming proxies the
//! cook (`euc_world_cook::build_hlod`) built from a generated city of boxes and spheres.
//!
//! Numbers that hold on every machine: the drawn opacity between ticks, which proxies are in
//! the table and which draw, impostors placed as their assets arrive, a mesh that does not
//! decode. On the GPU (lavapipe in CI; each test returns early without an adapter): a proxy
//! against the meshes it stands for, the fade, the setting, and the module spec's golden
//! screenshots, held on a software driver only.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_WORLD_BLESS=1 cargo test -p euc_world_render --test hlod` and review the PNGs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_asset_db::AssetId;
use euc_asset_pipeline::{
    cook_texture, decode_cooked_mesh, Compression, CookedTexture, MeshIr, Pixels, TextureIr,
    TextureUsage,
};
use euc_geometry::{ImpostorFeature, Impostors};
use euc_lighting::{LightingFeature, LightingHandle};
use euc_math::{Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, InstanceId, Mat4Ext, MaterialId, MaterialParams,
    MeshData, Renderer, RendererDesc, View, ViewId, GBUFFER_ALBEDO, GBUFFER_EMISSIVE,
    GBUFFER_NORMAL,
};
use euc_rhi::Device;
use euc_verify::image::{flip, Image, DEFAULT_PPD};
use euc_world::{hlod_origin, CellId, CellState, HlodAtlas};
use euc_world_render::{
    drawn_opacity, interpolate_opacity, HlodAssets, HlodFeature, HlodProxies, NoHlodAssets,
    ProxyMesh, HLOD_ATLAS_LEVELS, HLOD_DRAW,
};

mod common;
use common::*;

// ----- numbers on every machine -----

#[test]
fn opacities_between_values_are_interpolated_and_clamped() {
    assert_eq!(interpolate_opacity(0.0, 1.0, 0.25), 0.25);
    assert_eq!(interpolate_opacity(0.5, 0.25, 0.5), 0.375);
    assert_eq!(interpolate_opacity(1.0, 0.0, 1.0), 0.0);
    assert_eq!(interpolate_opacity(f32::NAN, 2.0, 0.5), 0.5);
    assert_eq!(interpolate_opacity(0.0, 1.0, f32::INFINITY), 0.0);
    // A proxy fully in at the last tick is drawn whole; otherwise as interpolated.
    assert_eq!(drawn_opacity(0.875, 1.0, 0.0), 1.0);
    assert_eq!(drawn_opacity(1.0, 0.875, 0.5), 0.9375);
    assert_eq!(drawn_opacity(0.0, 0.5, 0.5), 0.25);
}

#[test]
fn the_drawn_opacity_is_the_runtimes_interpolated_between_ticks() {
    let city = city(4, false);
    let mut stream = Stream::new(&city, 200.0, &[(1, f32::INFINITY)]);
    let proxies = HlodProxies::new(Impostors::new());
    let mut assets = NoHlodAssets;
    // Far off: the level 1 proxies fade in.
    let far = [player(5_000.0, 0.0)];
    let mut previous: BTreeMap<CellId, f32> = BTreeMap::new();
    let mut check = |stream: &Stream, previous: &mut BTreeMap<CellId, f32>| {
        proxies.sync(&stream.hlod, &stream.grid, &mut assets);
        let current = stream.opacities();
        for alpha in [0.0, 0.25, 0.5, 0.75] {
            proxies.set_alpha(alpha);
            let cells: BTreeSet<CellId> = previous.keys().chain(current.keys()).copied().collect();
            for cell in cells {
                let a = previous.get(&cell).copied().unwrap_or(0.0);
                let b = current.get(&cell).copied().unwrap_or(0.0);
                // Interpolated, but whole once fully in at the last tick (WPART-31).
                let want = drawn_opacity(a, b, alpha);
                assert_eq!(
                    want,
                    if b >= 1.0 {
                        1.0
                    } else {
                        interpolate_opacity(a, b, alpha)
                    }
                );
                assert_eq!(proxies.drawn_opacity(cell), want, "{cell} at {alpha}");
            }
        }
        *previous = current;
    };
    let mut seen_partial = false;
    for _ in 0..20 {
        stream.step(&far);
        check(&stream, &mut previous);
        seen_partial |= previous.values().any(|o| *o > 0.0 && *o < 1.0);
    }
    assert!(seen_partial, "the proxies faded in over ticks");
    let shown: BTreeSet<CellId> = previous.keys().copied().collect();
    assert_eq!(
        shown.len(),
        4,
        "the four level 1 proxies of a 4 x 4 leaf city"
    );
    assert!(previous.values().all(|o| *o == 1.0));
    assert_eq!(proxies.cells(), shown.iter().copied().collect::<Vec<_>>());
    // Into the city: the content goes live and the proxies fade out, then leave the table one
    // tick after they leave `shown()`.
    let near = [player(256.0, 256.0)];
    let mut gone_from_runtime = None;
    for _ in 0..60 {
        stream.step(&near);
        let before = proxies.proxy_count();
        check(&stream, &mut previous);
        if stream.hlod.shown().is_empty() && gone_from_runtime.is_none() {
            gone_from_runtime = Some(stream.tick);
            // The tick it leaves: still in the table at 0 and fading between ticks.
            assert!(proxies.proxy_count() > 0 || before == 0);
        }
    }
    assert!(gone_from_runtime.is_some(), "every proxy gave way");
    assert_eq!(proxies.proxy_count(), 0);
    let counters = proxies.counters();
    assert_eq!(counters.dropped, 4);
    assert_eq!(counters.meshes, 4);
    assert_eq!(counters.mesh_failures, 0);
}

#[test]
fn a_proxys_impostors_are_placed_when_their_asset_arrives_and_leave_with_it() {
    let city = city(4, true);
    let mut stream = Stream::new(&city, 200.0, &[(2, f32::INFINITY)]);
    let impostors = Impostors::new();
    let tree = impostors.register(tree_impostor()).unwrap();
    let proxies = HlodProxies::new(impostors.clone());
    let mut assets = CityAssets {
        tree: Some(tree),
        ready: false,
        asked: 0,
    };
    let far = [player(5_000.0, 0.0)];
    for _ in 0..4 {
        stream.step(&far);
        proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    }
    let cells = proxies.cells();
    assert_eq!(cells.len(), 1, "one level 2 proxy over the city");
    let trees = stream.hlod.desc(cells[0]).unwrap().impostors.len();
    assert_eq!(
        trees, 16,
        "one tree in each leaf cell, drawn as an impostor"
    );
    assert_eq!(impostors.placement_count(), 0);
    assert_eq!(proxies.counters().impostors_waiting, 16);
    assert!(assets.asked >= 16 * 3, "asked again each tick");
    // The asset arrives: the placements are set, at the proxy's opacity.
    assets.ready = true;
    stream.step(&far);
    proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    assert_eq!(impostors.placement_count(), 16);
    assert_eq!(proxies.counters().impostors_waiting, 0);
    assert_eq!(proxies.counters().impostors_placed, 16);
    let asked = assets.asked;
    stream.step(&far);
    proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    assert_eq!(assets.asked, asked, "not asked again once placed");
    // The proxy's mesh holds the houses alone.
    assert!(proxies.has_mesh(cells[0]));
    // Into the city: the proxy goes, and its impostor group with it.
    let near = [player(256.0, 256.0)];
    for _ in 0..60 {
        stream.step(&near);
        proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    }
    assert_eq!(proxies.proxy_count(), 0);
    assert_eq!(impostors.placement_count(), 0);
}

#[test]
fn a_proxy_mesh_that_does_not_decode_is_drawn_as_its_impostors_alone() {
    let city = city(4, true);
    let mut stream = Stream::new(&city, 200.0, &[(2, f32::INFINITY)]);
    // Every proxy mesh read gives bytes that are not a cooked mesh.
    for proxy in &city.build.proxies {
        if !proxy.mesh.is_empty() {
            stream.io.insert(proxy.mesh_id, 0, vec![0xAB; 64]);
        }
    }
    let impostors = Impostors::new();
    let tree = impostors.register(tree_impostor()).unwrap();
    let proxies = HlodProxies::new(impostors.clone());
    let mut assets = CityAssets {
        tree: Some(tree),
        ready: true,
        asked: 0,
    };
    for _ in 0..4 {
        stream.step(&[player(5_000.0, 0.0)]);
        proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    }
    let cells = proxies.cells();
    assert_eq!(cells.len(), 1);
    assert!(!proxies.has_mesh(cells[0]));
    assert_eq!(proxies.counters().mesh_failures, 1);
    assert_eq!(impostors.placement_count(), 16);
}

/// Streams `city`'s level 1 proxies in from far off and syncs `proxies` with them.
fn level_1(city: &City, proxies: &HlodProxies) -> Stream {
    let mut stream = Stream::new(city, 50.0, &[(1, f32::INFINITY)]);
    for _ in 0..12 {
        stream.step(&[player(5_000.0, 0.0)]);
        proxies.sync(&stream.hlod, &stream.grid, &mut NoHlodAssets);
    }
    proxies.set_alpha(1.0);
    stream
}

#[test]
fn an_atlas_is_decoded_once_with_its_proxys_mesh() {
    let city = city_with(4, false, SMALL_ATLAS_PX, &city_materials());
    let proxies = HlodProxies::new(Impostors::new());
    let mut stream = level_1(&city, &proxies);
    let counters = proxies.counters();
    assert_eq!(proxies.proxy_count(), 4);
    assert_eq!((counters.meshes, counters.atlases), (4, 4));
    assert_eq!((counters.mesh_failures, counters.atlas_failures), (0, 0));
    // The decoded mesh has a place in the atlas for every vertex.
    let proxy = city.build.proxy(proxies.cells()[0]).unwrap();
    let mesh = ProxyMesh::decode(&proxy.mesh, &proxy.desc, &NoHlodAssets).unwrap();
    assert_eq!(mesh.uv0.len(), mesh.vertices.len());
    assert_eq!(mesh.uv0, decode_cooked_mesh(&proxy.mesh).unwrap().uv0);
    assert_eq!(mesh.submeshes.len(), 1);
    stream.step(&[player(5_000.0, 0.0)]);
    proxies.sync(&stream.hlod, &stream.grid, &mut NoHlodAssets);
    assert_eq!(proxies.counters(), counters, "not decoded again");
    // Without atlases none is looked for.
    let plain = HlodProxies::new(Impostors::new());
    level_1(&self::city(4, false), &plain);
    let counters = plain.counters();
    assert_eq!(
        (counters.meshes, counters.atlases, counters.atlas_failures),
        (4, 0, 0)
    );
}

#[test]
fn the_drawn_levels_are_what_the_cooks_padding_keeps_apart() {
    assert_eq!(
        1u32 << (HLOD_ATLAS_LEVELS - 1),
        euc_world_cook::HLOD_ATLAS_PADDING_PX
    );
}

/// `atlas` with its container still good, so the runtime takes it, and each kind of texture the
/// feature must refuse.
fn unusable_atlases(atlas: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    let good = HlodAtlas::parse(atlas).unwrap();
    let albedo = CookedTexture::decode(good.albedo).unwrap();
    let with = |texture: &CookedTexture| {
        let bytes = texture.encode();
        HlodAtlas {
            albedo: &bytes,
            ..good
        }
        .encode()
    };
    let half = CookedTexture {
        width: albedo.width / 2,
        height: albedo.height / 2,
        mips: albedo.mips[1..].to_vec(),
        ..albedo.clone()
    };
    // As far as its side goes, and one more.
    let mut mips = albedo.mips.clone();
    let last = albedo.width.trailing_zeros() as usize + 1;
    while mips.len() <= last {
        let level = mips.len() as u32;
        let blocks = (albedo.width >> level).max(1).div_ceil(4);
        mips.push(vec![0; (blocks * blocks * 16) as usize]);
    }
    let deep = CookedTexture {
        mips,
        ..albedo.clone()
    };
    vec![
        (
            "a texture that does not decode",
            HlodAtlas {
                orm: b"MTEX and nothing else",
                ..good
            }
            .encode(),
        ),
        ("a texture of another side", with(&half)),
        (
            "a linear texture where colour belongs",
            HlodAtlas {
                albedo: good.normal,
                ..good
            }
            .encode(),
        ),
        ("a texture with a level more than its side has", with(&deep)),
    ]
}

#[test]
fn an_atlas_that_cannot_be_used_is_counted_and_its_proxy_keeps_its_mesh() {
    let mut city = city_with(2, false, SMALL_ATLAS_PX, &city_materials());
    let level_1_proxy = city
        .build
        .proxies
        .iter()
        .position(|p| p.cell.level() == 1)
        .unwrap();
    for (what, atlas) in unusable_atlases(&city.build.proxies[level_1_proxy].atlas) {
        city.build.proxies[level_1_proxy].atlas = atlas;
        let proxies = HlodProxies::new(Impostors::new());
        level_1(&city, &proxies);
        let counters = proxies.counters();
        assert_eq!(
            (counters.meshes, counters.atlases, counters.atlas_failures),
            (1, 0, 1),
            "{what}"
        );
        assert!(proxies.has_mesh(proxies.cells()[0]), "{what}");
    }
}

// ----- on the GPU -----

const W: u32 = 128;
const H: u32 = 96;

struct Rig {
    r: Renderer,
    proxies: HlodProxies,
    impostors: Impostors,
    materials: BTreeMap<AssetId, MaterialId>,
    /// The house's walls and its roof, its two submeshes.
    house: [GeometryId; 2],
    tree: GeometryId,
}

fn rig() -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let impostors = Impostors::new();
    let proxies = HlodProxies::new(impostors.clone());
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .unwrap();
    r.add_feature(Box::new(HlodFeature::new(proxies.clone())))
        .unwrap();
    let materials = BTreeMap::from([
        (WALLS, r.scene_mut().add_material(walls())),
        (ROOF, r.scene_mut().add_material(roof())),
        (LEAVES, r.scene_mut().add_material(leaves())),
    ]);
    let mut upload = |mesh: &MeshIr| {
        let device = r.device().clone();
        let meshes = r.scene_mut().meshes_mut();
        let handle = meshes.upload(&device, &to_mesh_data(mesh)).unwrap();
        meshes.single(handle).unwrap()
    };
    let whole = house_mesh([6.0, 5.0, 6.0]);
    let part = |range: std::ops::Range<usize>| {
        let mut mesh = whole.clone();
        mesh.indices = whole.indices[range].to_vec();
        mesh.submeshes.clear();
        mesh
    };
    let house = [upload(&part(0..30)), upload(&part(30..36))];
    let tree = upload(&tree_mesh(6.0, 12));
    Some(Rig {
        r,
        proxies,
        impostors,
        materials,
        house,
        tree,
    })
}

impl Rig {
    fn image(&mut self, view: &View) -> Vec<u8> {
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(view),
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        self.r.capture(view.id).unwrap().to_rgba8().unwrap()
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters(HlodFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| v)
    }

    /// The city's objects in `cells` as GPU scene instances, a house as its walls and its
    /// roof. Returns them.
    fn spawn_content(&mut self, city: &City, cells: &BTreeSet<CellId>) -> Vec<InstanceId> {
        let mut ids = Vec::new();
        for s in city.sources.iter().filter(|s| cells.contains(&s.cell)) {
            let parts = if s.mesh == HOUSE {
                vec![
                    (self.house[0], self.materials[&WALLS]),
                    (self.house[1], self.materials[&ROOF]),
                ]
            } else {
                vec![(self.tree, self.materials[&LEAVES])]
            };
            for (geometry, material) in parts {
                let mut desc = InstanceDesc::new(geometry, s.position);
                desc.rotation = s.rotation;
                desc.scale = s.scale;
                desc.material = material;
                ids.push(self.r.scene_mut().spawn(desc).unwrap());
            }
        }
        ids
    }
}

/// Pixels that differ from `background`.
fn covered(image: &[u8], background: &[u8]) -> Vec<bool> {
    image
        .as_chunks::<4>()
        .0
        .iter()
        .zip(background.as_chunks::<4>().0)
        .map(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 2))
        .collect()
}

fn count(image: &[u8], background: &[u8]) -> usize {
    covered(image, background).iter().filter(|c| **c).count()
}

/// Assets whose roof is the walls' material, so a proxy compares with one-material instances.
struct WallsOnly;

impl HlodAssets for WallsOnly {
    fn material(&self, _material: AssetId) -> MaterialParams {
        walls()
    }
}

/// A camera south of a 2 x 2 leaf city looking north into it.
fn street_view() -> View {
    View::perspective(ViewId(0), at(128.0, 40.0, 420.0), 0.9, W, H)
        .looking_at(at(128.0, 10.0, 128.0))
}

#[test]
fn a_proxy_is_lit_like_the_meshes_it_stands_for() {
    let Some((iou, mean)) = against_its_meshes(&city(2, false)) else {
        return;
    };
    assert!(iou >= 0.9, "IoU {iou}");
    assert!(mean <= 6.0, "mean difference {mean}");
}

/// WPART-42: the same with the materials baked into the proxy's atlas.
#[test]
fn an_atlas_proxy_is_lit_like_the_meshes_it_stands_for() {
    let city = city_with(2, false, ATLAS_PX, &city_materials());
    let Some((iou, mean)) = against_its_meshes(&city) else {
        return;
    };
    assert!(iou >= 0.9995, "IoU {iou}");
    assert!(mean <= 2.0, "mean difference {mean}");
}

/// WPART-45: and with the thinnest padding, and so one level, which 192 charts get at 64 texels a
/// side.
#[test]
fn a_crowded_atlas_proxy_is_lit_like_the_meshes_it_stands_for() {
    let city = crowded_city(&city_materials());
    let proxy = city.build.proxies.iter().find(|p| p.cell.level() == 1);
    let proxy = proxy.unwrap();
    assert_eq!(proxy.desc.atlas_px, CROWDED_ATLAS_PX);
    assert_eq!(proxy.stats.atlas_padding, 1, "{:?}", proxy.stats);
    let Some((iou, mean)) = against_its_meshes(&city) else {
        return;
    };
    assert!(iou >= 0.9995, "IoU {iou}");
    assert!(mean <= 2.0, "mean difference {mean}");
}

/// The level 1 proxy of `city` against the same houses drawn as scene instances: how much of
/// the pixels either covers both do, and the mean difference of a channel where both draw.
fn against_its_meshes(city: &City) -> Option<(f32, f64)> {
    let mut rig = rig()?;
    // Walls and roofs of their own materials, as two submeshes of the proxy.
    let mut assets = CityAssets {
        tree: None,
        ready: false,
        asked: 0,
    };
    let mut stream = Stream::new(city, 50.0, &[(1, f32::INFINITY)]);
    for _ in 0..12 {
        stream.step(&[player(5_000.0, 0.0)]);
        rig.proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    }
    rig.proxies.set_alpha(1.0);
    assert_eq!(rig.proxies.cells().len(), 1);
    let baked = city.build.proxies.iter().any(|p| !p.atlas.is_empty());
    assert_eq!(rig.proxies.counters().atlases, u64::from(baked));
    let view = street_view();
    let proxy = rig.image(&view);
    assert!(rig.counter("hlod.drawn") > 0);
    // The same houses as scene instances, with no proxy.
    rig.r
        .apply_settings(&|key| (key == HLOD_DRAW).then_some(SettingValue::Bool(false)));
    let background = rig.image(&view);
    let cells = city.sources.iter().map(|s| s.cell).collect();
    let ids = rig.spawn_content(city, &cells);
    let meshes = rig.image(&view);
    for id in ids {
        rig.r.scene_mut().despawn(id);
    }
    let (a, b) = (covered(&proxy, &background), covered(&meshes, &background));
    let both = a.iter().zip(&b).filter(|(x, y)| **x && **y).count();
    let either = a.iter().zip(&b).filter(|(x, y)| **x || **y).count();
    let mut diff = 0.0f64;
    for (k, (x, y)) in a.iter().zip(&b).enumerate() {
        if *x && *y {
            diff += (0..3)
                .map(|i| f64::from(proxy[k * 4 + i].abs_diff(meshes[k * 4 + i])))
                .sum::<f64>()
                / 3.0;
        }
    }
    let iou = both as f32 / either.max(1) as f32;
    let mean = diff / both.max(1) as f64;
    println!("{either} pixels, IoU {iou:.3}, mean difference {mean:.2}");
    assert!(either > 500, "{either}");
    Some((iou, mean))
}

#[test]
fn a_proxy_fades_by_screen_door_and_the_setting_turns_it_and_its_impostors_off() {
    let Some(mut rig) = rig() else {
        return;
    };
    let city = city(2, true);
    let tree = rig.impostors.register(tree_impostor()).unwrap();
    let mut assets = CityAssets {
        tree: Some(tree),
        ready: true,
        asked: 0,
    };
    let mut stream = Stream::new(&city, 50.0, &[(2, f32::INFINITY)]);
    let view = street_view();
    let background = rig.image(&view);
    for _ in 0..12 {
        stream.step(&[player(5_000.0, 0.0)]);
        rig.proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    }
    assert_eq!(rig.impostors.placement_count(), 4);
    rig.proxies.set_alpha(1.0);
    let whole = count(&rig.image(&view), &background);
    let drawn = rig.counter("hlod.drawn");
    assert!(drawn > 0);
    // A fresh stream: the proxy fades in again, and its opacity passes one half between
    // two ticks.
    let mut stream = Stream::new(&city, 50.0, &[(2, f32::INFINITY)]);
    let proxies = rig.proxies.clone();
    let mut half_at = None;
    for _ in 0..12 {
        stream.step(&[player(5_000.0, 0.0)]);
        proxies.sync(&stream.hlod, &stream.grid, &mut assets);
        let cell = proxies.cells()[0];
        for alpha in [0.0, 0.5] {
            proxies.set_alpha(alpha);
            if (proxies.drawn_opacity(cell) - 0.5).abs() < 1e-6 && half_at.is_none() {
                half_at = Some(stream.tick);
                let half = count(&rig.image(&view), &background);
                println!("whole {whole}, half {half}");
                assert!(
                    (half as f32) > whole as f32 * 0.3 && (half as f32) < whole as f32 * 0.7,
                    "{half} of {whole}"
                );
            }
        }
    }
    assert!(half_at.is_some(), "an eight-tick fade passes 0.5");
    rig.proxies.set_alpha(1.0);
    assert_eq!(count(&rig.image(&view), &background), whole);
    let applied = rig
        .r
        .apply_settings(&|key| (key == HLOD_DRAW).then_some(SettingValue::Bool(false)));
    assert!(applied.iter().any(|k| k == HLOD_DRAW));
    assert_eq!(
        count(&rig.image(&view), &background),
        0,
        "nor the impostors"
    );
    rig.r
        .apply_settings(&|key| (key == HLOD_DRAW).then_some(SettingValue::Bool(true)));
    assert_eq!(count(&rig.image(&view), &background), whole);
}

#[test]
fn only_proxies_in_the_view_draw() {
    let Some(mut rig) = rig() else {
        return;
    };
    let city = city(4, false);
    let mut stream = Stream::new(&city, 50.0, &[(1, f32::INFINITY)]);
    for _ in 0..12 {
        stream.step(&[player(5_000.0, 0.0)]);
        rig.proxies.sync(&stream.hlod, &stream.grid, &mut WallsOnly);
    }
    rig.proxies.set_alpha(1.0);
    assert_eq!(rig.proxies.cells().len(), 4);
    // From high above the centre every proxy is in view: two frames, four proxies each.
    let above = View::perspective(ViewId(0), at(256.0, 900.0, 257.0), 1.0, W, H)
        .looking_at(at(256.0, 0.0, 256.0));
    rig.image(&above);
    assert_eq!(rig.counter("hlod.drawn"), 8);
    assert_eq!(rig.counter("hlod.culled"), 0);
    // A draw per submesh of each drawn proxy, each frame.
    let submeshes = rig.counter("hlod.draws");
    assert!(submeshes >= 8 && submeshes % 2 == 0, "{submeshes}");
    // Looking away from the city, every proxy is culled.
    let away = View::perspective(ViewId(0), at(256.0, 20.0, 900.0), 0.6, W, H)
        .looking_at(at(256.0, 20.0, 3_000.0));
    rig.image(&away);
    assert_eq!(rig.counter("hlod.drawn"), 8);
    assert_eq!(rig.counter("hlod.culled"), 8);
    // Straight down onto one level 1 cell with a narrow view: that proxy alone.
    let one = View::perspective(ViewId(0), at(128.0, 300.0, 129.0), 0.3, W, H)
        .looking_at(at(128.0, 0.0, 128.0));
    rig.image(&one);
    assert_eq!(rig.counter("hlod.drawn"), 10);
    assert_eq!(rig.counter("hlod.culled"), 14);
}

// ----- the atlas in the G-buffer (WPART-42) -----

/// A renderer with the proxies and lighting, which hands the G-buffer back.
struct GBufferRig {
    r: Renderer,
    lighting: LightingHandle,
    proxies: HlodProxies,
}

/// The G-buffer's albedo as stored, its normal, roughness and metallic, and its emission.
struct GBuffer {
    albedo: Vec<u8>,
    normal: Vec<[f32; 4]>,
    emissive: Vec<[f32; 4]>,
}

impl GBufferRig {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let proxies = HlodProxies::new(Impostors::new());
        r.add_feature(Box::new(HlodFeature::new(proxies.clone())))
            .unwrap();
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).unwrap();
        lighting.request_capture(&[GBUFFER_ALBEDO, GBUFFER_NORMAL, GBUFFER_EMISSIVE]);
        Some(Self {
            r,
            lighting,
            proxies,
        })
    }

    fn draw(&mut self, view: &View) -> GBuffer {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        let read = |name| {
            self.lighting
                .read_capture(self.r.device(), view.id, name)
                .expect("capture")
        };
        GBuffer {
            albedo: read(GBUFFER_ALBEDO).to_rgba8().unwrap(),
            normal: read(GBUFFER_NORMAL).to_f32().unwrap(),
            emissive: read(GBUFFER_EMISSIVE).to_f32().unwrap(),
        }
    }

    fn atlas_bytes(&self) -> u64 {
        self.r
            .feature_counters(HlodFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == "hlod.atlas_bytes")
            .unwrap()
            .1
    }
}

fn decode_srgb(v: f32) -> f32 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn encode_srgb(v: f32) -> u8 {
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// An atlas texture sampled on the CPU as the feature's sampler does: trilinear, clamped.
struct CpuTexture {
    levels: Vec<(i32, Vec<[f32; 3]>)>,
}

impl CpuTexture {
    fn new(bytes: &[u8], srgb: bool) -> Self {
        let cooked = CookedTexture::decode(bytes).unwrap();
        let levels = (0..HLOD_ATLAS_LEVELS)
            .map(|level| {
                let texels = cooked
                    .level_rgba8(level)
                    .unwrap()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|t| {
                        [t[0], t[1], t[2]].map(|c| {
                            let v = f32::from(c) / 255.0;
                            if srgb {
                                decode_srgb(v)
                            } else {
                                v
                            }
                        })
                    })
                    .collect();
                (cooked.level_size(level).0 as i32, texels)
            })
            .collect();
        Self { levels }
    }

    fn bilinear(&self, level: usize, uv: [f32; 2]) -> [f32; 3] {
        let (side, texels) = &self.levels[level];
        let at = uv.map(|c| c * *side as f32 - 0.5);
        let (x, y) = (at[0].floor(), at[1].floor());
        let (fx, fy) = (at[0] - x, at[1] - y);
        let texel = |dx: i32, dy: i32| {
            let (x, y) = (x as i32 + dx, y as i32 + dy);
            texels[(y.clamp(0, side - 1) * side + x.clamp(0, side - 1)) as usize]
        };
        let (a, b, c, d) = (texel(0, 0), texel(1, 0), texel(0, 1), texel(1, 1));
        [0, 1, 2].map(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            top + (bottom - top) * fy
        })
    }

    fn sample(&self, uv: [f32; 2], lod: f32) -> [f32; 3] {
        let lod = lod.clamp(0.0, (self.levels.len() - 1) as f32);
        let low = lod.floor() as usize;
        let high = (low + 1).min(self.levels.len() - 1);
        let (a, b) = (self.bilinear(low, uv), self.bilinear(high, uv));
        [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * lod.fract())
    }
}

/// Where each pixel of `view` falls in the atlas of a mesh at `origin`, and its level of a
/// `px`-texel atlas: a CPU rasteriser with perspective-correct UVs. `None` where nothing draws.
fn atlas_pixels(
    mesh: &MeshIr,
    origin: WorldPos,
    view: &View,
    px: f32,
) -> Vec<Option<([f32; 2], f32)>> {
    let place = origin.relative_to(WorldPos::ORIGIN);
    let matrix = view.view_proj(WorldPos::ORIGIN);
    let (w, h) = (view.width as f32, view.height as f32);
    let clip: Vec<[f32; 4]> = mesh
        .positions
        .iter()
        .map(|p| matrix.clip_point(Vec3::new(p[0] + place.x, p[1] + place.y, p[2] + place.z)))
        .collect();
    let mut depth = vec![0.0f32; (view.width * view.height) as usize];
    let mut out = vec![None; depth.len()];
    for tri in mesh.indices.as_chunks::<3>().0 {
        let c = tri.map(|i| clip[i as usize]);
        assert!(c.iter().all(|c| c[3] > 0.1), "the camera is clear of it");
        let s = c.map(|c| [(c[0] / c[3] * 0.5 + 0.5) * w, (0.5 - c[1] / c[3] * 0.5) * h]);
        let edge = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let area = edge(s[0], s[1], s[2]);
        if area.abs() < 1e-6 {
            continue;
        }
        let uv = tri.map(|i| mesh.uv0[i as usize]);
        let bary = |p: [f32; 2]| {
            [
                edge(s[1], s[2], p) / area,
                edge(s[2], s[0], p) / area,
                edge(s[0], s[1], p) / area,
            ]
        };
        // On the triangle's plane, past its edges too, as a quad's helper pixels are.
        let uv_at = |p: [f32; 2]| {
            let b = bary(p);
            let over_w = [0, 1, 2].map(|k| b[k] / c[k][3]);
            let sum: f32 = over_w.iter().sum();
            [0, 1].map(|i| (0..3).map(|k| uv[k][i] * over_w[k]).sum::<f32>() / sum)
        };
        for y in 0..view.height {
            for x in 0..view.width {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let b = bary(p);
                if b.iter().any(|b| *b < 0.0) {
                    continue;
                }
                // Reverse Z: nearer is greater, and linear over the screen.
                let z: f32 = (0..3).map(|k| b[k] * c[k][2] / c[k][3]).sum();
                let at = (y * view.width + x) as usize;
                if z <= depth[at] {
                    continue;
                }
                depth[at] = z;
                let here = uv_at(p);
                let step = |q: [f32; 2]| {
                    let there = uv_at(q);
                    let d = [there[0] - here[0], there[1] - here[1]];
                    (d[0] * d[0] + d[1] * d[1]).sqrt() * px
                };
                let texels = step([p[0] + 1.0, p[1]]).max(step([p[0], p[1] + 1.0]));
                out[at] = Some((here, texels.max(1e-6).log2()));
            }
        }
    }
    out
}

/// A normal atlas of tiles 32 texels wide, leaning one way and the other.
fn tilted_normals(px: u16) -> CookedTexture {
    let side = u32::from(px);
    let texture = TextureIr {
        name: "tilted".into(),
        width: side,
        height: side,
        pixels: Pixels::Rgba8(
            (0..side * side)
                .flat_map(|i| {
                    if (i % side / 32 + i / side / 32) % 2 == 0 {
                        [204, 230, 128, 255]
                    } else {
                        [90, 60, 230, 255]
                    }
                })
                .collect(),
        ),
        srgb: false,
    };
    cook_texture(&texture, TextureUsage::Linear, Compression::Block, true).unwrap()
}

fn oct_decode(x: f32, y: f32) -> Vec3 {
    let z = 1.0 - x.abs() - y.abs();
    let t = (-z).max(0.0);
    let shift = |v: f32| if v >= 0.0 { v - t } else { v + t };
    Vec3::new(shift(x), shift(y), z).normalize_or_zero()
}

/// A camera among the houses of a 2 x 2 leaf city, near enough to see the pattern.
fn near_view() -> View {
    View::perspective(ViewId(0), at(128.0, 40.0, 275.0), 0.9, W, H)
        .looking_at(at(110.0, 8.0, 128.0))
}

#[test]
fn a_textured_proxy_writes_its_atlas_into_the_gbuffer() {
    let Some(mut rig) = GBufferRig::new() else {
        return;
    };
    let mut city = city_with(2, false, ATLAS_PX, &patterned_materials());
    // The houses' faces are flat, so their baked normals are the mesh's own: normals only the
    // atlas has tell which of the two is drawn.
    for proxy in &mut city.build.proxies {
        let normal = tilted_normals(ATLAS_PX).encode();
        let baked = HlodAtlas::parse(&proxy.atlas).unwrap();
        proxy.atlas = HlodAtlas {
            normal: &normal,
            ..baked
        }
        .encode();
    }
    let mut stream = level_1(&city, &rig.proxies);
    let cell = rig.proxies.cells()[0];
    let view = near_view();
    let drawn = rig.draw(&view);

    // The same picture made on the CPU: the proxy's mesh rasterised and its atlas sampled.
    let proxy = city.build.proxy(cell).unwrap();
    let atlas = HlodAtlas::parse(&proxy.atlas).unwrap();
    let mesh = decode_cooked_mesh(&proxy.mesh).unwrap();
    let pixels = atlas_pixels(
        &mesh,
        hlod_origin(cell, &city.grid),
        &view,
        f32::from(atlas.px),
    );
    let albedo = CpuTexture::new(atlas.albedo, true);
    let normal = CpuTexture::new(atlas.normal, false);
    let orm = CpuTexture::new(atlas.orm, false);
    let emissive = CpuTexture::new(atlas.emissive.expect("the roofs glow"), true);
    assert_eq!(proxy.desc.emissive_scale, 2.0);

    let mut want = Vec::new();
    let mut got = Vec::new();
    let (mut covered, mut both) = (0u32, 0u32);
    let (mut light, mut dark, mut glowing) = (0u32, 0u32, 0u32);
    // Mean differences where both draw: the normal's angle, roughness, metallic, emission.
    let mut off = [0.0f64; 4];
    for (i, pixel) in pixels.iter().enumerate() {
        let stored = &drawn.albedo[i * 4..i * 4 + 3];
        got.extend([stored[0], stored[1], stored[2], 255]);
        let Some((uv, lod)) = *pixel else {
            want.extend([0, 0, 0, 255]);
            continue;
        };
        covered += 1;
        let a = albedo.sample(uv, lod).map(encode_srgb);
        want.extend([a[0], a[1], a[2], 255]);
        light += u32::from(a[0] > 180);
        dark += u32::from(a[0] < 80);
        if stored == [0, 0, 0] {
            continue;
        }
        both += 1;
        let n = normal.sample(uv, lod).map(|c| c * 2.0 - 1.0);
        let n = Vec3::new(n[0], n[1], n[2]).normalize_or_zero();
        let g = drawn.normal[i];
        let cos = oct_decode(g[0], g[1]).dot(n).clamp(-1.0, 1.0);
        off[0] += f64::from(cos.acos().to_degrees());
        let orm = orm.sample(uv, lod);
        off[1] += f64::from((g[2] - orm[1]).abs());
        off[2] += f64::from((g[3] - orm[2]).abs());
        let glow = emissive.sample(uv, lod);
        glowing += u32::from(glow[0] > 0.5);
        off[3] += (0..3)
            .map(|k| f64::from((drawn.emissive[i][k] - glow[k] * 2.0).abs()))
            .sum::<f64>()
            / 3.0;
    }
    let off = off.map(|v| v / f64::from(both.max(1)));
    let image = |rgba| Image::new(W, H, rgba).unwrap();
    let result = flip(&image(want), &image(got), DEFAULT_PPD, &[]).unwrap();
    println!(
        "{covered} pixels ({light} light, {dark} dark, {glowing} glowing), FLIP mean {:.4}, p99 \
         {:.4}; normal {:.2} degrees, roughness {:.4}, metallic {:.4}, emission {:.4}",
        result.mean, result.p99, off[0], off[1], off[2], off[3]
    );
    // The view shows the pattern, so an atlas drawn flat or misplaced would not pass.
    assert!(covered > 1_500, "{covered}");
    assert!(light > 200 && dark > 200 && glowing > 50);
    assert!(both * 100 >= covered * 99, "{both} of {covered}");
    assert!(result.mean <= 0.01, "FLIP mean {}", result.mean);
    assert!(off[0] <= 2.0, "normals {} degrees off", off[0]);
    assert!(off[1..].iter().all(|v| *v <= 0.02), "{off:?}");

    // Four BC7 textures of a byte a texel, freed with the proxy.
    let levels: u64 = (0..HLOD_ATLAS_LEVELS as u32)
        .map(|level| (u64::from(ATLAS_PX) >> level).pow(2))
        .sum();
    if rig.r.device().caps().texture_compression_bc {
        assert_eq!(rig.atlas_bytes(), 4 * levels);
    }
    for _ in 0..60 {
        stream.step(&[player(128.0, 128.0)]);
        rig.proxies
            .sync(&stream.hlod, &stream.grid, &mut NoHlodAssets);
    }
    assert_eq!(rig.proxies.proxy_count(), 0);
    rig.draw(&view);
    assert_eq!(rig.atlas_bytes(), 0);
}

#[test]
fn a_proxy_whose_atlas_cannot_be_used_is_drawn_untextured() {
    let Some(mut rig) = GBufferRig::new() else {
        return;
    };
    let mut city = city_with(2, false, SMALL_ATLAS_PX, &patterned_materials());
    for proxy in &mut city.build.proxies {
        proxy.atlas = unusable_atlases(&proxy.atlas).remove(0).1;
    }
    level_1(&city, &rig.proxies);
    assert_eq!(rig.proxies.counters().atlas_failures, 1);
    let drawn = rig.draw(&near_view());
    assert_eq!(rig.atlas_bytes(), 0);
    // The default material everywhere: its base colour, roughness and metallic, and no glow.
    let default = MaterialParams::default();
    let grey = encode_srgb(default.base_color[0]);
    let mut covered = 0;
    for (i, texel) in drawn.albedo.as_chunks::<4>().0.iter().enumerate() {
        if texel[..3] == [0, 0, 0] {
            continue;
        }
        covered += 1;
        assert!(
            texel[..3].iter().all(|c| c.abs_diff(grey) <= 1),
            "{texel:?}"
        );
        let g = drawn.normal[i];
        assert!(
            (g[2] - default.roughness).abs() < 1e-3 && g[3] == 0.0,
            "{g:?}"
        );
        let n = oct_decode(g[0], g[1]);
        assert!(
            n.x.abs().max(n.y.abs()).max(n.z.abs()) > 0.7,
            "a house's own normal, not the white texture's: {n:?}"
        );
        assert_eq!(drawn.emissive[i][..3], [0.0; 3]);
    }
    assert!(covered > 1_500, "{covered}");
}

// ----- goldens -----

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"))
}

/// On a software driver, compares `image` with golden `name`, or writes it when blessing.
fn against_golden(device: &Device, name: &str, image: &Image) {
    if !device.info().is_software() {
        eprintln!("{name}: not a software driver, golden skipped");
        return;
    }
    let path = golden_path(name);
    if std::env::var_os(BLESS_ENV).is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image.save_png(&path).unwrap();
        eprintln!("{name}: wrote {}", path.display());
        return;
    }
    let golden = Image::load_png(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; bless it with {BLESS_ENV}=1", path.display()));
    assert_eq!(
        (golden.width, golden.height),
        (image.width, image.height),
        "{name}: golden size"
    );
    let result = flip(&golden, image, DEFAULT_PPD, &[]).expect("flip");
    // The module spec's bound for a scene against its approved golden.
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

/// The module spec's golden screenshots: a city streamed to rest around a source at its
/// centre, the live leaf cells drawn as scene instances and everything else as proxies of
/// levels 1 and 2 with their material atlases (WPART-42; the trees as impostors in level 2), from eight fixed cameras.
#[test]
fn hlod_goldens() {
    let Some(mut rig) = rig() else {
        return;
    };
    let city = city_with(16, true, GOLDEN_ATLAS_PX, &city_materials());
    let tree = rig.impostors.register(tree_impostor()).unwrap();
    let mut assets = CityAssets {
        tree: Some(tree),
        ready: true,
        asked: 0,
    };
    let mut stream = Stream::new(&city, 200.0, &[(1, 600.0), (2, f32::INFINITY)]);
    let source = [player(1_024.0, 1_024.0)];
    for _ in 0..80 {
        stream.step(&source);
        rig.proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    }
    rig.proxies.set_alpha(1.0);
    let active: BTreeSet<CellId> = city
        .sources
        .iter()
        .map(|s| s.cell)
        .filter(|c| stream.streamer.state(*c) == CellState::Active)
        .collect();
    // Settled: some content is live, the rest stands under fully faded-in proxies.
    assert!(!active.is_empty());
    let levels: BTreeSet<u8> = stream.hlod.shown().iter().map(|d| d.cell.level()).collect();
    assert_eq!(
        levels,
        BTreeSet::from([1, 2]),
        "proxies of both levels shown"
    );
    assert!(stream.hlod.shown().iter().all(|d| d.opacity == 1.0));
    assert!(stream.hlod.held().next().is_none());
    let counters = rig.proxies.counters();
    assert!(counters.atlases > 0 && counters.atlases == counters.meshes);
    assert_eq!(counters.atlas_failures, 0);
    // The ground, then the live content.
    let ground = {
        let device = rig.r.device().clone();
        let meshes = rig.r.scene_mut().meshes_mut();
        let handle = meshes.upload(&device, &MeshData::cube(1.0)).unwrap();
        meshes.single(handle).unwrap()
    };
    let mut desc = InstanceDesc::new(ground, at(1_024.0, -1.0, 1_024.0));
    desc.scale = Vec3::new(3_000.0, 1.0, 3_000.0);
    desc.material = rig.r.scene_mut().add_material(MaterialParams {
        base_color: [0.3, 0.33, 0.28, 1.0],
        roughness: 0.95,
        ..MaterialParams::default()
    });
    rig.r.scene_mut().spawn(desc).unwrap();
    rig.spawn_content(&city, &active);
    // Cameras about the city's centre.
    let c = |x: f64, y: f64, z: f64| at(1_024.0 + x, y, 1_024.0 + z);
    let cameras: [(&str, WorldPos, WorldPos, f32); 8] = [
        (
            "street_north",
            c(10.0, 8.0, 10.0),
            c(10.0, 20.0, -1_000.0),
            1.0,
        ),
        (
            "street_east",
            c(10.0, 8.0, 10.0),
            c(1_000.0, 20.0, 10.0),
            1.0,
        ),
        (
            "roof_diagonal",
            c(-60.0, 60.0, 60.0),
            c(600.0, 0.0, -600.0),
            1.0,
        ),
        ("high_over", c(0.0, 400.0, 500.0), c(0.0, 0.0, -100.0), 1.1),
        (
            "outside_south",
            c(0.0, 80.0, 1_800.0),
            c(0.0, 0.0, 0.0),
            0.8,
        ),
        (
            "edge_outward",
            c(-180.0, 12.0, 0.0),
            c(-1_200.0, 10.0, 200.0),
            1.0,
        ),
        (
            "far_overview",
            c(-1_600.0, 1_000.0, 1_600.0),
            c(0.0, 0.0, 0.0),
            0.7,
        ),
        (
            "street_south_west",
            c(40.0, 20.0, -40.0),
            c(-900.0, 0.0, 700.0),
            1.0,
        ),
    ];
    for (name, eye, target, fov) in cameras {
        let view = View::perspective(ViewId(0), eye, fov, W, H).looking_at(target);
        let rgba = rig.image(&view);
        let image = Image::new(W, H, rgba).unwrap();
        against_golden(rig.r.device(), &format!("hlod_{name}"), &image);
    }
    assert!(rig.counter("hlod.drawn") > 0);
    // The images are within their bound with or without atlases, so say here that they were drawn.
    assert_eq!(rig.counter("hlod.upload_failures"), 0);
    assert!(rig.counter("hlod.atlas_bytes") > 0);
}
