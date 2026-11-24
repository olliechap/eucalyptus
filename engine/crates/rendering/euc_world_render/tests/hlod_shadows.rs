//! WPART-31: far HLOD cells cast shadows in lighting's own maps. The proxy meshes through
//! `HlodFeature::casters`, the proxies' impostors through geometry's placement groups, both at
//! the proxy's drawn opacity. Numbers on lavapipe, no goldens; each test returns early without
//! an adapter.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::*;
use euc_geometry::{ImpostorFeature, Impostors, IMPOSTER_SHADOWS};
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    LightingStats, CASCADE_SHADOWS, LOCAL_SHADOWS,
};
use euc_math::Vec3;
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, InstanceId, MaterialId, MeshData, Renderer, RendererDesc,
    View, ViewId,
};
use euc_rhi::Device;
use euc_world::{CellId, CellState};
use euc_world_render::{HlodFeature, HlodProxies, HLOD_DRAW, HLOD_SHADOWS};

const W: u32 = 96;
const H: u32 = 64;

fn sun_dir() -> Vec3 {
    Vec3::new(-0.4, -1.0, -0.3).normalize_or_zero()
}

/// How lighting is wired: with the HLOD feature's casters and the impostor groups, or neither.
#[derive(Clone, Copy, PartialEq)]
enum Hooks {
    Hlod,
    None,
}

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    proxies: HlodProxies,
    impostors: Impostors,
    /// The house as one mesh, and the tree.
    house: GeometryId,
    tree: GeometryId,
}

fn rig(hooks: Hooks) -> Option<Rig> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let impostors = Impostors::new();
    let proxies = HlodProxies::new(impostors.clone());
    r.add_feature(Box::new(ImpostorFeature::new(impostors.clone())))
        .unwrap();
    let hlod = HlodFeature::new(proxies.clone());
    let mut lighting = LightingFeature::new();
    if hooks == Hooks::Hlod {
        lighting = lighting
            .with_impostors(impostors.clone())
            .with_casters(hlod.casters());
    }
    r.add_feature(Box::new(hlod)).unwrap();
    let handle = lighting.handle();
    r.add_feature(Box::new(lighting)).unwrap();
    handle.set_settings(LightingSettings {
        ao: AoMethod::Off,
        gi_method: GiMethod::Baked,
        cascades: 1,
        shadow_distance_m: 450.0,
        shadow_resolution: 1024,
        local_resolution: 512,
        contact_shadows: false,
        ..LightingSettings::default()
    });
    handle.set_light(1, LightDesc::directional(sun_dir(), 20_000.0));
    handle.request_capture(&[CASCADE_SHADOWS, LOCAL_SHADOWS]);
    let mut upload = |mesh: &MeshData| {
        let device = r.device().clone();
        let meshes = r.scene_mut().meshes_mut();
        let handle = meshes.upload(&device, mesh).unwrap();
        meshes.single(handle).unwrap()
    };
    let mut whole = house_mesh([6.0, 5.0, 6.0]);
    whole.submeshes.clear();
    let house = upload(&to_mesh_data(&whole));
    let tree = upload(&to_mesh_data(&tree_mesh(6.0, 12)));
    Some(Rig {
        r,
        lighting: handle,
        proxies,
        impostors,
        house,
        tree,
    })
}

/// A camera south of the 2 x 2 leaf city, looking down into it.
fn camera() -> View {
    View::perspective(ViewId(0), at(128.0, 60.0, 330.0), 1.0, W, H)
        .looking_at(at(128.0, 0.0, 128.0))
}

impl Rig {
    fn render(&mut self, view: &View, frames: u32) -> LightingStats {
        for _ in 0..frames {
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

    /// Layer `layer` of a captured shadow array: reverse-Z depth, 0 where nothing cast.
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

    /// The cascade's covered texels.
    fn cascade(&mut self, view: &View, frames: u32) -> Vec<bool> {
        self.render(view, frames);
        self.depth(view, CASCADE_SHADOWS, 0)
            .iter()
            .map(|d| *d > 0.0)
            .collect()
    }

    fn set(&mut self, key: &'static str, on: bool) {
        let applied = self
            .r
            .apply_settings(&|k| (k == key).then_some(SettingValue::Bool(on)));
        assert!(applied.iter().any(|k| k == key), "{key} applied");
    }

    /// The city's objects in `cell` as GPU scene instances that cast.
    fn spawn_cell(&mut self, city: &City, cell: CellId) -> Vec<InstanceId> {
        let mut ids = Vec::new();
        for s in city.sources.iter().filter(|s| s.cell == cell) {
            let geometry = if s.mesh == HOUSE {
                self.house
            } else {
                self.tree
            };
            let mut desc = InstanceDesc::new(geometry, s.position);
            desc.rotation = s.rotation;
            desc.scale = s.scale;
            desc.material = MaterialId::DEFAULT;
            ids.push(self.r.scene_mut().spawn(desc).unwrap());
        }
        ids
    }
}

fn count(covered: &[bool]) -> usize {
    covered.iter().filter(|c| **c).count()
}

fn iou(a: &[bool], b: &[bool]) -> f32 {
    let both = a.iter().zip(b).filter(|(x, y)| **x && **y).count();
    let either = a.iter().zip(b).filter(|(x, y)| **x || **y).count();
    both as f32 / either.max(1) as f32
}

/// Streams `city` with the source far off until its level 1 proxy is fully in.
fn far_proxy(rig: &Rig, city: &City, levels: &[(u8, f32)], assets: &mut CityAssets) {
    let mut stream = Stream::new(city, 200.0, levels);
    for _ in 0..16 {
        stream.step(&[player(5_000.0, 0.0)]);
        rig.proxies.sync(&stream.hlod, &stream.grid, assets);
    }
    rig.proxies.set_alpha(1.0);
}

fn no_trees() -> CityAssets {
    CityAssets {
        tree: None,
        ready: false,
        asked: 0,
    }
}

#[test]
fn a_proxy_casts_the_shadow_of_the_content_it_stands_for() {
    let Some(mut rig) = rig(Hooks::Hlod) else {
        return;
    };
    let city = city(2, false);
    let view = camera();
    assert_eq!(count(&rig.cascade(&view, 2)), 0, "nothing casts yet");
    far_proxy(&rig, &city, &[(1, f32::INFINITY)], &mut no_trees());
    assert_eq!(rig.proxies.cells().len(), 1);
    let proxy = rig.cascade(&view, 2);
    let stats = rig.lighting.stats();
    assert_eq!(stats.shadow_feature_casters, 1, "one proxy in one cascade");
    assert_eq!(stats.shadow_meshes, 0);
    // The same houses as scene instances, with no proxy.
    rig.set(HLOD_DRAW, false);
    assert_eq!(
        count(&rig.cascade(&view, 1)),
        0,
        "no proxy drawn, none cast"
    );
    let cells: BTreeSet<CellId> = city.sources.iter().map(|s| s.cell).collect();
    for cell in cells {
        rig.spawn_cell(&city, cell);
    }
    let meshes = rig.cascade(&view, 1);
    let overlap = iou(&proxy, &meshes);
    eprintln!(
        "proxy {} texels, its houses {} texels, IoU {overlap:.3}",
        count(&proxy),
        count(&meshes)
    );
    assert!(count(&meshes) > 2_000, "the houses cover enough texels");
    assert!(overlap >= 0.9, "IoU {overlap}");
}

#[test]
fn proxy_impostors_cast_in_the_cascades() {
    let Some(mut rig) = rig(Hooks::Hlod) else {
        return;
    };
    let city = city(2, true);
    let tree = rig.impostors.register(tree_impostor()).unwrap();
    let mut assets = CityAssets {
        tree: Some(tree),
        ready: true,
        asked: 0,
    };
    far_proxy(&rig, &city, &[(2, f32::INFINITY)], &mut assets);
    assert_eq!(rig.impostors.placement_count(), 4);
    let view = camera();
    let all = rig.cascade(&view, 2);
    assert_eq!(
        rig.lighting.stats().shadow_feature_casters,
        5,
        "the proxy mesh and its four tree impostors"
    );
    // The impostors' shadows off (no kit): the mesh alone.
    rig.set(IMPOSTER_SHADOWS, false);
    let mesh = rig.cascade(&view, 2);
    assert_eq!(rig.lighting.stats().shadow_feature_casters, 1);
    let trees = count(&all) - count(&mesh);
    eprintln!(
        "proxy mesh {} texels, its impostors {trees} more",
        count(&mesh)
    );
    assert!(trees > 50, "the trees cast {trees} texels of their own");
    // The mesh off with `world.hlod_shadows`, impostors on: the trees alone, then nothing.
    rig.set(IMPOSTER_SHADOWS, true);
    rig.set(HLOD_SHADOWS, false);
    assert_eq!(count(&rig.cascade(&view, 2)), 0, "nor the impostors");
    assert_eq!(rig.lighting.stats().shadow_feature_casters, 0);
    rig.set(HLOD_SHADOWS, true);
    assert_eq!(rig.cascade(&view, 2), all);
}

#[test]
fn the_shadow_fades_with_the_proxy_and_a_release_does_not_pop() {
    let Some(mut rig) = rig(Hooks::Hlod) else {
        return;
    };
    let city = city(2, false);
    let view = camera();
    // A proxy fading in alone: at drawn opacity one half it casts about half its texels.
    let mut stream = Stream::new(&city, 200.0, &[(1, f32::INFINITY)]);
    let mut assets = no_trees();
    let mut half = None;
    for _ in 0..16 {
        stream.step(&[player(5_000.0, 0.0)]);
        rig.proxies.sync(&stream.hlod, &stream.grid, &mut assets);
        let Some(&cell) = rig.proxies.cells().first() else {
            continue;
        };
        for alpha in [0.0, 0.5] {
            rig.proxies.set_alpha(alpha);
            let o = rig.proxies.drawn_opacity(cell);
            if (o - 0.5).abs() < 1e-6 && half.is_none() {
                half = Some(count(&rig.cascade(&view, 2)));
            }
        }
    }
    rig.proxies.set_alpha(1.0);
    let full = count(&rig.cascade(&view, 2));
    let half = half.expect("the fade passes 0.5");
    eprintln!("a proxy alone: {full} texels whole, {half} at one half");
    assert!(full > 2_000);
    assert!(
        (half as f32) > full as f32 * 0.35 && (half as f32) < full as f32 * 0.65,
        "{half} of {full}"
    );

    // The content live around a source at the centre, then the source leaves: the cells are
    // released into the proxy, held while it fades in, then go. The shadow never pops.
    let Some(mut rig) = self::rig(Hooks::Hlod) else {
        return;
    };
    let mut stream = Stream::new(&city, 200.0, &[(1, f32::INFINITY)]);
    let content: BTreeSet<CellId> = city.sources.iter().map(|s| s.cell).collect();
    let mut live: BTreeMap<CellId, Vec<InstanceId>> = BTreeMap::new();
    let mut samples = Vec::new();
    let mut proxy_seen = false;
    for tick in 0..60 {
        let source = if tick < 20 {
            player(128.0, 128.0)
        } else {
            player(5_000.0, 0.0)
        };
        stream.step(&[source]);
        rig.proxies.sync(&stream.hlod, &stream.grid, &mut assets);
        for &cell in &content {
            let active = stream.streamer.state(cell) == CellState::Active;
            match (active, live.contains_key(&cell)) {
                (true, false) => {
                    let ids = rig.spawn_cell(&city, cell);
                    live.insert(cell, ids);
                }
                (false, true) => {
                    for id in live.remove(&cell).unwrap() {
                        rig.r.scene_mut().despawn(id);
                    }
                }
                _ => {}
            }
        }
        if tick < 18 {
            continue;
        }
        for alpha in [0.0, 0.5] {
            rig.proxies.set_alpha(alpha);
            let drawn = rig
                .proxies
                .cells()
                .first()
                .map_or(0.0, |c| rig.proxies.drawn_opacity(*c));
            proxy_seen |= drawn > 0.0;
            let texels = count(&rig.cascade(&view, 1));
            samples.push((tick, alpha, live.len(), drawn, texels));
        }
    }
    let before = samples[0].4;
    let after = samples.last().unwrap();
    eprintln!(
        "content alone {before} texels; proxy alone {} texels",
        after.4
    );
    assert!(proxy_seen, "the proxy came in");
    assert_eq!(samples[0].2, 4, "every content cell was live");
    assert_eq!(after.2, 0, "every content cell was released");
    assert!((after.3 - 1.0).abs() < 1e-6, "the proxy is fully in");
    let lowest = samples.iter().map(|s| s.4).min().unwrap();
    eprintln!(
        "{} samples over the release, the fewest {lowest} texels",
        samples.len()
    );
    for (tick, alpha, cells, drawn, texels) in &samples {
        assert!(
            *texels as f32 >= before.min(after.4) as f32 * 0.95,
            "tick {tick} alpha {alpha}: {texels} texels with {cells} cells live and the proxy \
             at {drawn}"
        );
    }
}

#[test]
fn with_hlod_shadows_off_the_maps_are_unchanged() {
    let city = city(2, true);
    let view = camera();
    let spot = LightDesc::spot(
        at(150.0, 120.0, 200.0),
        Vec3::new(-20.0, -120.0, -70.0),
        1.0e7,
        400.0,
        0.5,
        0.9,
    )
    .with_shadows(true);
    // Two houses as scene instances in either case, so the maps hold something.
    let maps = |hooks: Hooks, shadows: bool| -> Option<(Vec<f32>, Vec<f32>, u32)> {
        let mut rig = rig(hooks)?;
        rig.lighting.set_light(2, spot);
        let tree = rig.impostors.register(tree_impostor()).unwrap();
        let mut assets = CityAssets {
            tree: Some(tree),
            ready: true,
            asked: 0,
        };
        if !shadows {
            rig.set(HLOD_SHADOWS, false);
        }
        far_proxy(&rig, &city, &[(2, f32::INFINITY)], &mut assets);
        let first = city.sources[0].cell;
        let ids = rig.spawn_cell(&city, first);
        assert!(!ids.is_empty());
        let stats = rig.render(&view, 3);
        Some((
            rig.depth(&view, CASCADE_SHADOWS, 0),
            rig.depth(&view, LOCAL_SHADOWS, 0),
            stats.shadow_feature_casters,
        ))
    };
    let Some(without) = maps(Hooks::None, true) else {
        return;
    };
    let off = maps(Hooks::Hlod, false).unwrap();
    let on = maps(Hooks::Hlod, true).unwrap();
    assert_eq!(without.2, 0);
    assert_eq!(off.2, 0);
    assert!(on.2 >= 2, "the proxy casts in both maps: {}", on.2);
    assert!(without.0.iter().any(|d| *d > 0.0), "the houses cast");
    assert!(without.0 == off.0, "the cascade is the same bit for bit");
    assert!(without.1 == off.1, "the spot map is the same bit for bit");
    assert!(on.0 != off.0 && on.1 != off.1, "the proxy casts in both");
}
