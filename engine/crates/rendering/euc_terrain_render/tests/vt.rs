//! The terrain virtual texture (TERR-06) on whatever adapter is present (lavapipe in CI): a
//! renderer with the material, virtual texture and terrain features, the terrain's pages
//! composed by its producers and read by the G-buffer pass. The composed ground matches the
//! per-pixel blend; pages are composed once and again only where their ground changed; and
//! with `terrain.vt` off nothing is made. Each test returns early without an adapter.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_ecs::{World, WorldDesc};
use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings, SharedRuntime};
use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, Mat4Ext, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, Renderer, RendererDesc, SurfaceTakes, TextureRead, View, ViewId,
    GBUFFER_ALBEDO, GBUFFER_EMISSIVE, GBUFFER_NORMAL,
};
use euc_renderer_vt::{
    PageArrival, PageKey, PageSource, VirtualTextureFeature, VirtualTextures, VtPageFormat,
    VtPages, VtSettings,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_terrain::{HeightfieldTile, Terrain, TerrainLayer, TerrainLayerId, TileParts};
use euc_terrain_render::{
    LodConfig, TerrainFeature, TerrainRenderConfig, TerrainSurface, TERRAIN_VT_NAMES,
};
use euc_world::{CellId, GridDesc};

const SIZE: u32 = 128;

type Grabbed = Arc<Mutex<Option<[Texture; 3]>>>;

/// Copies `gbuffer.albedo`, `gbuffer.normal` and `gbuffer.emissive` out once the terrain has drawn.
struct Grab(Grabbed);

impl RenderFeature for Grab {
    fn name(&self) -> &'static str {
        "test.grab"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let make = |format| {
            ctx.device.create_texture(&TextureDesc::d2(
                "test.grab",
                SIZE,
                SIZE,
                format,
                TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
            ))
        };
        *self.0.lock().unwrap() = Some([
            make(Format::Rgba8UnormSrgb)?,
            make(Format::Rgba16Float)?,
            make(Format::Rgba16Float)?,
        ]);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(targets) = *self.0.lock().unwrap() else {
            return;
        };
        graph.add_pass(
            "test.grab",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let sources = [GBUFFER_ALBEDO, GBUFFER_NORMAL, GBUFFER_EMISSIVE].map(|name| {
                    pass.texture(name)
                        .map(|t| pass.read_texture(t, TextureRead::Copy))
                });
                pass.side_effect();
                Box::new(move |ctx| {
                    for (source, target) in sources.into_iter().zip(targets) {
                        if let Some(src) = source.and_then(|t| ctx.texture(t)) {
                            let region = TextureRegion::full(SIZE, SIZE);
                            ctx.encoder.copy_texture(src, &region, target, &region);
                        }
                    }
                })
            },
        );
    }
}

/// Runtime textures read nothing: the page source is never asked.
struct NoPages;

impl PageSource for NoPages {
    fn request(&mut self, _: PageKey, _: euc_io::IoPriority, _: u32) {}
    fn cancel(&mut self, _: PageKey) {}
    fn poll(&mut self, _: &mut Vec<PageArrival>) {}
}

fn grid() -> GridDesc {
    GridDesc::new(128.0, 3, 4, 64.0).unwrap()
}

/// Weight of the red layer at world X: full up to 20 m, none from 60 m, a ramp between.
fn red_weight(x: usize) -> u8 {
    (255.0 * ((60.0 - x as f32) / 40.0).clamp(0.0, 1.0)).round() as u8
}

/// Flat ground over cell `(cx, 8)`, painted red fading into blue along X for z under 100, and
/// green from z = 100 on (in the second weight plane).
fn painted_tile(cx: u32) -> HeightfieldTile {
    let n = 129usize;
    let mut weights = vec![[0u8; 4]; 2 * n * n];
    for j in 0..n {
        for i in 0..n {
            if j < 100 {
                let red = red_weight(i);
                weights[j * n + i] = [red, 255 - red, 0, 0];
            } else {
                weights[n * n + j * n + i] = [255, 0, 0, 0];
            }
        }
    }
    HeightfieldTile::new(TileParts {
        cell: CellId::new(0, cx, 8, 0).unwrap(),
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: -5,
        height_offset_steps: 0,
        heights: vec![0; n * n],
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights,
        layer_ids: (10..18).map(TerrainLayerId).collect(),
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![0; 128 * 128],
    })
    .unwrap()
}

fn layers() -> Vec<TerrainLayer> {
    vec![
        TerrainLayer::new(TerrainLayerId(14), "green", [0.0, 0.8, 0.1]),
        TerrainLayer::new(TerrainLayerId(11), "blue", [0.05, 0.1, 0.9]),
        TerrainLayer {
            roughness: 0.3,
            ..TerrainLayer::new(TerrainLayerId(10), "red", [0.9, 0.1, 0.05])
        },
    ]
}

/// The painted cell (8, 8), from the world origin to (128, 128).
fn painted_terrain() -> Terrain {
    let mut terrain = Terrain::new(grid());
    terrain.insert_tile(painted_tile(8)).unwrap();
    terrain.set_layers(layers()).unwrap();
    terrain
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn painted_view() -> View {
    View::perspective(ViewId(0), at(40.0, 150.0, 60.0), 1.0, SIZE, SIZE)
        .looking_at(at(40.0, 0.0, 80.0))
}

struct Rig {
    r: Renderer,
    runtime: SharedRuntime,
    vt: VirtualTextures,
    surface: TerrainSurface,
    grab: Grabbed,
    world: World,
}

impl Rig {
    fn new(device: &Device, terrain: Terrain, vt_on: bool) -> Rig {
        let mut r = Renderer::new(device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(device, MaterialSettings::default())
            .expect("materials")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        let vt_feature = VirtualTextureFeature::new(
            VtSettings {
                atlas_size: 2048,
                ..VtSettings::default()
            },
            VtPageFormat::Rgba8Srgb,
            VtPages::Custom(Box::new(NoPages)),
        );
        let vt = vt_feature.handle();
        r.add_feature(Box::new(vt_feature)).expect("vt feature");
        let mut feature = TerrainFeature::new(
            runtime.clone(),
            TerrainRenderConfig {
                pool_slots: 32,
                lod: LodConfig::new(&[45.0, 60.0, 80.0, 400.0], 0.3).unwrap(),
                layer_map_size: 64,
                vt: vt_on,
                ..TerrainRenderConfig::default()
            },
        );
        feature.set_virtual_textures(vt.clone());
        let surface = feature.surface();
        r.add_feature(Box::new(feature)).expect("terrain");
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(terrain);
        Rig {
            r,
            runtime,
            vt,
            surface,
            grab,
            world,
        }
    }

    fn frame(&mut self, view: &View) {
        self.r.extract(&self.world);
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
    }

    /// Frames until every pipeline has compiled and the pages asked for are composed.
    fn settle(&mut self, view: &View) {
        for _ in 0..4 {
            self.frame(view);
        }
        self.runtime
            .lock()
            .unwrap()
            .wait_idle(Duration::from_secs(300));
        for _ in 0..16 {
            self.frame(view);
        }
    }

    fn albedo(&mut self, view: &View) -> Vec<[u8; 4]> {
        self.frame(view);
        let texture = self.grab.lock().unwrap().expect("grab")[0];
        let bytes = self.r.device().read_texture_rgba8(texture).expect("read");
        bytes.as_chunks::<4>().0.to_vec()
    }

    fn normals(&mut self) -> Vec<[f32; 4]> {
        let texture = self.grab.lock().unwrap().expect("grab")[1];
        self.r.device().read_texture_f32(texture).expect("read")
    }

    /// The standard model's parameter at every pixel, as shares of water and snow taken.
    fn takes(&mut self) -> Vec<[f32; 2]> {
        let texture = self.grab.lock().unwrap().expect("grab")[2];
        let words = self.r.device().read_texture_f32(texture).expect("read");
        let takes = words.iter().map(|w| {
            let (model, param) = euc_renderer::deferred::decode_model_word(w[3]);
            assert_eq!(model, 0);
            let takes = SurfaceTakes::from_param(param);
            [takes.water, takes.snow]
        });
        takes.collect()
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters("terrain")
            .into_iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| v)
    }

    fn pixel_of(&mut self, view: &View, p: WorldPos) -> Option<(u32, u32)> {
        let origin = self.r.scene_mut().origin();
        let clip = view.view_proj(origin).clip_point(p.relative_to(origin));
        if clip[3] <= 0.0 {
            return None;
        }
        let x = (clip[0] / clip[3] * 0.5 + 0.5) * SIZE as f32;
        let y = (0.5 - clip[1] / clip[3] * 0.5) * SIZE as f32;
        (x >= 0.0 && y >= 0.0 && x < SIZE as f32 && y < SIZE as f32).then_some((x as u32, y as u32))
    }
}

#[test]
fn composed_pages_match_the_per_pixel_blend() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let view = painted_view();
    let mut composed = Rig::new(&device, painted_terrain(), true);
    composed.settle(&view);
    let vt = composed.albedo(&view);
    let vt_normals = composed.normals();
    assert!(
        composed.counter("terrain.vt_composed") > 3,
        "pages past the top mips were asked for and composed"
    );
    assert_eq!(composed.vt.formats().len(), 2, "an sRGB and a linear atlas");
    // Feedback is written only where the G-buffer reads the textures: its pixels asked for
    // pages and sample the mip they asked for.
    let stats = composed.vt.stats();
    assert_eq!(stats.runtime_textures, 3);
    assert!(stats.fallback[0] > 0, "{stats:?}");

    let mut per_pixel = Rig::new(&device, painted_terrain(), false);
    per_pixel.settle(&view);
    let blended = per_pixel.albedo(&view);
    let blended_normals = per_pixel.normals();
    assert_eq!(per_pixel.counter("terrain.vt_composed"), 0);

    // Points on the painted ground: red, the ramp, blue and green. A composed texel and a
    // pixel are both about a metre here: allow the ramp's change over that.
    for (x, z, tolerance) in [
        (10.0, 30.0, 2.0),
        (30.0, 40.0, 12.0),
        (50.0, 60.0, 12.0),
        (70.0, 30.0, 2.0),
        (30.0, 110.0, 2.0),
        (90.0, 120.0, 2.0),
    ] {
        let (px, py) = composed.pixel_of(&view, at(x, 0.0, z)).expect("on screen");
        let i = (py * SIZE + px) as usize;
        for c in 0..3 {
            let d = (f32::from(vt[i][c]) - f32::from(blended[i][c])).abs();
            assert!(
                d <= tolerance,
                "({x}, {z}) channel {c}: composed {:?}, per pixel {:?}",
                vt[i],
                blended[i]
            );
        }
        // Roughness, from the ORM texture.
        let d = (vt_normals[i][2] - blended_normals[i][2]).abs();
        assert!(d <= 0.02, "({x}, {z}) roughness {d}");
    }
    // Over the whole view, nearly every pixel is within a few codes.
    let off = vt
        .iter()
        .zip(&blended)
        .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 12))
        .count();
    assert!(off * 50 < vt.len(), "{off} of {} pixels differ", vt.len());
}

/// What the layers refuse of the weather (ENV-35), in the composed pages' spare alphas and per
/// pixel: the red layer refuses water and the blue one snow, so each share follows the ramp
/// between them; the green layer takes all of both.
#[test]
fn composed_pages_hold_what_the_layers_refuse() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let view = painted_view();
    let mut table = layers();
    table[2].accepts_wetness = false;
    table[1].accepts_snow = false;
    let shoot = |vt: bool, table: Vec<TerrainLayer>| {
        let mut terrain = painted_terrain();
        terrain.set_layers(table).unwrap();
        let mut rig = Rig::new(&device, terrain, vt);
        rig.settle(&view);
        assert_eq!(rig.counter("terrain.vt_composed") > 3, vt);
        let takes = rig.takes();
        (rig, takes)
    };
    let (mut composed, virtual_takes) = shoot(true, table.clone());
    let (_, direct) = shoot(false, table);
    let mut seen = [0; 3];
    for z in [20.0, 40.0, 60.0, 80.0, 110.0, 120.0] {
        for x in (4..100).step_by(4) {
            let Some((px, py)) = composed.pixel_of(&view, at(f64::from(x), 0.0, z)) else {
                continue;
            };
            let i = (py * SIZE + px) as usize;
            let red = ((60.0 - x as f32) / 40.0).clamp(0.0, 1.0);
            let want = if z < 100.0 {
                [1.0 - red, red]
            } else {
                [1.0; 2]
            };
            seen[if z > 100.0 {
                2
            } else {
                usize::from(red > 0.0 && red < 1.0)
            }] += 1;
            for c in 0..2 {
                // Half a seventh, and the ramp's change over the pixel, about a metre.
                let off = (direct[i][c] - want[c]).abs();
                assert!(off <= 1.0 / 14.0 + 0.04, "({x}, {z}): {:?}", direct[i]);
                let off = (virtual_takes[i][c] - direct[i][c]).abs();
                assert!(
                    off <= 1.0 / 7.0 + 1e-3,
                    "({x}, {z}): {:?}",
                    virtual_takes[i]
                );
            }
        }
    }
    assert!(seen.iter().all(|n| *n > 10), "{seen:?}");
    // A table that refuses nothing writes the word it always wrote.
    for vt in [false, true] {
        let (_, plain) = shoot(vt, layers());
        assert!(plain.iter().all(|t| *t == [1.0; 2]), "vt {vt}");
    }
}

#[test]
fn pages_compose_once_and_a_paint_edit_recomposes_only_its_pages() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let view = painted_view();
    let mut rig = Rig::new(&device, painted_terrain(), true);
    rig.settle(&view);
    let (composed, recomposed) = (
        rig.counter("terrain.vt_composed"),
        rig.counter("terrain.vt_recomposed"),
    );
    assert!(composed > 3);
    for _ in 0..8 {
        rig.frame(&view);
    }
    assert_eq!(
        (
            rig.counter("terrain.vt_composed"),
            rig.counter("terrain.vt_recomposed")
        ),
        (composed, recomposed),
        "a still view composes nothing more"
    );

    // A paint edit over a 2 m square: only the resident pages over it, a page of each mip at
    // most in each texture, are drawn again.
    rig.surface
        .invalidate_ground(at(30.0, 0.0, 40.0), at(32.0, 0.0, 42.0));
    for _ in 0..3 {
        rig.frame(&view);
    }
    let again = rig.counter("terrain.vt_recomposed") - recomposed;
    assert!(again > 0, "the edited ground's pages are composed again");
    assert!(
        again <= 3 * 18,
        "{again} pages composed again for a 2 m edit"
    );
    assert_eq!(rig.counter("terrain.vt_composed"), composed);
}

#[test]
fn a_tile_arriving_recomposes_its_unpainted_pages() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let view = painted_view();
    // Only the cell west of the painted one: the view's ground has no tile yet.
    let mut terrain = Terrain::new(grid());
    terrain.insert_tile(painted_tile(7)).unwrap();
    terrain.set_layers(layers()).unwrap();
    let mut rig = Rig::new(&device, terrain, true);
    rig.settle(&view);
    let recomposed = rig.counter("terrain.vt_recomposed");
    rig.world
        .resource_mut::<Terrain>()
        .unwrap()
        .insert_tile(painted_tile(8))
        .unwrap();
    for _ in 0..4 {
        rig.frame(&view);
    }
    assert!(
        rig.counter("terrain.vt_recomposed") > recomposed,
        "the pages over the new tile are drawn again"
    );
    // And the ground shows its paint.
    let albedo = rig.albedo(&view);
    let (px, py) = rig.pixel_of(&view, at(10.0, 0.0, 30.0)).unwrap();
    let red = albedo[(py * SIZE + px) as usize];
    assert!(red[0] > 200 && red[2] < 100, "{red:?}");
}

#[test]
fn moving_the_eye_a_step_recomposes_only_the_strip_that_came_in() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let view = painted_view();
    let mut rig = Rig::new(&device, painted_terrain(), true);
    rig.settle(&view);
    assert_eq!(rig.counter("terrain.vt_recentres"), 0);
    // 1,024 m a side at 128 texels a metre: a step is 128 m.
    let moved = View::perspective(ViewId(0), at(170.0, 150.0, 60.0), 1.0, SIZE, SIZE)
        .looking_at(at(170.0, 0.0, 80.0));
    rig.frame(&moved);
    assert_eq!(rig.counter("terrain.vt_recentres"), 1);
    assert!(
        rig.vt.id(TERRAIN_VT_NAMES[0]).is_some(),
        "the textures stay"
    );
}

#[test]
fn vt_off_creates_nothing() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let view = painted_view();
    let mut rig = Rig::new(&device, painted_terrain(), false);
    rig.settle(&view);
    for name in TERRAIN_VT_NAMES {
        assert!(rig.vt.id(name).is_none(), "{name}");
    }
    assert_eq!(rig.counter("terrain.vt_composed"), 0);
    let albedo = rig.albedo(&view);
    let (px, py) = rig.pixel_of(&view, at(10.0, 0.0, 30.0)).unwrap();
    assert!(
        albedo[(py * SIZE + px) as usize][0] > 200,
        "the ground blends per pixel"
    );
}
