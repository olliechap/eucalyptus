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
use euc_asset_pipeline::MeshIr;
use euc_geometry::{ImpostorFeature, Impostors};
use euc_math::{Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, InstanceId, MaterialId, MaterialParams, MeshData,
    Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;
use euc_verify::image::{flip, Image, DEFAULT_PPD};
use euc_world::{CellId, CellState};
use euc_world_render::{
    drawn_opacity, interpolate_opacity, HlodAssets, HlodFeature, HlodProxies, NoHlodAssets,
    HLOD_DRAW,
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
    let Some(mut rig) = rig() else {
        return;
    };
    let city = city(2, false);
    // Walls and roofs of their own materials, as two submeshes of the proxy.
    let mut assets = CityAssets {
        tree: None,
        ready: false,
        asked: 0,
    };
    let mut stream = Stream::new(&city, 50.0, &[(1, f32::INFINITY)]);
    for _ in 0..12 {
        stream.step(&[player(5_000.0, 0.0)]);
        rig.proxies.sync(&stream.hlod, &stream.grid, &mut assets);
    }
    rig.proxies.set_alpha(1.0);
    assert_eq!(rig.proxies.cells().len(), 1);
    let view = street_view();
    let proxy = rig.image(&view);
    assert!(rig.counter("hlod.drawn") > 0);
    // The same houses as scene instances, with no proxy.
    rig.r
        .apply_settings(&|key| (key == HLOD_DRAW).then_some(SettingValue::Bool(false)));
    let background = rig.image(&view);
    let cells = city.sources.iter().map(|s| s.cell).collect();
    let ids = rig.spawn_content(&city, &cells);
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
    assert!(iou >= 0.9, "IoU {iou}");
    assert!(mean <= 6.0, "mean difference {mean}");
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
/// levels 1 and 2 (the trees as impostors in level 2), from eight fixed cameras.
#[test]
fn hlod_goldens() {
    let Some(mut rig) = rig() else {
        return;
    };
    let city = city(16, true);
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
}
