//! GPU tests of the terrain feature on whatever adapter is present (lavapipe in CI). Each
//! renders offscreen and reads the G-buffer's albedo (and its normal target) back after the
//! terrain pass. They return early without an adapter.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_materials::terrain::twin;
use euc_materials::{
    InstanceStatus, Material, MaterialDomain, MaterialFeature, MaterialGraph, MaterialInstance,
    MaterialRuntime, MaterialSettings, NodeOp, ParameterDecl, ParameterValue, PsoCook,
    SharedRuntime, TerrainMap,
};
use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, Mat4Ext, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, Renderer, RendererDesc, TextureRead, View, ViewId, GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_terrain::{HeightfieldTile, Terrain, TerrainLayer, TerrainLayerId, TileParts};
use euc_terrain_render::{
    blend_layers, terrain_stage, LodConfig, TerrainDebugView, TerrainFeature, TerrainLayerMaps,
    TerrainRenderConfig, TerrainSurface,
};
use euc_world::{CellId, GridDesc};

const SIZE: u32 = 128;

/// The textures the G-buffer is copied into: albedo, then the normal target.
type Grabbed = Arc<Mutex<Option<[Texture; 2]>>>;

/// Copies `gbuffer.albedo` and `gbuffer.normal` out once the terrain has drawn.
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
        *self.0.lock().unwrap() = Some([make(Format::Rgba8UnormSrgb)?, make(Format::Rgba16Float)?]);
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
                let sources = [GBUFFER_ALBEDO, GBUFFER_NORMAL].map(|name| {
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

fn grid() -> GridDesc {
    GridDesc::new(128.0, 3, 4, 64.0).unwrap()
}

/// Rolling hills, in metres, over world X and Z.
fn hills(x: f64, z: f64) -> f64 {
    12.0 * ((x * 0.021).sin() + (z * 0.017).cos()) + 4.0 * (x * 0.09 + z * 0.07).sin()
}

/// The tile of cell `(cx, cz)` with `height` as its surface and holes where `hole` says.
fn tile(
    cx: u32,
    cz: u32,
    height: &impl Fn(f64, f64) -> f64,
    hole: &impl Fn(f64, f64) -> bool,
) -> HeightfieldTile {
    let (x0, z0) = (
        f64::from(cx) * 128.0 - 1024.0,
        f64::from(cz) * 128.0 - 1024.0,
    );
    // Steps of 1/32 m from 64 m below the origin.
    let (scale_log2, offset_steps) = (-5i8, -64 * 32);
    let mut heights = Vec::with_capacity(129 * 129);
    let mut normals = Vec::with_capacity(129 * 129);
    for j in 0..129 {
        for i in 0..129 {
            let (x, z) = (x0 + f64::from(i), z0 + f64::from(j));
            heights.push((height(x, z) * 32.0 - f64::from(offset_steps)).round() as u16);
            let sx = (height(x + 0.5, z) - height(x - 0.5, z)) as f32;
            let sz = (height(x, z + 0.5) - height(x, z - 0.5)) as f32;
            normals.push(OctNormal16::encode(
                Vec3::new(-sx, 1.0, -sz).normalize_or_zero(),
            ));
        }
    }
    let mut holes = vec![0u8; 128 * 128 / 8];
    for qz in 0..128usize {
        for qx in 0..128usize {
            if hole(x0 + qx as f64 + 0.5, z0 + qz as f64 + 0.5) {
                holes[(qz * 128 + qx) / 8] |= 1 << ((qz * 128 + qx) % 8);
            }
        }
    }
    HeightfieldTile::new(TileParts {
        cell: CellId::new(0, cx, cz, 0).unwrap(),
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: scale_log2,
        height_offset_steps: offset_steps,
        heights,
        normals,
        weights: vec![[0; 4]; 2 * 129 * 129],
        layer_ids: vec![TerrainLayerId(0)],
        holes,
        quad_material: vec![0; 128 * 128],
    })
    .unwrap()
}

/// Tiles over cells 6..10 on both axes: 256 m each way from the world origin.
fn terrain(height: &impl Fn(f64, f64) -> f64, hole: &impl Fn(f64, f64) -> bool) -> Terrain {
    let mut terrain = Terrain::new(grid());
    for cz in 6..10 {
        for cx in 6..10 {
            terrain.insert_tile(tile(cx, cz, height, hole)).unwrap();
        }
    }
    terrain
}

/// Four levels that change within a few tens of metres, so one view crosses several.
fn short_ranges() -> LodConfig {
    LodConfig::new(&[45.0, 60.0, 80.0, 400.0], 0.3).unwrap()
}

/// Texels a side of the layer maps in these tests.
const MAP_SIZE: u32 = 64;

struct Rig {
    r: Renderer,
    runtime: SharedRuntime,
    surface: TerrainSurface,
    grab: Grabbed,
}

impl Rig {
    fn new(terrain: &Terrain, lod: LodConfig, debug_view: TerrainDebugView) -> Option<Rig> {
        Self::with(terrain, lod, debug_view, |_| {})
    }

    /// A renderer with the material feature, then the terrain feature after `setup` has had
    /// it, then the grab.
    fn with(
        terrain: &Terrain,
        lod: LodConfig,
        debug_view: TerrainDebugView,
        setup: impl FnOnce(&mut TerrainFeature),
    ) -> Option<Rig> {
        let device = Device::headless_for_test()?;
        Some(Self::on(
            &device,
            MaterialSettings::default(),
            terrain,
            lod,
            debug_view,
            setup,
        ))
    }

    fn on(
        device: &Device,
        settings: MaterialSettings,
        terrain: &Terrain,
        lod: LodConfig,
        debug_view: TerrainDebugView,
        setup: impl FnOnce(&mut TerrainFeature),
    ) -> Rig {
        let mut r = Renderer::new(device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(device, settings)
            .expect("materials")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        let mut feature = TerrainFeature::new(
            runtime.clone(),
            TerrainRenderConfig {
                pool_slots: 32,
                lod,
                debug_view,
                layer_map_size: MAP_SIZE,
                // The per-pixel blend: the virtual textures are tests/vt_gpu.rs's.
                vt: false,
                ..TerrainRenderConfig::default()
            },
        );
        feature.sync(terrain);
        assert_eq!(feature.pooled_tiles(), terrain.tile_count());
        setup(&mut feature);
        let surface = feature.surface();
        r.add_feature(Box::new(feature)).expect("terrain");
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        Rig {
            r,
            runtime,
            surface,
            grab,
        }
    }

    /// Waits until every material pipeline has compiled.
    fn wait(&self) {
        self.runtime
            .lock()
            .unwrap()
            .wait_idle(Duration::from_secs(300));
    }

    fn frame(&mut self, view: &View) {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
    }

    /// Renders `view` and returns the G-buffer's normal target, row by row: the octahedral
    /// normal, then roughness and metallic.
    fn render_normals(&mut self, view: &View) -> Vec<[f32; 4]> {
        self.frame(view);
        let texture = self.grab.lock().unwrap().expect("grab texture")[1];
        self.r
            .device()
            .read_texture_f32(texture)
            .expect("read back")
    }

    /// Renders `view` and returns the albedo, row by row.
    fn render(&mut self, view: &View) -> Vec<[u8; 4]> {
        self.frame(view);
        let texture = self.grab.lock().unwrap().expect("grab texture")[0];
        let bytes = self
            .r
            .device()
            .read_texture_rgba8(texture)
            .expect("read back");
        bytes.as_chunks::<4>().0.to_vec()
    }

    /// The pixel a world point lands on in `view`, if it is on screen.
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

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

fn drawn(pixel: &[u8; 4]) -> bool {
    pixel[0] > 0 || pixel[1] > 0 || pixel[2] > 0
}

#[test]
fn terrain_fills_the_view_without_gaps_across_levels_of_detail() {
    let no_holes = |_: f64, _: f64| false;
    let ground = terrain(&hills, &no_holes);
    let Some(mut rig) = Rig::new(&ground, short_ranges(), TerrainDebugView::Lod) else {
        return;
    };
    // Views that look down steeply enough to see only ground, 30 to 110 m away: every
    // level and the blend zones between them.
    let views = [
        (at(0.0, 60.0, 0.0), at(25.0, 0.0, 15.0)),
        (at(-100.0, 55.0, 60.0), at(-75.0, 0.0, 40.0)),
        (at(90.0, 70.0, -120.0), at(60.0, 0.0, -100.0)),
        (at(10.0, 45.0, -30.0), at(-10.0, 0.0, -15.0)),
        (at(127.0, 50.0, 129.0), at(140.0, 0.0, 110.0)),
    ];
    let mut colours = std::collections::BTreeSet::new();
    for (eye, target) in views {
        let pixels = rig.render(&camera(eye, target));
        let gaps = pixels.iter().filter(|p| !drawn(p)).count();
        assert_eq!(gaps, 0, "view from {eye:?} has {gaps} empty pixels");
        colours.extend(pixels.iter().map(|p| [p[0], p[1], p[2]]));
    }
    // The level view shows each patch in its level's colour: several levels were in view.
    assert!(colours.len() >= 4, "{colours:?}");
}

#[test]
fn holes_and_missing_tiles_are_where_the_terrain_says() {
    // A 12 m square hole centred on (40, 24), on a slope.
    let slope = |x: f64, z: f64| 0.08 * x - 0.05 * z;
    let hole = |x: f64, z: f64| (x - 40.0).abs() < 6.0 && (z - 24.0).abs() < 6.0;
    let mut ground = terrain(&slope, &hole);
    // And no tile at all for the cell from (128, 0) to (256, 128).
    ground
        .remove_tile(CellId::new(0, 9, 8, 0).unwrap())
        .unwrap();
    let Some(mut rig) = Rig::new(&ground, short_ranges(), TerrainDebugView::Off) else {
        return;
    };
    let view = camera(at(75.0, 170.0, 50.0), at(75.0, 0.0, 25.0));
    let pixels = rig.render(&view);
    let surface = |x: f64, z: f64| at(x, slope(x, z), z);
    let mut seen = |x: f64, z: f64| {
        let (px, py) = rig
            .pixel_of(&view, surface(x, z))
            .unwrap_or_else(|| panic!("({x}, {z}) is off screen"));
        drawn(&pixels[(py * SIZE + px) as usize])
    };
    // Inside the hole nothing is drawn; just outside it the ground is.
    for (x, z) in [(40.0, 24.0), (36.5, 20.5), (44.0, 28.0)] {
        assert!(!seen(x, z), "({x}, {z}) should be a hole");
    }
    for (x, z) in [
        (31.0, 24.0),
        (49.0, 24.0),
        (40.0, 15.0),
        (40.0, 33.0),
        (10.0, 5.0),
    ] {
        assert!(seen(x, z), "({x}, {z}) should be ground");
    }
    // The missing tile is empty right up to its edge, and its neighbours are whole.
    for (x, z) in [(131.0, 20.0), (150.0, 60.0), (135.0, 3.0)] {
        assert!(!seen(x, z), "({x}, {z}) has no tile");
    }
    for (x, z) in [(125.0, 20.0), (120.0, 60.0), (135.0, -4.0)] {
        assert!(seen(x, z), "({x}, {z}) should be ground");
    }
    // The ground is the plain grey, lit or not.
    let (px, py) = rig.pixel_of(&view, surface(10.0, 5.0)).unwrap();
    let grey = pixels[(py * SIZE + px) as usize];
    assert!(
        grey[0] == grey[1] && grey[1] == grey[2] && grey[0] > 100,
        "{grey:?}"
    );
}

#[test]
fn a_view_from_below_and_an_empty_terrain_draw_nothing() {
    let no_holes = |_: f64, _: f64| false;
    let flat = |_: f64, _: f64| 5.0;
    let ground = terrain(&flat, &no_holes);
    let Some(mut rig) = Rig::new(&ground, short_ranges(), TerrainDebugView::Off) else {
        return;
    };
    // Looking up from under the ground: back faces are culled. A few pixels may show where
    // a triangle at the very end of a blend zone has all but collapsed and turned over.
    let below = rig.render(&camera(at(0.0, -40.0, 0.0), at(5.0, 5.0, 5.0)));
    let strays = below.iter().filter(|p| drawn(p)).count();
    assert!(strays <= 8, "{strays} pixels drawn from below");
    // The same spot from above is all ground.
    let above = rig.render(&camera(at(0.0, 50.0, 0.0), at(5.0, 5.0, 5.0)));
    assert!(above.iter().all(drawn));

    let Some(mut empty) = Rig::new(&Terrain::new(grid()), short_ranges(), TerrainDebugView::Off)
    else {
        return;
    };
    let nothing = empty.render(&camera(at(0.0, 50.0, 0.0), at(5.0, 5.0, 5.0)));
    assert!(nothing.iter().all(|p| !drawn(p)));
}

#[test]
fn a_shadow_view_beside_the_main_view_renders() {
    let no_holes = |_: f64, _: f64| false;
    let ground = terrain(&hills, &no_holes);
    let Some(mut rig) = Rig::new(&ground, short_ranges(), TerrainDebugView::Off) else {
        return;
    };
    let main = camera(at(0.0, 60.0, 0.0), at(25.0, 0.0, 15.0));
    let shadow = View::shadow(ViewId(1), at(0.0, 200.0, 0.0), 300.0, 400.0, 256);
    rig.r
        .render(&FrameInput {
            views: &[main, shadow],
            time: 0.0,
        })
        .expect("frame with a shadow view");
}

// ---------- Layers ----------

/// Weight of the red layer at world X: full up to 20 m, none from 60 m, a ramp between.
fn red_weight(x: usize) -> u8 {
    (255.0 * ((60.0 - x as f32) / 40.0).clamp(0.0, 1.0)).round() as u8
}

/// Flat ground over cell (8, 8), from the world origin to (128, 128), painted with three of
/// its eight layer slots: red fading into blue along X for z under 100 (slots 0 and 1), and
/// green from z = 100 on (slot 4, in the second weight plane).
fn painted_terrain(blue_contrast: f32) -> Terrain {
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
    let tile = HeightfieldTile::new(TileParts {
        cell: CellId::new(0, 8, 8, 0).unwrap(),
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: -5,
        height_offset_steps: 0,
        heights: vec![0; n * n],
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights,
        // Slots 2, 3 and 5 to 7 name layers the world does not have.
        layer_ids: (10..18).map(TerrainLayerId).collect(),
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![0; 128 * 128],
    })
    .unwrap();
    let mut terrain = Terrain::new(grid());
    terrain.insert_tile(tile).unwrap();
    terrain.set_layers(layers(blue_contrast)).unwrap();
    terrain
}

/// The world's table, in another order than the tile's slots.
fn layers(blue_contrast: f32) -> Vec<TerrainLayer> {
    vec![
        TerrainLayer::new(TerrainLayerId(14), "green", [0.0, 0.8, 0.1]),
        TerrainLayer {
            height_blend_contrast: blue_contrast,
            ..TerrainLayer::new(TerrainLayerId(11), "blue", [0.05, 0.1, 0.9])
        },
        TerrainLayer::new(TerrainLayerId(10), "red", [0.9, 0.1, 0.05]),
    ]
}

fn srgb(linear: f32) -> f32 {
    let c = linear.clamp(0.0, 1.0);
    let encoded = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    encoded * 255.0
}

/// The albedo the feature should write at world `(x, z)` of the painted terrain: the CPU
/// blend of the layers at that sample's weights, as 8-bit sRGB.
fn expected_albedo(x: usize, z: usize, table: &[TerrainLayer]) -> [f32; 3] {
    let layer = |id: u16| table.iter().find(|l| l.id == TerrainLayerId(id));
    let mut weights = [0.0f32; 8];
    if z < 100 {
        let red = f32::from(red_weight(x)) / 255.0;
        (weights[0], weights[1]) = (red, 1.0 - red);
    } else {
        weights[4] = 1.0;
    }
    let slots = [10, 11, 12, 13, 14, 15, 16, 17].map(layer);
    blend_layers(weights, slots).0.map(srgb)
}

fn painted_view() -> View {
    camera(at(40.0, 150.0, 60.0), at(40.0, 0.0, 80.0))
}

#[test]
fn layers_blend_by_their_weights_into_the_albedo() {
    let ground = painted_terrain(0.0);
    let Some(mut rig) = Rig::new(&ground, short_ranges(), TerrainDebugView::Off) else {
        return;
    };
    let view = painted_view();
    let pixels = rig.render(&view);
    let table = layers(0.0);
    // Red, the ramp, blue, and green from the second weight plane. Samples on whole metres,
    // so the weights there are the texels themselves.
    for (x, z) in [
        (10, 30),
        (30, 40),
        (40, 30),
        (50, 60),
        (70, 30),
        (30, 110),
        (90, 120),
    ] {
        let (px, py) = rig
            .pixel_of(&view, at(x as f64, 0.0, z as f64))
            .unwrap_or_else(|| panic!("({x}, {z}) is off screen"));
        let got = pixels[(py * SIZE + px) as usize];
        let want = expected_albedo(x, z, &table);
        for channel in 0..3 {
            // A pixel is about a metre across: allow the ramp's change over that.
            assert!(
                (f32::from(got[channel]) - want[channel]).abs() <= 12.0,
                "({x}, {z}): {got:?} against {want:?}"
            );
        }
    }
    // The ends of the ramp are the layers' own colours to within rounding.
    let (px, py) = rig.pixel_of(&view, at(10.0, 0.0, 30.0)).unwrap();
    let red = pixels[(py * SIZE + px) as usize];
    let want = expected_albedo(10, 30, &table);
    assert!(
        (0..3).all(|c| (f32::from(red[c]) - want[c]).abs() <= 2.0),
        "{red:?}"
    );
}

#[test]
fn contrast_sharpens_a_layers_edge() {
    let view = painted_view();
    let mut blue_at_the_middle = Vec::new();
    for contrast in [0.0, 1.0] {
        let ground = painted_terrain(contrast);
        let Some(mut rig) = Rig::new(&ground, short_ranges(), TerrainDebugView::Off) else {
            return;
        };
        let pixels = rig.render(&view);
        let (px, py) = rig.pixel_of(&view, at(40.0, 0.0, 30.0)).unwrap();
        let got = pixels[(py * SIZE + px) as usize];
        let want = expected_albedo(40, 30, &layers(contrast));
        assert!(
            (0..3).all(|c| (f32::from(got[c]) - want[c]).abs() <= 12.0),
            "contrast {contrast}: {got:?} against {want:?}"
        );
        blue_at_the_middle.push(got[2]);
    }
    // Halfway along the ramp the soft blue layer shows; the sharp one has not come in yet.
    assert!(
        blue_at_the_middle[0] > 150 && blue_at_the_middle[1] < 100,
        "{blue_at_the_middle:?}"
    );
}

#[test]
fn the_weights_view_shows_the_first_plane() {
    let ground = painted_terrain(0.0);
    let Some(mut rig) = Rig::new(&ground, short_ranges(), TerrainDebugView::Weights) else {
        return;
    };
    let view = painted_view();
    let pixels = rig.render(&view);
    let mut at_point = |x: f64, z: f64| {
        let (px, py) = rig.pixel_of(&view, at(x, 0.0, z)).unwrap();
        pixels[(py * SIZE + px) as usize]
    };
    // Slot 0 is red, slot 1 green; the second plane's ground has no weight in the first.
    assert_eq!(at_point(10.0, 30.0), [255, 0, 0, 255]);
    assert_eq!(at_point(70.0, 30.0), [0, 255, 0, 255]);
    assert_eq!(at_point(30.0, 110.0)[..3], [0, 0, 0]);
}

// ---------- The terrain material domain (MAT-10) ----------

/// Flat ground over cell (8, 8) whose first two layer slots (layers 20 and 21) have the
/// weights `weights` gives for a sample.
fn two_layer_terrain(
    table: Vec<TerrainLayer>,
    weights: impl Fn(usize, usize) -> [u8; 2],
) -> Terrain {
    let n = 129usize;
    let mut texels = vec![[0u8; 4]; 2 * n * n];
    for j in 0..n {
        for i in 0..n {
            let [a, b] = weights(i, j);
            texels[j * n + i] = [a, b, 0, 0];
        }
    }
    let tile = HeightfieldTile::new(TileParts {
        cell: CellId::new(0, 8, 8, 0).unwrap(),
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: -5,
        height_offset_steps: 0,
        heights: vec![0; n * n],
        normals: vec![OctNormal16::encode(Vec3::Y); n * n],
        weights: texels,
        layer_ids: vec![TerrainLayerId(20), TerrainLayerId(21)],
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![0; 128 * 128],
    })
    .unwrap();
    let mut terrain = Terrain::new(grid());
    terrain.insert_tile(tile).unwrap();
    terrain.set_layers(table).unwrap();
    terrain
}

/// A map of `MAP_SIZE` texels a side in four quarters: north-west, north-east, south-west,
/// south-east.
fn quarters(colours: [[u8; 4]; 4]) -> Vec<u8> {
    let n = MAP_SIZE as usize;
    let mut out = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            out.extend_from_slice(&colours[usize::from(y >= n / 2) * 2 + usize::from(x >= n / 2)]);
        }
    }
    out
}

fn linear(srgb8: u8) -> f32 {
    let c = f32::from(srgb8) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// A view straight down on the 64 m around (32, 32): half a metre a pixel.
fn close_view() -> View {
    camera(at(32.0, 77.0, 32.0), at(32.0, 0.0, 32.001))
}

fn oct_decode(e: [f32; 2]) -> [f32; 3] {
    let mut n = [e[0], e[1], 1.0 - e[0].abs() - e[1].abs()];
    let t = (-n[2]).max(0.0);
    n[0] += if n[0] >= 0.0 { -t } else { t };
    n[1] += if n[1] >= 0.0 { -t } else { t };
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    n.map(|c| c / len)
}

#[test]
fn a_layers_colour_map_shows_on_the_ground_where_its_tiling_puts_it() {
    // One layer, one repeat every 32 m: its map's quarters are 16 m squares.
    let layer = TerrainLayer {
        tiling_m: 32.0,
        ..TerrainLayer::new(TerrainLayerId(20), "tiles", [1.0, 0.5, 0.25])
    };
    let ground = two_layer_terrain(vec![layer.clone()], |_, _| [255, 0]);
    let colours = [
        [255, 255, 255, 255],
        [255, 40, 40, 255],
        [40, 255, 40, 255],
        [40, 40, 255, 255],
    ];
    let map = quarters(colours);
    let Some(mut rig) = Rig::with(&ground, short_ranges(), TerrainDebugView::Off, |feature| {
        feature
            .set_layer_maps(
                TerrainLayerId(20),
                &TerrainLayerMaps {
                    size: MAP_SIZE,
                    base_color: Some(&map),
                    ..TerrainLayerMaps::default()
                },
            )
            .unwrap();
    }) else {
        return;
    };
    let view = close_view();
    let pixels = rig.render(&view);
    // The world origin is a whole number of repeats from the window's anchor, so the map's
    // north-west corner is at (0, 0): u runs east and v south. The second repeat starts at
    // 32 m.
    for (x, z, quarter) in [
        (8.0, 8.0, 0),
        (24.0, 8.0, 1),
        (8.0, 24.0, 2),
        (24.0, 24.0, 3),
        (40.0, 8.0, 0),
        (56.0, 8.0, 1),
        (40.0, 56.0, 2),
        (8.0, 40.0, 0),
    ] {
        let (px, py) = rig.pixel_of(&view, at(x, 0.0, z)).unwrap();
        let got = pixels[(py * SIZE + px) as usize];
        // standard.terrain: the layer's colour times the map's.
        for channel in 0..3 {
            let want = srgb(layer.base_color[channel] * linear(colours[quarter][channel]));
            assert!(
                (f32::from(got[channel]) - want).abs() <= 3.0,
                "({x}, {z}): {got:?}, channel {channel} should be {want}"
            );
        }
    }
    let counters = rig.runtime.lock().unwrap().counters();
    assert_eq!((counters.terrain_stages, counters.terrain_fallback), (1, 0));
}

#[test]
fn a_height_map_decides_a_blend_between_layers_with_contrast() {
    // Two layers at even weight everywhere, both with full contrast. The first has a
    // surface map: high in its west half, low in its east half, rough in the north and
    // smooth in the south, metal in the south-east.
    let table = vec![
        TerrainLayer {
            tiling_m: 32.0,
            height_blend_contrast: 1.0,
            roughness: 1.0,
            ..TerrainLayer::new(TerrainLayerId(20), "stones", [0.9, 0.1, 0.05])
        },
        TerrainLayer {
            height_blend_contrast: 1.0,
            roughness: 0.3,
            ..TerrainLayer::new(TerrainLayerId(21), "sand", [0.05, 0.1, 0.9])
        },
    ];
    let ground = two_layer_terrain(table.clone(), |_, _| [128, 128]);
    // Occlusion, roughness, metallic, height.
    let texels = [
        [255, 255, 0, 230],
        [255, 255, 0, 25],
        [128, 51, 0, 230],
        [255, 51, 255, 25],
    ];
    let map = quarters(texels);
    let Some(mut rig) = Rig::with(&ground, short_ranges(), TerrainDebugView::Off, |feature| {
        feature
            .set_layer_maps(
                TerrainLayerId(20),
                &TerrainLayerMaps {
                    size: MAP_SIZE,
                    surface: Some(&map),
                    ..TerrainLayerMaps::default()
                },
            )
            .unwrap();
    }) else {
        return;
    };
    let view = close_view();
    let pixels = rig.render(&view);
    let normals = rig.render_normals(&view);
    let weight = 128.0 / 255.0;
    for (x, z, quarter) in [
        (8.0, 8.0, 0),
        (24.0, 8.0, 1),
        (8.0, 24.0, 2),
        (24.0, 24.0, 3),
    ] {
        let unorm = |v: u8| f32::from(v) / 255.0;
        let [occlusion, roughness, metallic, height] = texels[quarter].map(unorm);
        let stones = twin::Surface {
            roughness: table[0].roughness * roughness,
            metallic,
            occlusion,
            height,
            ..twin::Surface::flat(table[0].base_color, 0.0)
        };
        let sand = twin::Surface::flat(table[1].base_color, table[1].roughness);
        let want = twin::blend([
            (stones, twin::share(weight, 1.0, stones.height)),
            (sand, twin::share(weight, 1.0, sand.height)),
        ]);
        let (px, py) = rig.pixel_of(&view, at(x, 0.0, z)).unwrap();
        let at_pixel = (py * SIZE + px) as usize;
        let got = pixels[at_pixel];
        for channel in 0..3 {
            assert!(
                (f32::from(got[channel]) - srgb(want.base_color[channel])).abs() <= 3.0,
                "({x}, {z}): {got:?} against {:?}",
                want.base_color.map(srgb)
            );
        }
        // Albedo alpha is the occlusion; the normal target's z and w the roughness and
        // metallic.
        assert!(
            (f32::from(got[3]) / 255.0 - want.occlusion).abs() <= 0.02,
            "{got:?}"
        );
        let material = normals[at_pixel];
        assert!((material[2] - want.roughness).abs() <= 0.02, "{material:?}");
        assert!((material[3] - want.metallic).abs() <= 0.02, "{material:?}");
        // Where the stones stand high they take the point; where they are low the sand
        // does.
        let stones_win = quarter % 2 == 0;
        assert_eq!(got[0] > 200, stones_win, "({x}, {z}): {got:?}");
        assert_eq!(got[2] > 200, !stones_win, "({x}, {z}): {got:?}");
    }
}

#[test]
fn a_normal_map_tilts_the_grounds_normal_east_and_north() {
    let layer = TerrainLayer {
        tiling_m: 32.0,
        ..TerrainLayer::new(TerrainLayerId(20), "ridges", [0.5, 0.5, 0.5])
    };
    let ground = two_layer_terrain(vec![layer], |_, _| [255, 0]);
    // Flat, leaning to +x, leaning to +y, leaning to -x: (0.6, 0, 0.8) is 204 and 230.
    let texels = [
        [128, 128, 255, 255],
        [204, 128, 230, 255],
        [128, 204, 230, 255],
        [51, 128, 230, 255],
    ];
    let map = quarters(texels);
    let Some(mut rig) = Rig::with(&ground, short_ranges(), TerrainDebugView::Off, |feature| {
        feature
            .set_layer_maps(
                TerrainLayerId(20),
                &TerrainLayerMaps {
                    size: MAP_SIZE,
                    normal: Some(&map),
                    ..TerrainLayerMaps::default()
                },
            )
            .unwrap();
    }) else {
        return;
    };
    let view = close_view();
    let normals = rig.render_normals(&view);
    for (x, z, quarter) in [
        (8.0, 8.0, 0),
        (24.0, 8.0, 1),
        (8.0, 24.0, 2),
        (24.0, 24.0, 3),
    ] {
        let texel = texels[quarter];
        let t: [f32; 3] = std::array::from_fn(|i| f32::from(texel[i]) / 255.0 * 2.0 - 1.0);
        let len = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
        let want = twin::world_normal([0.0, 1.0, 0.0], t.map(|c| c / len));
        let (px, py) = rig.pixel_of(&view, at(x, 0.0, z)).unwrap();
        let stored = normals[(py * SIZE + px) as usize];
        let got = oct_decode([stored[0], stored[1]]);
        for axis in 0..3 {
            assert!(
                (got[axis] - want[axis]).abs() <= 0.02,
                "({x}, {z}): {got:?} against {want:?}"
            );
        }
    }
    // East is world +X and the map's +y is north, world -Z.
    let (px, py) = rig.pixel_of(&view, at(24.0, 0.0, 8.0)).unwrap();
    let east = normals[(py * SIZE + px) as usize];
    assert!(oct_decode([east[0], east[1]])[0] > 0.5);
    let (px, py) = rig.pixel_of(&view, at(8.0, 0.0, 24.0)).unwrap();
    let north = normals[(py * SIZE + px) as usize];
    assert!(oct_decode([north[0], north[1]])[2] < -0.5);
}

/// A terrain material of its own: each layer's colour map times the layer's weight, tinted
/// by a parameter, with the surface's uv (the ground in metres) lighting a stripe every
/// 16 m.
fn striped_material() -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Terrain);
    graph.parameters = vec![ParameterDecl::color("tint", [1.0; 4])];
    let g = &mut graph;
    let tint = g.add(NodeOp::Parameter {
        name: "tint".into(),
    });
    let map = g.add(NodeOp::TerrainLayerTexture {
        map: TerrainMap::BaseColor,
    });
    let tinted = g.add(NodeOp::Multiply);
    g.connect(tint, "out", tinted, "a");
    g.connect(map, "rgba", tinted, "b");
    // fract(uv.x / 16) under a half: the stripe.
    let uv = g.add(NodeOp::TexCoord);
    let x = g.add(NodeOp::Swizzle { mask: "x".into() });
    g.connect(uv, "out", x, "x");
    let sixteenth = g.add(NodeOp::Constant {
        value: vec![1.0 / 16.0],
    });
    let scaled = g.add(NodeOp::Multiply);
    g.connect(x, "out", scaled, "a");
    g.connect(sixteenth, "out", scaled, "b");
    let phase = g.add(NodeOp::Fract);
    g.connect(scaled, "out", phase, "x");
    let half = g.add(NodeOp::Constant { value: vec![0.5] });
    let stripe = g.add(NodeOp::Step);
    g.connect(half, "out", stripe, "edge");
    g.connect(phase, "out", stripe, "x");
    let lit = g.add(NodeOp::Multiply);
    g.connect(tinted, "out", lit, "a");
    g.connect(stripe, "out", lit, "b");
    let rgb = g.add(NodeOp::Swizzle { mask: "rgb".into() });
    g.connect(lit, "out", rgb, "x");
    g.connect_output(rgb, "out", "base_color");
    let rough = g.add(NodeOp::Constant { value: vec![0.25] });
    g.connect_output(rough, "out", "roughness");
    Material::new("striped", graph)
}

#[test]
fn a_terrain_material_of_ones_own_draws_the_ground_and_the_cook_has_its_pipeline() {
    let layer = TerrainLayer::new(TerrainLayerId(20), "plain", [0.2, 0.2, 0.2]);
    let ground = two_layer_terrain(vec![layer], |_, _| [255, 0]);
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    // With the fallback off, pipelines compile before anything draws.
    let settings = MaterialSettings {
        uber_fallback: false,
        ..MaterialSettings::default()
    };
    let mut rig = Rig::on(
        &device,
        settings,
        &ground,
        short_ranges(),
        TerrainDebugView::Off,
        |_| {},
    );
    let id = {
        let mut runtime = rig.runtime.lock().unwrap();
        runtime.add_material(striped_material()).unwrap();
        let instance = MaterialInstance::new("striped.green", "striped")
            .with("tint", ParameterValue::Vec4([0.0, 1.0, 0.0, 1.0]));
        runtime.add_instance(rig.r.scene_mut(), instance).unwrap()
    };
    let view = close_view();
    // Until the feature is told, the ground is standard.terrain: the layer's grey.
    let grey = rig.render(&view);
    let (px, py) = rig.pixel_of(&view, at(12.0, 0.0, 30.0)).unwrap();
    let pixel = grey[(py * SIZE + px) as usize];
    assert!(
        pixel[0] == pixel[1] && pixel[1] == pixel[2] && pixel[0] > 100,
        "{pixel:?}"
    );
    assert_eq!(
        rig.runtime.lock().unwrap().status("striped.green"),
        Some(InstanceStatus::Ready)
    );
    // The window's corner is a whole number of 1,024 m from the world's origin less 384 m,
    // so the ground's uv there is world x plus 640 m: a whole number of the 16 m stripes.
    // Stripes are lit over the second half of each: x in 8..16, 24..32 and so on.
    rig.surface.set_material(Some(id));
    let pixels = rig.render(&view);
    let roughness = rig.render_normals(&view);
    for (x, lit) in [
        (4.0, false),
        (12.0, true),
        (20.0, false),
        (28.0, true),
        (44.0, true),
    ] {
        let (px, py) = rig.pixel_of(&view, at(x, 0.0, 30.0)).unwrap();
        let got = pixels[(py * SIZE + px) as usize];
        // The layer has no colour map (white), the tint is green, and the layer's own
        // colour is not in this material.
        let want = if lit { [0, 255, 0] } else { [0, 0, 0] };
        assert_eq!(got[..3], want, "x = {x}");
        assert!((roughness[(py * SIZE + px) as usize][2] - 0.25).abs() < 0.01);
    }
    let counters = rig.runtime.lock().unwrap().counters();
    assert_eq!(counters.terrain_fallback, 0);
    // A parameter change reaches the ground at the next frame.
    rig.runtime
        .lock()
        .unwrap()
        .set_parameter(
            "striped.green",
            "tint",
            ParameterValue::Vec4([1.0, 0.0, 1.0, 1.0]),
        )
        .unwrap();
    let pixels = rig.render(&view);
    let (px, py) = rig.pixel_of(&view, at(12.0, 0.0, 30.0)).unwrap();
    assert_eq!(pixels[(py * SIZE + px) as usize][..3], [255, 0, 255]);

    // The runtime's manifest and a cook with no device agree, and both hold the terrain
    // pipelines: the material's and the standard one.
    let from_runtime = rig.runtime.lock().unwrap().pso_manifest().unwrap();
    let mut cook = PsoCook::new(settings);
    cook.add_terrain_stage(terrain_stage()).unwrap();
    cook.add_material(striped_material()).unwrap();
    let from_cook = cook.manifest().unwrap();
    assert_eq!(from_cook.to_ron().unwrap(), from_runtime.to_ron().unwrap());
    let labels: Vec<&str> = from_cook.records.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "materials.striped.terrain.cdlod",
            "materials.fallback.terrain.cdlod"
        ]
    );

    // An id that names no terrain material draws no ground.
    let opaque = {
        let mut runtime = rig.runtime.lock().unwrap();
        runtime
            .add_material(euc_materials::standard_material(MaterialDomain::Surface))
            .unwrap();
        runtime
            .add_instance(
                rig.r.scene_mut(),
                MaterialInstance::new("wall", euc_materials::STANDARD_OPAQUE),
            )
            .unwrap()
    };
    rig.surface.set_material(Some(opaque));
    assert!(rig.render(&view).iter().all(|p| !drawn(p)));
    rig.surface.set_material(None);
    let back = rig.render(&view);
    let (px, py) = rig.pixel_of(&view, at(12.0, 0.0, 30.0)).unwrap();
    assert!(drawn(&back[(py * SIZE + px) as usize]));
}

#[test]
fn the_ground_is_standard_terrain_while_its_material_compiles() {
    let layer = TerrainLayer::new(TerrainLayerId(20), "plain", [0.2, 0.2, 0.2]);
    let ground = two_layer_terrain(vec![layer], |_, _| [255, 0]);
    let Some(mut rig) = Rig::new(&ground, short_ranges(), TerrainDebugView::Off) else {
        return;
    };
    let id = {
        let mut runtime = rig.runtime.lock().unwrap();
        runtime.add_material(striped_material()).unwrap();
        runtime
            .add_instance(
                rig.r.scene_mut(),
                MaterialInstance::new("striped.white", "striped"),
            )
            .unwrap()
    };
    rig.surface.set_material(Some(id));
    let view = close_view();
    // Whether or not the pipeline is ready on this first frame, the ground is all there:
    // the layer's grey from standard.terrain, or the material's stripes.
    let first = rig.render(&view);
    let first_fallback = rig.runtime.lock().unwrap().counters().terrain_fallback;
    let (px, py) = rig.pixel_of(&view, at(12.0, 0.0, 30.0)).unwrap();
    let pixel = first[(py * SIZE + px) as usize];
    if first_fallback > 0 {
        assert!(
            pixel[0] == pixel[1] && pixel[0] > 100 && pixel[0] < 255,
            "{pixel:?}"
        );
    } else {
        assert_eq!(pixel[..3], [255, 255, 255]);
    }
    // Once it has compiled the material draws, and nothing falls back.
    rig.wait();
    rig.render(&view);
    let pixels = rig.render(&view);
    assert_eq!(pixels[(py * SIZE + px) as usize][..3], [255, 255, 255]);
    let (px, py) = rig.pixel_of(&view, at(4.0, 0.0, 30.0)).unwrap();
    assert_eq!(pixels[(py * SIZE + px) as usize][..3], [0, 0, 0]);
    assert_eq!(rig.runtime.lock().unwrap().counters().terrain_fallback, 0);
}
