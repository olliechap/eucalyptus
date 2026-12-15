//! Lit golden views of terrain (TERR-15): a test scene with lighting's sun and sky light, and
//! three views of it, each checked on numbers and held by a golden on a software driver:
//! the CDLOD terrain across levels of detail over rolling hills, painted layers, and textured
//! layers with colour, normal and surface maps. They return early without an adapter.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_TERRAIN_BLESS=1 cargo test -p euc_terrain_render --test lit` and review the PNGs.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_lighting::{LightDesc, LightingFeature, LightingHandle, SkyLight};
use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings, SharedRuntime};
use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, Mat4Ext, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, Renderer, RendererDesc, TextureRead, View, ViewId, SCENE_HDR,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_terrain::{HeightfieldTile, Terrain, TerrainLayer, TerrainLayerId, TileParts};
use euc_terrain_render::{
    LodConfig, TerrainDebugView, TerrainFeature, TerrainLayerMaps, TerrainRenderConfig,
};
use euc_verify::image::{flip, Image, DEFAULT_PPD};
use euc_world::{CellId, GridDesc};

const SIZE: u32 = 128;
const BLESS_ENV: &str = "EUC_TERRAIN_BLESS";
/// Texels a side of the layer maps.
const MAP_SIZE: u32 = 64;
/// The sun's illuminance in lux, and the sky light's radiance above and below the horizon.
const SUN_LUX: f32 = 100_000.0;
const SKY_UPPER: [f32; 3] = [2_500.0, 3_200.0, 4_500.0];
const SKY_LOWER: [f32; 3] = [900.0, 850.0, 800.0];

/// Copies `scene.hdr` out once lighting has written it.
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
            Format::Rgba16Float,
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
                let hdr = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.read_texture(t, TextureRead::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    if let Some(src) = hdr.and_then(|t| ctx.texture(t)) {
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

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Rolling hills, in metres, over world X and Z.
fn hills(x: f64, z: f64) -> f64 {
    12.0 * ((x * 0.021).sin() + (z * 0.017).cos()) + 4.0 * (x * 0.09 + z * 0.07).sin()
}

/// The ground's unit normal under [`hills`] at `(x, z)`.
fn hills_normal(x: f64, z: f64) -> Vec3 {
    let sx = (hills(x + 0.5, z) - hills(x - 0.5, z)) as f32;
    let sz = (hills(x, z + 0.5) - hills(x, z - 0.5)) as f32;
    Vec3::new(-sx, 1.0, -sz).normalize_or_zero()
}

/// The tile of cell `(cx, cz)` over `height`, with `layers` in its slots and `weights` per
/// sample (both planes).
fn tile(
    cx: u32,
    cz: u32,
    height: &impl Fn(f64, f64) -> f64,
    layers: &[TerrainLayerId],
    weights: &impl Fn(usize, usize) -> [[u8; 4]; 2],
) -> HeightfieldTile {
    let (x0, z0) = (
        f64::from(cx) * 128.0 - 1024.0,
        f64::from(cz) * 128.0 - 1024.0,
    );
    let n = 129usize;
    let (scale_log2, offset_steps) = (-5i8, -64 * 32);
    let mut heights = Vec::with_capacity(n * n);
    let mut normals = Vec::with_capacity(n * n);
    let mut texels = vec![[0u8; 4]; 2 * n * n];
    for j in 0..n {
        for i in 0..n {
            let (x, z) = (x0 + i as f64, z0 + j as f64);
            heights.push((height(x, z) * 32.0 - f64::from(offset_steps)).round() as u16);
            let sx = (height(x + 0.5, z) - height(x - 0.5, z)) as f32;
            let sz = (height(x, z + 0.5) - height(x, z - 0.5)) as f32;
            normals.push(OctNormal16::encode(
                Vec3::new(-sx, 1.0, -sz).normalize_or_zero(),
            ));
            let [a, b] = weights(i, j);
            texels[j * n + i] = a;
            texels[n * n + j * n + i] = b;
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
        weights: texels,
        layer_ids: layers.to_vec(),
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![0; 128 * 128],
    })
    .unwrap()
}

/// The scene: materials, lighting with a sun from `to_sun` and a sky light, the terrain
/// feature after `setup`, and the grab.
struct Scene {
    r: Renderer,
    runtime: SharedRuntime,
    lighting: LightingHandle,
    grab: Arc<Mutex<Option<Texture>>>,
}

impl Scene {
    fn new(
        terrain: &Terrain,
        lod: LodConfig,
        to_sun: Vec3,
        setup: impl FnOnce(&mut TerrainFeature),
    ) -> Option<Scene> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
            .expect("materials")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        let lighting = LightingFeature::new();
        let handle = lighting.handle();
        r.add_feature(Box::new(lighting)).expect("lighting");
        handle.set_light(1, LightDesc::directional(-to_sun, SUN_LUX));
        handle.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: SKY_UPPER,
            lower_hemisphere_color: SKY_LOWER,
        });
        let mut feature = TerrainFeature::new(
            runtime.clone(),
            TerrainRenderConfig {
                pool_slots: 32,
                lod,
                debug_view: TerrainDebugView::Off,
                layer_map_size: MAP_SIZE,
                ..TerrainRenderConfig::default()
            },
        );
        feature.sync(terrain);
        setup(&mut feature);
        r.add_feature(Box::new(feature)).expect("terrain");
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        Some(Scene {
            r,
            runtime,
            lighting: handle,
            grab,
        })
    }

    /// Renders `view` once the materials have compiled and returns `scene.hdr`, in nits,
    /// row by row.
    fn render(&mut self, view: &View) -> Vec<[f32; 3]> {
        let frame = |r: &mut Renderer| {
            r.render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        };
        frame(&mut self.r);
        self.runtime
            .lock()
            .unwrap()
            .wait_idle(Duration::from_secs(300));
        // A second frame draws with the compiled pipelines and settled shadows.
        frame(&mut self.r);
        frame(&mut self.r);
        let errors = self.r.device().take_validation_errors();
        assert!(errors.is_empty(), "{errors:?}");
        assert!(self.lighting.sun().is_some(), "lighting has the sun");
        let texture = self.grab.lock().unwrap().expect("grab texture");
        self.r
            .device()
            .read_texture_f32(texture)
            .expect("read back")
            .iter()
            .map(|p| [p[0], p[1], p[2]])
            .collect()
    }

    /// The pixel a world point lands on in `view`, if it is on screen.
    fn pixel_of(&mut self, view: &View, p: WorldPos) -> Option<usize> {
        let origin = self.r.scene_mut().origin();
        let clip = view.view_proj(origin).clip_point(p.relative_to(origin));
        if clip[3] <= 0.0 {
            return None;
        }
        let x = (clip[0] / clip[3] * 0.5 + 0.5) * SIZE as f32;
        let y = (0.5 - clip[1] / clip[3] * 0.5) * SIZE as f32;
        (x >= 0.0 && y >= 0.0 && x < SIZE as f32 && y < SIZE as f32)
            .then_some(y as usize * SIZE as usize + x as usize)
    }
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Nits to display: exposure, a soft shoulder, then the sRGB curve.
fn tonemap(radiance: &[[f32; 3]], exposure: f32) -> Image {
    let mut rgba = Vec::with_capacity(radiance.len() * 4);
    for px in radiance {
        for c in px {
            let v = 1.0 - (-c.max(0.0) * exposure * 1.5).exp();
            let srgb = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            rgba.push((srgb.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
        rgba.push(255);
    }
    Image::new(SIZE, SIZE, rgba).expect("image")
}

/// The exposure that puts the frame's mean over drawn pixels at middle grey.
fn exposure_of(radiance: &[[f32; 3]]) -> f32 {
    let lit: Vec<f32> = radiance
        .iter()
        .map(|p| luma(*p))
        .filter(|l| *l > 0.0)
        .collect();
    let mean = lit.iter().sum::<f32>() / lit.len().max(1) as f32;
    0.18 / mean.max(1e-3)
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"))
}

/// On a software driver, compares the tonemapped frame with golden `name`, or writes it when
/// blessing.
fn against_golden(device: &Device, name: &str, radiance: &[[f32; 3]]) {
    let image = tonemap(radiance, exposure_of(radiance));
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
    let result = flip(&golden, &image, DEFAULT_PPD, &[]).expect("flip");
    // The threshold the environment's goldens use for a scene against its approved golden.
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

/// Four levels that change within a few tens of metres, so one view crosses several.
fn short_ranges() -> LodConfig {
    LodConfig::new(&[45.0, 60.0, 80.0, 400.0], 0.3).unwrap()
}

/// The CDLOD terrain over rolling hills, seen across its levels of detail under a morning
/// sun: every pixel below the far hills is lit ground (no cracks show as the black behind),
/// and slopes turned to the sun are brighter than slopes turned away.
#[test]
fn lit_terrain_across_levels_of_detail() {
    let mut ground = Terrain::new(grid());
    let unpainted = |_: usize, _: usize| [[0; 4]; 2];
    for cz in 6..10 {
        for cx in 6..10 {
            ground
                .insert_tile(tile(cx, cz, &hills, &[TerrainLayerId(0)], &unpainted))
                .unwrap();
        }
    }
    let to_sun = Vec3::new(0.6, 0.45, -0.3).normalize_or_zero();
    let Some(mut scene) = Scene::new(&ground, short_ranges(), to_sun, |_| {}) else {
        return;
    };
    let view = camera(at(-150.0, 45.0, 150.0), at(60.0, 0.0, -60.0));
    let image = scene.render(&view);
    // The lower half of the frame is ground at every pixel.
    let row = SIZE as usize;
    for (i, p) in image.iter().enumerate().skip(row * row / 2) {
        assert!(
            luma(*p) > 0.0,
            "pixel ({}, {}) is not lit ground",
            i % row,
            i / row
        );
    }
    // Ground points on screen, by how squarely they face the sun: the quarter that faces it
    // most is brighter on average than the quarter that faces it least.
    let mut points = Vec::new();
    for z in (-200..=100).step_by(6) {
        for x in (-200..=200).step_by(6) {
            let (x, z) = (f64::from(x), f64::from(z));
            if let Some(pixel) = scene.pixel_of(&view, at(x, hills(x, z), z)) {
                points.push((hills_normal(x, z).dot(to_sun), luma(image[pixel])));
            }
        }
    }
    assert!(points.len() > 400, "{} points on screen", points.len());
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let quarter = points.len() / 4;
    let mean = |part: &[(f32, f32)]| part.iter().map(|p| p.1).sum::<f32>() / part.len() as f32;
    let (away, toward) = (
        mean(&points[..quarter]),
        mean(&points[points.len() - quarter..]),
    );
    let (least, most) = (points[quarter].0, points[points.len() - quarter].0);
    assert!(
        toward > 1.2 * away,
        "facing above {most}: {toward} nits; below {least}: {away} nits"
    );
    against_golden(scene.r.device(), "terrain_lod_lit", &image);
}

/// Flat ground over cell (8, 8) whose slots hold `layers` with the weights `weights` gives.
fn flat_painted(
    layers: &[TerrainLayerId],
    table: Vec<TerrainLayer>,
    weights: impl Fn(usize, usize) -> [[u8; 4]; 2],
) -> Terrain {
    let mut terrain = Terrain::new(grid());
    terrain
        .insert_tile(tile(8, 8, &|_, _| 0.0, layers, &weights))
        .unwrap();
    terrain.set_layers(table).unwrap();
    terrain
}

/// Painted layers under the sun: red fading into blue along X, green beyond z = 100. On flat
/// ground every pixel's light is the same, so each colour comes back in proportion to its
/// layer's albedo.
#[test]
fn lit_painted_layers() {
    let red_weight = |x: usize| (255.0 * ((60.0 - x as f32) / 40.0).clamp(0.0, 1.0)) as u8;
    let ground = flat_painted(
        &[TerrainLayerId(10), TerrainLayerId(11), TerrainLayerId(14)],
        vec![
            TerrainLayer::new(TerrainLayerId(14), "green", [0.05, 0.6, 0.1]),
            TerrainLayer::new(TerrainLayerId(11), "blue", [0.05, 0.1, 0.7]),
            TerrainLayer::new(TerrainLayerId(10), "red", [0.7, 0.1, 0.05]),
        ],
        |i, j| {
            if j < 100 {
                let red = red_weight(i);
                [[red, 255 - red, 0, 0], [0; 4]]
            } else {
                [[0, 0, 255, 0], [0; 4]]
            }
        },
    );
    let to_sun = Vec3::new(0.3, 0.7, 0.4).normalize_or_zero();
    let Some(mut scene) = Scene::new(&ground, short_ranges(), to_sun, |_| {}) else {
        return;
    };
    let view = camera(at(40.0, 120.0, 150.0), at(50.0, 0.0, 60.0));
    let image = scene.render(&view);
    let mut sample = |x: f64, z: f64| {
        let pixel = scene
            .pixel_of(&view, at(x, 0.0, z))
            .unwrap_or_else(|| panic!("({x}, {z}) is off screen"));
        image[pixel]
    };
    let (red, blue, green) = (sample(10.0, 30.0), sample(80.0, 30.0), sample(40.0, 115.0));
    assert!(red[0] > 4.0 * red[2] && red[0] > 4.0 * red[1], "{red:?}");
    assert!(blue[2] > 4.0 * blue[0], "{blue:?}");
    assert!(
        green[1] > 4.0 * green[0] && green[1] > 4.0 * green[2],
        "{green:?}"
    );
    // The same light on each: red's red against green's green is the albedos' ratio.
    let ratio = red[0] / green[1];
    assert!((ratio / (0.7 / 0.6) - 1.0).abs() < 0.15, "{ratio}");
    against_golden(scene.r.device(), "terrain_painted_lit", &image);
}

/// A map in four quarters: north-west, north-east, south-west, south-east.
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

/// Textured layers under a low sun from the east: a stone layer with colour, normal and
/// surface maps over sand. The quarter whose normals lean east, toward the sun, is brighter
/// than the one leaning west.
#[test]
fn lit_textured_layers() {
    let table = vec![
        TerrainLayer {
            tiling_m: 32.0,
            height_blend_contrast: 0.5,
            ..TerrainLayer::new(TerrainLayerId(20), "stones", [0.8, 0.75, 0.7])
        },
        TerrainLayer {
            roughness: 0.9,
            ..TerrainLayer::new(TerrainLayerId(21), "sand", [0.75, 0.6, 0.35])
        },
    ];
    // Stones everywhere but a band of sand along z from 40 to 48.
    let ground = flat_painted(&[TerrainLayerId(20), TerrainLayerId(21)], table, |_, j| {
        if (40..48).contains(&j) {
            [[0, 255, 0, 0], [0; 4]]
        } else {
            [[255, 0, 0, 0], [0; 4]]
        }
    });
    let colour = quarters([
        [255, 255, 255, 255],
        [230, 200, 180, 255],
        [200, 220, 255, 255],
        [255, 230, 200, 255],
    ]);
    // Flat, leaning east (+x), leaning north, leaning west.
    let normal = quarters([
        [128, 128, 255, 255],
        [204, 128, 230, 255],
        [128, 204, 230, 255],
        [51, 128, 230, 255],
    ]);
    // Occlusion, roughness, metallic, height.
    let surface = quarters([
        [255, 200, 0, 128],
        [230, 120, 0, 200],
        [200, 255, 0, 60],
        [255, 160, 0, 128],
    ]);
    let to_sun = Vec3::new(1.0, 0.35, 0.1).normalize_or_zero();
    let Some(mut scene) = Scene::new(&ground, short_ranges(), to_sun, |feature| {
        feature
            .set_layer_maps(
                TerrainLayerId(20),
                &TerrainLayerMaps {
                    size: MAP_SIZE,
                    base_color: Some(&colour),
                    normal: Some(&normal),
                    surface: Some(&surface),
                },
            )
            .unwrap();
    }) else {
        return;
    };
    let view = camera(at(32.0, 60.0, 80.0), at(32.0, 0.0, 28.0));
    let image = scene.render(&view);
    // Quarters repeat every 32 m: (24, 8) leans east, (24, 24) leans west.
    let mut sample = |x: f64, z: f64| {
        let pixel = scene
            .pixel_of(&view, at(x, 0.0, z))
            .unwrap_or_else(|| panic!("({x}, {z}) is off screen"));
        luma(image[pixel])
    };
    let (east, west) = (sample(24.0, 8.0), sample(24.0, 24.0));
    assert!(east > 1.3 * west, "east {east}, west {west}");
    against_golden(scene.r.device(), "terrain_textured_lit", &image);
}
