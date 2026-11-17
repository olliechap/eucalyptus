//! GPU tests of the terrain feature on whatever adapter is present (lavapipe in CI). Each
//! renders offscreen and reads the G-buffer's albedo back after the terrain pass. They
//! return early without an adapter.

use std::sync::{Arc, Mutex};

use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, Mat4Ext, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, Renderer, RendererDesc, TextureRead, View, ViewId, GBUFFER_ALBEDO,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_terrain::{HeightfieldTile, Terrain, TerrainLayer, TerrainLayerId, TileParts};
use euc_terrain_render::{
    blend_layers, LodConfig, TerrainDebugView, TerrainFeature, TerrainRenderConfig,
};
use euc_world::{CellId, GridDesc};

const SIZE: u32 = 128;

/// Copies `gbuffer.albedo` out once the terrain has drawn.
struct Grab(Arc<Mutex<Option<Texture>>>);

impl RenderFeature for Grab {
    fn name(&self) -> &'static str {
        "test.grab"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        *self.0.lock().unwrap() = Some(ctx.device.create_texture(&TextureDesc::d2(
            "test.grab",
            SIZE,
            SIZE,
            Format::Rgba8UnormSrgb,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(target) = *self.0.lock().unwrap() else {
            return;
        };
        graph.add_pass(
            "test.grab",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let albedo = pass
                    .texture(GBUFFER_ALBEDO)
                    .map(|t| pass.read_texture(t, TextureRead::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    if let Some(src) = albedo.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(SIZE, SIZE);
                        ctx.encoder.copy_texture(src, &region, target, &region);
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

struct Rig {
    r: Renderer,
    grab: Arc<Mutex<Option<Texture>>>,
}

impl Rig {
    fn new(terrain: &Terrain, lod: LodConfig, debug_view: TerrainDebugView) -> Option<Rig> {
        let device = Device::headless().ok()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let mut feature = TerrainFeature::new(TerrainRenderConfig {
            pool_slots: 32,
            lod,
            debug_view,
        });
        feature.sync(terrain);
        assert_eq!(feature.pooled_tiles(), terrain.tile_count());
        r.add_feature(Box::new(feature)).expect("terrain");
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        Some(Rig { r, grab })
    }

    /// Renders `view` and returns the albedo, row by row.
    fn render(&mut self, view: &View) -> Vec<[u8; 4]> {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        let texture = self.grab.lock().unwrap().expect("grab texture");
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
