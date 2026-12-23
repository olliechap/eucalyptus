//! GPU tests of the physically based atmosphere (ENV-03) on whatever adapter is present
//! (lavapipe in CI). The LUTs, the sky, aerial perspective and the stars are compared with the
//! CPU model in `euc_env_render::atmosphere`; the sky at twelve sun elevations is compared with a
//! CPU reference image and, on a software driver, with the PNGs in `tests/goldens/`. Each test
//! returns early without an adapter.
//!
//! After a deliberate change to the look, rewrite the goldens on the software driver with
//! `EUC_ENV_BLESS=1 cargo test -p euc_env_render --test atmosphere` and review the PNGs.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use euc_env_render::{
    aerial_perspective, atmosphere_radiance, sky_view_texel, star_basis, star_direction,
    star_illuminance_lux, AtmosphereLuts, AtmosphereOutputs, AtmosphereSky, EnvironmentFeature,
    EnvironmentHandle, FogSettings, SkyInputs, SkyViewFrame, Star, StarCatalogue,
    AERIAL_VOLUME_SIZE, ATMOSPHERE_PASS, MULTI_SCATTER_LUT_SIZE, SKY_VIEW_LUT_SIZE, STARS_PASS,
    TRANSMITTANCE_LUT_SIZE,
};
use euc_env_render::{
    capture_sky, cube_mip_size, cube_texel_direction, sky_cube_texel, SkySh, SKY_CUBEMAP_MIPS,
    SKY_CUBEMAP_SIZE,
};
use euc_lighting::{LightingFeature, LightingHandle, ShL2};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, FrameInput, GeometryId, InsertionPoint, InstanceDesc, MaterialParams, MeshData,
    PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer, RendererDesc,
    TextureRead, TextureWrite, View, ViewId, SCENE_HDR,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_verify::image::{flip, Image, DEFAULT_PPD};

const BLESS_ENV: &str = "EUC_ENV_BLESS";

fn hdr_texture(device: &Device, label: &str, size: [u32; 2]) -> Result<Texture, RenderError> {
    Ok(device.create_texture(&TextureDesc::d2(
        label,
        size[0],
        size[1],
        Format::Rgba16Float,
        TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
    ))?)
}

fn half(v: f32) -> [u8; 2] {
    // A half float for the small exact values the tests fill with.
    let bits = v.to_bits();
    let sign = (bits >> 16) & 0x8000;
    let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
    let mantissa = (bits >> 13) & 0x3ff;
    let h = if v == 0.0 {
        0
    } else {
        sign | ((exponent.clamp(1, 30) as u32) << 10) | mantissa
    };
    (h as u16).to_le_bytes()
}

/// Sets `scene.hdr` to one value after the deferred path's shading, so what the atmosphere
/// adds to and takes from a surface's light can be read from the frame.
struct Fill {
    nits: Arc<Mutex<f32>>,
    size: [u32; 2],
    texture: Option<Texture>,
}

impl RenderFeature for Fill {
    fn name(&self) -> &'static str {
        "test.fill"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.texture = Some(hdr_texture(ctx.device, "test.fill", self.size)?);
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let Some(texture) = self.texture else {
            return Ok(());
        };
        let v = half(*self.nits.lock().unwrap());
        let one = half(1.0);
        let texel = [v[0], v[1], v[0], v[1], v[0], v[1], one[0], one[1]];
        let bytes: Vec<u8> = (0..self.size[0] * self.size[1])
            .flat_map(|_| texel)
            .collect();
        ctx.device.write_texture(
            texture,
            &TextureRegion::full(self.size[0], self.size[1]),
            &bytes,
            None,
        )?;
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(fill) = self.texture else { return };
        let size = self.size;
        graph.add_pass(
            "test.fill",
            InsertionPoint::Lighting,
            PassKind::Copy,
            move |pass| {
                let hdr = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.write_texture(t, TextureWrite::Copy));
                Box::new(move |ctx| {
                    if let Some(dst) = hdr.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(size[0], size[1]);
                        ctx.encoder.copy_texture(fill, &region, dst, &region);
                    }
                })
            },
        );
    }
}

/// Copies `scene.hdr` out after the environment's passes.
struct Grab {
    target: Arc<Mutex<Option<Texture>>>,
    size: [u32; 2],
}

impl RenderFeature for Grab {
    fn name(&self) -> &'static str {
        "test.grab"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        *self.target.lock().unwrap() = Some(hdr_texture(ctx.device, "test.grab", self.size)?);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(target) = *self.target.lock().unwrap() else {
            return;
        };
        let size = self.size;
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
                        let region = TextureRegion::full(size[0], size[1]);
                        ctx.encoder.copy_texture(src, &region, target, &region);
                    }
                })
            },
        );
    }
}

struct Rig {
    r: Renderer,
    env: EnvironmentHandle,
    grab: Arc<Mutex<Option<Texture>>>,
    fill: Arc<Mutex<f32>>,
    cube: GeometryId,
    size: [u32; 2],
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn no_fog() -> FogSettings {
    FogSettings {
        enabled: false,
        ..FogSettings::default()
    }
}

/// A sky with no stars, so a pixel is the atmosphere's alone.
fn starless() -> AtmosphereSky {
    AtmosphereSky {
        star_brightness: 0.0,
        ..AtmosphereSky::default()
    }
}

impl Rig {
    /// A renderer with the environment in its atmosphere model; with `fill`, the lit HDR is
    /// set to one value before it.
    fn new(size: [u32; 2], fill: bool) -> Option<Self> {
        Self::build(size, fill, None)
    }

    /// With lighting in the renderer and handed to the environment.
    fn lit(size: [u32; 2]) -> Option<(Self, LightingHandle)> {
        let lighting = LightingFeature::new();
        let handle = lighting.handle();
        Some((Self::build(size, false, Some(lighting))?, handle))
    }

    fn build(size: [u32; 2], fill: bool, lighting: Option<LightingFeature>) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let mut env = EnvironmentFeature::new();
        if let Some(lighting) = lighting {
            env = env.with_lighting(lighting.handle());
            r.add_feature(Box::new(lighting)).expect("lighting");
        }
        let handle = env.handle();
        let nits = Arc::new(Mutex::new(0.0));
        if fill {
            r.add_feature(Box::new(Fill {
                nits: Arc::clone(&nits),
                size,
                texture: None,
            }))
            .expect("fill");
        }
        r.add_feature(Box::new(env)).expect("environment");
        let grab = Arc::default();
        r.add_feature(Box::new(Grab {
            target: Arc::clone(&grab),
            size,
        }))
        .expect("grab");
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        handle.set_atmosphere(Some(starless()));
        handle.set_fog(no_fog());
        Some(Self {
            r,
            env: handle,
            grab,
            fill: nits,
            cube,
            size,
        })
    }

    fn add_box(&mut self, center: Vec3, size: Vec3) {
        let scene = self.r.scene_mut();
        let material = scene.add_material(MaterialParams::default());
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        scene.spawn(desc).expect("instance");
    }

    fn camera(&self, position: WorldPos, target: WorldPos) -> View {
        View::perspective(ViewId(0), position, 1.0, self.size[0], self.size[1]).looking_at(target)
    }

    fn render(&mut self, view: &View) -> Vec<[f32; 4]> {
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time: 0.0,
            })
            .expect("frame");
        let errors = self.r.device().take_validation_errors();
        assert!(errors.is_empty(), "{errors:?}");
        let texture = self.grab.lock().unwrap().expect("grab texture");
        self.r
            .device()
            .read_texture(texture, 0, 0)
            .expect("read")
            .to_f32()
            .expect("texels")
    }

    /// Whether the last frame ran `pass`.
    fn ran(&self, pass: &str) -> bool {
        self.r
            .last_report()
            .passes
            .iter()
            .any(|p| p.ends_with(pass))
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert_eq!(used, [key.to_string()]);
    }

    fn outputs(&self) -> AtmosphereOutputs {
        self.env.atmosphere_outputs(ViewId(0)).expect("outputs")
    }

    fn read(&self, texture: Texture, layer: u32) -> Vec<[f32; 4]> {
        self.r
            .device()
            .read_texture(texture, 0, layer)
            .expect("read")
            .to_f32()
            .expect("texels")
    }

    /// World direction through the centre of pixel `(x, y)`.
    fn pixel_dir(&self, view: &View, x: u32, y: u32) -> Vec3 {
        let p = view.projection_matrix();
        let ndc_x = (x as f32 + 0.5) / self.size[0] as f32 * 2.0 - 1.0;
        let ndc_y = 1.0 - (y as f32 + 0.5) / self.size[1] as f32 * 2.0;
        view.rotation
            .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0))
            .normalize_or_zero()
    }
}

fn rel(a: f32, b: f32, floor: f32) -> f32 {
    (a - b).abs() / b.abs().max(floor)
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// A sun `elevation_deg` up, due north (-Z).
fn sun_at(elevation_deg: f32) -> SkyInputs {
    let e = elevation_deg.to_radians();
    SkyInputs {
        to_sun: Vec3::new(0.0, e.sin(), -e.cos()),
        to_moon: Vec3::new(0.3, -0.8, 0.5).normalize_or_zero(),
        moon_phase: 0.5,
        ..SkyInputs::default()
    }
}

const EYE_M: f64 = 2.0;
const EYE_KM: f32 = 0.002;

#[test]
fn transmittance_and_multi_scattering_tables_match_the_cpu_model() {
    let Some(mut rig) = Rig::new([64, 64], false) else {
        return;
    };
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.0, EYE_M, -1.0));
    rig.render(&view);
    let luts = AtmosphereLuts::build(&AtmosphereSky::default().params);
    let out = rig.outputs();

    let [w, h] = TRANSMITTANCE_LUT_SIZE;
    let gpu = rig.read(out.transmittance_lut, 0);
    assert_eq!(gpu.len(), (w * h) as usize);
    let (mut worst, mut checked) = (0.0f32, 0);
    for y in (0..h).step_by(3) {
        for x in (0..w).step_by(7) {
            let want = luts.transmittance_texel(x, y);
            let got = gpu[(y * w + x) as usize];
            for c in 0..3 {
                assert!((0.0..=1.001).contains(&got[c]), "({x}, {y}): {got:?}");
                // Rays along the ground cross hundreds of kilometres of air and arrive with
                // almost nothing; a share of that is not the measure there.
                worst = worst.max(rel(got[c], want[c], 0.02));
            }
            checked += 1;
        }
    }
    assert!(
        checked > 700 && worst < 0.02,
        "transmittance: worst {worst}"
    );

    let [w, h] = MULTI_SCATTER_LUT_SIZE;
    let gpu = rig.read(out.multi_scatter_lut, 0);
    let (mut worst, mut top) = (0.0f32, 0.0f32);
    for y in 0..h {
        for x in 0..w {
            let want = luts.multi_scatter_texel_value(x, y);
            let got = gpu[(y * w + x) as usize];
            for c in 0..3 {
                assert!(got[c].is_finite() && got[c] >= 0.0);
                worst = worst.max(rel(got[c], want[c], 2e-4));
                top = top.max(want[c]);
            }
        }
    }
    assert!(
        top > 0.01 && worst < 0.03,
        "multi-scattering: worst {worst}, top {top}"
    );
}

#[test]
fn sky_view_table_matches_the_cpu_raymarch() {
    let Some(mut rig) = Rig::new([64, 64], false) else {
        return;
    };
    let sky = starless();
    let luts = AtmosphereLuts::build(&sky.params);
    for elevation in [35.0f32, 2.0, -6.0] {
        let inputs = sun_at(elevation);
        rig.env.set_sky_inputs(inputs);
        let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.0, EYE_M, -1.0));
        rig.render(&view);
        let gpu = rig.read(rig.outputs().sky_view_lut, 0);
        let [w, h] = SKY_VIEW_LUT_SIZE;
        let frame = SkyViewFrame::toward(inputs.to_sun);
        let lights = sky.lights(&inputs);
        let (mut worst, mut checked) = (0.0f32, 0);
        for y in (1..h).step_by(5) {
            for x in (2..w).step_by(11) {
                let want = sky_view_texel(&luts, &lights, EYE_KM, &frame, x, y, 32);
                let got = gpu[(y * w + x) as usize];
                let floor = luma([want[0], want[1], want[2]]).max(1e-3) * 0.05;
                for c in 0..3 {
                    worst = worst.max(rel(got[c], want[c], floor));
                }
                assert!(
                    (got[3] - want[3]).abs() < 0.02,
                    "({x}, {y}): {got:?} {want:?}"
                );
                checked += 1;
            }
        }
        assert!(
            checked > 300 && worst < 0.05,
            "sun at {elevation}: worst {worst} over {checked}"
        );
    }
}

#[test]
fn sky_pixels_match_the_cpu_reference() {
    let Some(mut rig) = Rig::new([64, 64], false) else {
        return;
    };
    // A wide sun and moon, so their discs cover pixel centres.
    let sky = AtmosphereSky {
        sun_angular_radius_rad: 0.05,
        moon_angular_radius_rad: 0.06,
        ..starless()
    };
    rig.env.set_atmosphere(Some(sky));
    let luts = AtmosphereLuts::build(&sky.params);
    let inputs = SkyInputs {
        to_sun: Vec3::new(0.0, 0.3, -1.0).normalize_or_zero(),
        to_moon: Vec3::new(1.0, 0.4, 0.2).normalize_or_zero(),
        moon_phase: 0.3,
        ..SkyInputs::default()
    };
    rig.env.set_sky_inputs(inputs);
    let (mut worst, mut checked, mut on_sun, mut on_moon) = (0.0f32, 0, 0, 0);
    for target in [
        at(0.0, EYE_M + 0.3, -1.0),
        at(0.0, EYE_M + 1.0, -0.3),
        at(1.0, EYE_M + 0.4, 0.2),
        at(-1.0, EYE_M - 0.3, 0.4),
    ] {
        let view = rig.camera(at(0.0, EYE_M, 0.0), target);
        let image = rig.render(&view);
        for y in (2..64).step_by(3) {
            for x in (2..64).step_by(3) {
                let dir = rig.pixel_dir(&view, x, y);
                // Skip the discs' rims and the horizon, where one ulp decides the side.
                let rim = |body: Vec3, radius: f32| {
                    (dir.dot(body).clamp(-1.0, 1.0).acos() - radius).abs() < 0.006
                };
                if rim(inputs.to_sun, 0.05) || rim(inputs.to_moon, 0.06) || dir.y.abs() < 0.02 {
                    continue;
                }
                let want = atmosphere_radiance(&sky, &inputs, &luts, EYE_KM, dir, 32);
                let got = image[(y * 64 + x) as usize];
                let floor = luma(want) * 0.1;
                for c in 0..3 {
                    worst = worst.max(rel(got[c], want[c], floor));
                }
                on_sun += u32::from(dir.dot(inputs.to_sun).acos() < 0.044);
                on_moon += u32::from(dir.dot(inputs.to_moon).acos() < 0.054);
                checked += 1;
            }
        }
    }
    assert!(on_sun >= 2 && on_moon >= 2, "sun {on_sun}, moon {on_moon}");
    assert!(
        checked > 1_000 && worst < 0.06,
        "worst {worst} over {checked}"
    );
}

#[test]
fn aerial_perspective_over_far_geometry_matches_the_cpu_march() {
    let Some(mut rig) = Rig::new([64, 64], true) else {
        return;
    };
    let sky = starless();
    let luts = AtmosphereLuts::build(&sky.params);
    let inputs = sun_at(40.0);
    rig.env.set_sky_inputs(inputs);
    let lights = sky.lights(&inputs);
    // Walls across the view at three distances, to the east, north and west.
    let walls = [
        (Vec3::new(1.0, 0.0, 0.0), 800.0f32),
        (Vec3::new(0.0, 0.0, -1.0), 6_000.0),
        (Vec3::new(-1.0, 0.0, 0.0), 30_000.0),
    ];
    for (toward, distance) in walls {
        let across = Vec3::new(toward.z.abs(), 0.0, toward.x.abs());
        let side = distance * 4.0;
        rig.add_box(
            toward * (distance + 5.0) + Vec3::new(0.0, EYE_M as f32, 0.0),
            across * side + Vec3::new(toward.x.abs() * 10.0, side, toward.z.abs() * 10.0),
        );
    }
    for (toward, distance) in walls {
        let eye = at(0.0, EYE_M, 0.0);
        let target = at(toward.x as f64, EYE_M + 0.05, toward.z as f64);
        let view = rig.camera(eye, target);
        *rig.fill.lock().unwrap() = 0.0;
        let black = rig.render(&view);
        *rig.fill.lock().unwrap() = 1_024.0;
        let lit = rig.render(&view);
        let (mut worst, mut checked) = (0.0f32, 0);
        for (x, y) in [(32, 32), (20, 28), (44, 36), (30, 20), (36, 44)] {
            let dir = rig.pixel_dir(&view, x, y);
            // The wall's near face is a plane `distance` along `toward`.
            let d_km = distance / dir.dot(toward) / 1000.0;
            let (want, want_t) = aerial_perspective(&luts, &lights, EYE_KM, dir, d_km, 256);
            let i = (y * 64 + x) as usize;
            let (got, with) = (black[i], lit[i]);
            let got_t = (with[1] - got[1]) / 1_024.0;
            let floor = luma(want) * 0.2;
            for c in 0..3 {
                worst = worst.max(rel(got[c], want[c], floor));
            }
            assert!(
                (got_t - want_t).abs() < 0.03,
                "{distance} m at ({x}, {y}): transmittance {got_t} against {want_t}"
            );
            checked += 1;
        }
        assert!(checked == 5 && worst < 0.1, "{distance} m: worst {worst}");
    }

    // Off, geometry is left as it was.
    rig.set("r.env.aerial_perspective", SettingValue::Bool(false));
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(-1.0, EYE_M + 0.05, 0.0));
    let plain = rig.render(&view);
    let centre = plain[32 * 64 + 32];
    assert!((centre[1] - 1_024.0).abs() < 1.0, "{centre:?}");
}

#[test]
fn stars_land_where_the_catalogue_says_and_carry_their_light() {
    let Some(mut rig) = Rig::new([64, 64], false) else {
        return;
    };
    // Three bright stars near the view's centre, on a moonless night.
    let stars = [
        Star {
            ra_rad: 0.30,
            dec_rad: 0.52,
            magnitude: -1.0,
            bv: 0.0,
        },
        Star {
            ra_rad: 0.42,
            dec_rad: 0.60,
            magnitude: 0.5,
            bv: 1.5,
        },
        Star {
            ra_rad: 0.20,
            dec_rad: 0.66,
            magnitude: 1.0,
            bv: -0.2,
        },
    ];
    let pole = Vec3::new(0.0, 0.6, -0.8);
    let inputs = SkyInputs {
        to_sun: Vec3::new(0.0, -0.9, 0.436).normalize_or_zero(),
        to_moon: Vec3::new(0.2, -0.9, 0.3).normalize_or_zero(),
        moon_phase: 0.02,
        celestial_pole: pole,
        sidereal_angle_rad: 0.3,
        ..SkyInputs::default()
    };
    rig.env.set_sky_inputs(inputs);
    rig.env
        .set_star_catalogue(StarCatalogue::new(stars.to_vec()));
    let basis = star_basis(pole, inputs.sidereal_angle_rad);
    let centre = star_direction(&basis, 0.3, 0.58);
    assert!(centre.y > 0.5, "the stars are up: {centre:?}");
    let eye = at(0.0, EYE_M, 0.0);
    let target = at(centre.x as f64, EYE_M + centre.y as f64, centre.z as f64);
    let view = rig.camera(eye, target);

    rig.env.set_atmosphere(Some(starless()));
    let dark = rig.render(&view);
    rig.env.set_atmosphere(Some(AtmosphereSky::default()));
    let lit = rig.render(&view);
    assert!(rig.ran(STARS_PASS));

    let luts = AtmosphereLuts::build(&AtmosphereSky::default().params);
    let p = view.projection_matrix();
    // The solid angle of the pixel at `(x, y)`.
    let pixel_sr = |x: i32, y: i32| {
        let tx = ((x as f32 + 0.5) / 64.0 * 2.0 - 1.0) / p.at(0, 0);
        let ty = (1.0 - (y as f32 + 0.5) / 64.0 * 2.0) / p.at(1, 1);
        let cos = 1.0 / (1.0 + tx * tx + ty * ty).sqrt();
        (2.0 / (64.0 * p.at(0, 0))) * (2.0 / (64.0 * p.at(1, 1))) * cos * cos * cos
    };
    let mut total_added = 0.0f32;
    for i in 0..dark.len() {
        total_added += luma([0, 1, 2].map(|c| lit[i][c] - dark[i][c])).max(0.0);
    }
    let mut near_stars = 0.0f32;
    for star in stars {
        let dir = star_direction(&basis, star.ra_rad, star.dec_rad);
        // Where the star falls on the screen.
        let local = view.rotation.inverse().rotate(dir);
        let fx = (local.x / -local.z * p.at(0, 0) * 0.5 + 0.5) * 64.0;
        let fy = (0.5 - local.y / -local.z * p.at(1, 1) * 0.5) * 64.0;
        assert!(
            fx > 4.0 && fx < 60.0 && fy > 4.0 && fy < 60.0,
            "({fx}, {fy})"
        );
        let (cx, cy) = (fx.floor() as i32, fy.floor() as i32);
        let mut lux = [0.0f32; 3];
        for y in cy - 2..=cy + 2 {
            for x in cx - 2..=cx + 2 {
                let i = (y * 64 + x) as usize;
                for c in 0..3 {
                    lux[c] += (lit[i][c] - dark[i][c]) * pixel_sr(x, y);
                }
                near_stars += luma([0, 1, 2].map(|c| lit[i][c] - dark[i][c])).max(0.0);
            }
        }
        // The star's light outside the atmosphere, dimmed by the air it crossed.
        let t = luts.transmittance(6360.002, dir.y);
        let color = euc_env_render::star_color(star.bv);
        let want = [0, 1, 2].map(|c| star_illuminance_lux(star.magnitude) * color[c] * t[c]);
        assert!(
            rel(luma(lux), luma(want), 1e-12) < 0.08,
            "magnitude {}: {lux:?} against {want:?}",
            star.magnitude
        );
        // Its colour too: the red star is red, the blue one blue.
        assert_eq!(lux[0] > lux[2], want[0] > want[2], "{lux:?} {want:?}");
    }
    // Nothing was added anywhere else.
    assert!(near_stars > 0.0 && (total_added - near_stars).abs() < near_stars * 1e-3);

    // Under full cloud the stars are hidden, and below the horizon they are not drawn.
    rig.env.set_sky_inputs(SkyInputs {
        cloud_cover: 1.0,
        ..inputs
    });
    let cloudy = rig.render(&view);
    assert!(!rig.ran(STARS_PASS));
    for i in 0..dark.len() {
        assert!((cloudy[i][1] - dark[i][1]).abs() <= 1e-6 + dark[i][1] * 1e-3);
    }
    rig.env.set_sky_inputs(SkyInputs {
        celestial_pole: Vec3::new(0.0, -0.6, 0.8),
        ..inputs
    });
    let down = rig.render(&rig.camera(
        eye,
        at(-centre.x as f64, EYE_M - centre.y as f64, -centre.z as f64),
    ));
    rig.env.set_atmosphere(Some(starless()));
    let down_dark = rig.render(&rig.camera(
        eye,
        at(-centre.x as f64, EYE_M - centre.y as f64, -centre.z as f64),
    ));
    for i in 0..down.len() {
        assert!((down[i][1] - down_dark[i][1]).abs() <= 1e-6 + down_dark[i][1] * 1e-3);
    }
}

#[test]
fn the_default_star_field_shows_at_night_and_not_by_day() {
    let Some(mut rig) = Rig::new([64, 64], false) else {
        return;
    };
    let night = SkyInputs {
        to_sun: Vec3::new(0.0, -0.9, 0.436).normalize_or_zero(),
        to_moon: Vec3::new(0.2, -0.9, 0.3).normalize_or_zero(),
        moon_phase: 0.02,
        ..SkyInputs::default()
    };
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.3, EYE_M + 1.0, -0.4));
    let count = |rig: &mut Rig, inputs: SkyInputs| {
        rig.env.set_sky_inputs(inputs);
        rig.env.set_atmosphere(Some(starless()));
        let dark = rig.render(&view);
        rig.env.set_atmosphere(Some(AtmosphereSky::default()));
        let lit = rig.render(&view);
        // Pixels a star at least doubles.
        (0..dark.len())
            .filter(|&i| lit[i][1] > dark[i][1] * 2.0 + 1e-7)
            .count()
    };
    // A sixty degree view holds a twelfth of the sky: some hundreds of the 9 110 stars.
    let at_night = count(&mut rig, night);
    assert!(at_night > 150, "{at_night} pixels with a star");
    let by_day = count(&mut rig, sun_at(40.0));
    assert_eq!(by_day, 0, "stars drown in the day sky");
}

#[test]
fn tables_are_baked_only_when_something_changes() {
    let Some(mut rig) = Rig::new([64, 64], false) else {
        return;
    };
    let inputs = sun_at(30.0);
    rig.env.set_sky_inputs(inputs);
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.0, EYE_M, -1.0));
    for _ in 0..3 {
        rig.render(&view);
    }
    assert_eq!((rig.env.lut_bakes(), rig.env.sky_view_bakes()), (1, 1));
    assert!(rig.ran(ATMOSPHERE_PASS));

    // The camera turning bakes nothing: the sky-view table holds every direction.
    rig.render(&rig.camera(at(0.0, EYE_M, 0.0), at(1.0, EYE_M + 0.5, 0.3)));
    assert_eq!((rig.env.lut_bakes(), rig.env.sky_view_bakes()), (1, 1));

    // The sun moving a twentieth of a degree is under the 0.1 degree step; a degree is not.
    let nudge = |degrees: f32| SkyInputs {
        to_sun: sun_at(30.0 + degrees).to_sun,
        ..inputs
    };
    rig.env.set_sky_inputs(nudge(0.05));
    rig.render(&view);
    assert_eq!(rig.env.sky_view_bakes(), 1);
    rig.env.set_sky_inputs(nudge(1.0));
    rig.render(&view);
    assert_eq!((rig.env.lut_bakes(), rig.env.sky_view_bakes()), (1, 2));

    // Climbing a hundred metres changes the view from the eye.
    rig.render(&rig.camera(at(0.0, 100.0, 0.0), at(0.0, 100.0, -1.0)));
    assert_eq!(rig.env.sky_view_bakes(), 3);
    rig.render(&rig.camera(at(0.0, 100.2, 0.0), at(0.0, 100.2, -1.0)));
    assert_eq!(rig.env.sky_view_bakes(), 3);

    // Haze changes the medium: every table is baked again. A change under half a percent
    // is not worth it.
    rig.env.set_sky_inputs(SkyInputs {
        haze: 1.002,
        ..nudge(1.0)
    });
    rig.render(&rig.camera(at(0.0, 100.2, 0.0), at(0.0, 100.2, -1.0)));
    assert_eq!((rig.env.lut_bakes(), rig.env.sky_view_bakes()), (1, 3));
    rig.env.set_sky_inputs(SkyInputs {
        haze: 3.0,
        ..nudge(1.0)
    });
    rig.render(&rig.camera(at(0.0, 100.2, 0.0), at(0.0, 100.2, -1.0)));
    assert_eq!((rig.env.lut_bakes(), rig.env.sky_view_bakes()), (2, 4));

    // The volume is the size the spec gives, and its first slice holds almost nothing.
    let out = rig.outputs();
    let [w, h, d] = AERIAL_VOLUME_SIZE;
    let near = rig.read(out.aerial_perspective, 0);
    let far = rig.read(out.aerial_perspective, d - 1);
    assert_eq!(near.len(), (w * h) as usize);
    let i = (h / 2 * w + w / 2) as usize;
    assert!(near[i][3] > 0.999 && far[i][3] < 0.9 && far[i][1] > near[i][1] * 100.0);

    // Back to the analytic sky: the atmosphere's passes are gone.
    rig.env.set_atmosphere(None);
    rig.render(&view);
    assert!(!rig.ran(ATMOSPHERE_PASS));
    assert_eq!(rig.env.sky_view_bakes(), 4);
}

#[test]
fn debug_view_shows_the_tables_and_fog_takes_the_horizon_colour() {
    let Some(mut rig) = Rig::new([64, 64], true) else {
        return;
    };
    let sky = starless();
    let luts = AtmosphereLuts::build(&sky.params);
    let inputs = sun_at(25.0);
    rig.env.set_sky_inputs(inputs);
    // A wall 300 m off, in thick fog: the fog's colour is the sky a little above the horizon.
    rig.add_box(
        Vec3::new(305.0, 0.0, 0.0),
        Vec3::new(10.0, 4_000.0, 4_000.0),
    );
    rig.env.set_fog(FogSettings {
        enabled: true,
        height_fog: euc_env_render::HeightFog {
            density: 0.5,
            height: EYE_M as f32,
        },
        inscatter: 1.0,
        sky_distance_m: 2_000.0,
        ..FogSettings::default()
    });
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(1.0, EYE_M, 0.0));
    let image = rig.render(&view);
    let dir = rig.pixel_dir(&view, 32, 32);
    let want = atmosphere_radiance(
        &sky,
        &inputs,
        &luts,
        EYE_KM,
        euc_env_render::atmosphere::fog_horizon_dir(dir),
        32,
    );
    let got = image[32 * 64 + 32];
    for c in 0..3 {
        assert!(rel(got[c], want[c], 1.0) < 0.06, "{got:?} against {want:?}");
    }

    rig.env.set_fog(no_fog());
    let plain = rig.render(&view);
    rig.set(
        "r.env.debug_view",
        SettingValue::Text("atmosphere_luts".into()),
    );
    let tables = rig.render(&view);
    // The lower left quarter is the transmittance table: a ramp from clear to dark.
    let left = tables[48 * 64 + 2];
    let right = tables[48 * 64 + 30];
    assert!(
        left[1] > 5_000.0 && right[1] < left[1] * 0.5,
        "{left:?} {right:?}"
    );
    assert!(tables != plain);
    // The analytic sky has no tables to show: the view draws the frame as it is.
    rig.env.set_atmosphere(None);
    rig.env.show_sky(false);
    *rig.fill.lock().unwrap() = 8.0;
    let analytic = rig.render(&view);
    assert!((analytic[32 * 64 + 32][1] - 8.0).abs() < 1e-3);
}

// ----- goldens -----

const GOLDEN: [u32; 2] = [128, 96];
/// The sun's elevation in degrees for each golden, from astronomical twilight to the zenith.
const ELEVATIONS: [f32; 12] = [
    -18.0, -6.0, -2.0, 0.0, 2.0, 6.0, 12.0, 20.0, 35.0, 50.0, 70.0, 90.0,
];

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(format!("{name}.png"))
}

/// The exposure that puts `mean_nits` at middle grey. It stops at a millinit, about the
/// darkest scene a camera or an eye is exposed for, so the last of the twilight is shown as
/// dark as it is and not stretched to grey.
fn exposure_for(mean_nits: f32) -> f32 {
    0.18 / mean_nits.max(1e-3)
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
    Image::new(GOLDEN[0], GOLDEN[1], rgba).expect("image")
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
    // The spec's threshold for a scene against its last approved golden.
    assert!(
        result.mean <= 0.01,
        "{name}: FLIP mean {} against the golden (p99 {}, max {})",
        result.mean,
        result.p99,
        result.max
    );
}

/// The sky toward the sun's azimuth with the horizon in the lower third, at each of the
/// twelve elevations: against the CPU reference raymarched per pixel (the stand-in for the
/// spec's spectral reference), and against the stored golden.
#[test]
fn sky_goldens() {
    let Some(mut rig) = Rig::new(GOLDEN, false) else {
        return;
    };
    let sky = starless();
    let luts = AtmosphereLuts::build(&sky.params);
    let eye = at(0.0, EYE_M, 0.0);
    let view = View::perspective(ViewId(0), eye, 1.2, GOLDEN[0], GOLDEN[1]).looking_at(at(
        0.0,
        EYE_M + 0.35,
        -1.0,
    ));
    for elevation in ELEVATIONS {
        let inputs = SkyInputs {
            // The moon stays down, so twilight is the sun's alone.
            to_moon: Vec3::new(0.3, -0.8, 0.5).normalize_or_zero(),
            ..sun_at(elevation)
        };
        rig.env.set_sky_inputs(inputs);
        let gpu: Vec<[f32; 3]> = rig
            .render(&view)
            .iter()
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        let mut reference = Vec::with_capacity(gpu.len());
        for y in 0..GOLDEN[1] {
            for x in 0..GOLDEN[0] {
                let dir = rig.pixel_dir(&view, x, y);
                reference.push(atmosphere_radiance(&sky, &inputs, &luts, EYE_KM, dir, 64));
            }
        }
        // The mean over the frame without the disc's pixels, which would set the exposure
        // alone.
        let mean = |image: &[[f32; 3]]| {
            let dim: Vec<f32> = image
                .iter()
                .map(|p| luma(*p))
                .filter(|l| *l < 30_000.0)
                .collect();
            dim.iter().sum::<f32>() / dim.len() as f32
        };
        let (mean_gpu, mean_ref) = (mean(&gpu), mean(&reference));
        // Under 0.2 millinits, the brightness of a real moonless night sky (which the model
        // does not have: no airglow, only stars), a share of the level is not the measure.
        assert!(
            rel(mean_gpu, mean_ref, 2e-4) < 0.05,
            "sun at {elevation}: mean luminance {mean_gpu} against {mean_ref}"
        );
        let exposure = exposure_for(mean_ref);
        let image = tonemap(&gpu, exposure);
        let result = flip(&tonemap(&reference, exposure), &image, DEFAULT_PPD, &[]).expect("flip");
        assert!(
            result.mean <= 0.05,
            "sun at {elevation}: FLIP mean {} against the CPU reference (p99 {}, max {})",
            result.mean,
            result.p99,
            result.max
        );
        let name = if elevation < 0.0 {
            format!("sky_sun_m{:02}", -elevation as i32)
        } else {
            format!("sky_sun_p{:02}", elevation as i32)
        };
        against_golden(rig.r.device(), &name, &image);
    }
}

/// A moonlit night with the default star field: held by a golden on the software driver.
#[test]
fn night_sky_golden() {
    let Some(mut rig) = Rig::new(GOLDEN, false) else {
        return;
    };
    // A moon six times its size, so its phase shows at this resolution.
    let sky = AtmosphereSky {
        moon_angular_radius_rad: 0.03,
        ..AtmosphereSky::default()
    };
    rig.env.set_atmosphere(Some(sky));
    let inputs = SkyInputs {
        to_sun: Vec3::new(0.2, -0.7, 0.6).normalize_or_zero(),
        to_moon: Vec3::new(-0.35, 0.45, -1.0).normalize_or_zero(),
        moon_phase: 0.35,
        celestial_pole: Vec3::new(0.0, 0.6, -0.8),
        sidereal_angle_rad: 1.0,
        ..SkyInputs::default()
    };
    rig.env.set_sky_inputs(inputs);
    let view = View::perspective(ViewId(0), at(0.0, EYE_M, 0.0), 1.2, GOLDEN[0], GOLDEN[1])
        .looking_at(at(0.0, EYE_M + 0.35, -1.0));
    let gpu: Vec<[f32; 3]> = rig
        .render(&view)
        .iter()
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    // The moonlit sky is a few millinits; the stars and the moon stand far above it.
    let mut lumas: Vec<f32> = gpu.iter().map(|p| luma(*p)).collect();
    lumas.sort_by(|a, b| a.total_cmp(b));
    let median = lumas[lumas.len() / 2];
    assert!(median > 1e-5 && median < 0.05, "median {median} nits");
    assert!(*lumas.last().unwrap() > 100.0, "the moon is in the frame");
    let image = tonemap(&gpu, exposure_for(median * 4.0));
    against_golden(rig.r.device(), "sky_night_stars", &image);
}

/// Renders frames until a sky capture has been read back since `before`, at most `frames`.
fn until_captured(rig: &mut Rig, view: &View, before: u64, frames: u32) -> SkySh {
    for _ in 0..frames {
        rig.render(view);
        if rig.env.sky_captures() > before {
            return rig.env.sky_sh().expect("a capture");
        }
    }
    panic!("no sky capture came back in {frames} frames");
}

/// A late-afternoon sun and the moon up, so both light the capture.
fn capture_inputs() -> SkyInputs {
    SkyInputs {
        to_sun: Vec3::new(0.6, 0.35, -0.7).normalize_or_zero(),
        to_moon: Vec3::new(-0.5, 0.4, 0.3).normalize_or_zero(),
        moon_phase: 0.4,
        ..SkyInputs::default()
    }
}

#[test]
fn the_sky_capture_matches_the_cpu_reference() {
    let Some(mut rig) = Rig::new([32, 32], false) else {
        return;
    };
    let sky = starless();
    let inputs = capture_inputs();
    rig.env.set_sky_inputs(inputs);
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.0, EYE_M, -1.0));
    // Off by default: nothing is captured.
    for _ in 0..3 {
        rig.render(&view);
    }
    assert!(!rig.env.sky_capture());
    assert_eq!((rig.env.sky_captures(), rig.env.sky_sh()), (0, None));
    rig.env.set_sky_capture(true);
    let got = until_captured(&mut rig, &view, 0, 8);
    let luts = AtmosphereLuts::build(&sky.params);
    let want = capture_sky(&sky, &inputs, &luts, EYE_KM, 32);
    // The GPU reads the sky-view table where the reference marches: each coefficient within
    // 5% of the sky's mean (the first coefficient), channel by channel.
    for c in 0..3 {
        let scale = want.coefficients[0][c].abs();
        assert!(scale > 0.0);
        for k in 0..9 {
            let (g, w) = (got.coefficients[k][c], want.coefficients[k][c]);
            assert!(
                (g - w).abs() <= 0.05 * scale,
                "coefficient {k}, channel {c}: {g} against {w}"
            );
        }
    }
    let ((gu, gd), (wu, wd)) = (got.hemispheres(), want.hemispheres());
    for c in 0..3 {
        assert!(rel(gu[c], wu[c], 1e-3) < 0.05, "{gu:?} against {wu:?}");
        assert!(rel(gd[c], wd[c], 1e-3) < 0.05, "{gd:?} against {wd:?}");
    }
    let counters = rig.r.feature_counters(EnvironmentFeature::NAME);
    assert!(counters.contains(&("env.sky_captures", 1)), "{counters:?}");
}

/// The gate: lighting's sky light is the captured sky's, follows the sun, and is left alone
/// without a capture.
#[test]
fn lighting_takes_the_captured_sky() {
    let Some((mut rig, lighting)) = Rig::lit([32, 32]) else {
        return;
    };
    let mut inputs = capture_inputs();
    rig.env.set_sky_inputs(inputs);
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.0, EYE_M, -1.0));
    // The atmosphere alone leaves lighting's sky light unset.
    for _ in 0..3 {
        rig.render(&view);
    }
    assert_eq!(lighting.sky_radiance(), None);

    rig.env.set_sky_capture(true);
    let first = until_captured(&mut rig, &view, 0, 8);
    // The resolve's sky is the capture's, read on the next frame.
    rig.render(&view);
    assert_eq!(lighting.sky_radiance(), Some(first.hemispheres()));
    let (upper, lower) = first.hemispheres();
    assert!(upper
        .iter()
        .chain(&lower)
        .all(|v| v.is_finite() && *v > 0.0));

    // A sun standing still is not captured again.
    for _ in 0..4 {
        rig.render(&view);
    }
    assert_eq!(rig.env.sky_captures(), 1);

    // The sun sets: the sky-view table is baked again, captured, and lighting follows.
    inputs.to_sun = Vec3::new(0.6, 0.03, -0.7).normalize_or_zero();
    rig.env.set_sky_inputs(inputs);
    let dusk = until_captured(&mut rig, &view, 1, 8);
    rig.render(&view);
    assert_eq!(lighting.sky_radiance(), Some(dusk.hemispheres()));
    assert!(
        dusk.hemispheres().0[1] < 0.5 * upper[1],
        "{:?} {upper:?}",
        dusk.hemispheres()
    );

    // Off: the sun moves on, and lighting keeps the last captured sky.
    rig.env.set_sky_capture(false);
    inputs.to_sun = Vec3::new(0.6, 0.8, -0.7).normalize_or_zero();
    rig.env.set_sky_inputs(inputs);
    for _ in 0..4 {
        rig.render(&view);
    }
    assert_eq!(rig.env.sky_captures(), 2);
    assert_eq!(lighting.sky_radiance(), Some(dusk.hemispheres()));
}

/// Renders `view` until the sky cubemap is whole.
fn until_cubed(rig: &mut Rig, view: &View, frames: u32) -> euc_lighting::SkyCubemap {
    for _ in 0..frames {
        rig.render(view);
        if let Some(cube) = rig.env.sky_cubemap() {
            return cube;
        }
    }
    panic!("the sky cubemap was not drawn in {frames} frames");
}

/// The cubemap holds the sky the capture sees: every face's mirror mip against the CPU
/// march at the texel's direction, and the prefiltered mips against the CPU prefilter of it.
#[test]
fn the_sky_cubemap_matches_the_cpu_reference() {
    let Some(mut rig) = Rig::new([32, 32], false) else {
        return;
    };
    let sky = starless();
    let inputs = capture_inputs();
    rig.env.set_sky_inputs(inputs);
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.0, EYE_M, -1.0));
    for _ in 0..3 {
        rig.render(&view);
    }
    // Off by default: no face is drawn.
    assert_eq!((rig.env.sky_cubemap(), rig.env.sky_cube_faces()), (None, 0));
    rig.env.set_sky_capture(true);
    let cube = until_cubed(&mut rig, &view, 12);
    assert_eq!(cube.mips, SKY_CUBEMAP_MIPS);
    let luts = AtmosphereLuts::build(&sky.params);
    let device = rig.r.device();
    let (mut worst, mut checked) = (0.0f32, 0);
    for face in 0..6u32 {
        for mip in 0..SKY_CUBEMAP_MIPS {
            let texels = device
                .read_texture(cube.texture, mip, face)
                .expect("cube readback")
                .to_f32()
                .expect("float texels");
            let n = cube_mip_size(mip);
            assert_eq!(texels.len() as u32, n * n);
            // A grid of texels on the sharp mips, every texel on the small ones.
            let step = (n / 6).max(1);
            for y in (0..n).step_by(step as usize) {
                for x in (0..n).step_by(step as usize) {
                    let dir = cube_texel_direction(face, mip, x, y);
                    // The horizon, where one ulp decides ground or sky, is skipped on the mirror.
                    if mip == 0 && dir.y.abs() < 0.02 {
                        continue;
                    }
                    let want = sky_cube_texel(&sky, &inputs, &luts, EYE_KM, 32, face, mip, (x, y));
                    let got = texels[(y * n + x) as usize];
                    let floor = luma(want) * 0.1;
                    for c in 0..3 {
                        let e = rel(got[c], want[c], floor);
                        assert!(
                            e < 0.06,
                            "face {face} mip {mip} texel {x},{y} ({dir:?}): {got:?} against {want:?}"
                        );
                        worst = worst.max(e);
                    }
                    checked += 1;
                }
            }
        }
    }
    eprintln!("sky cubemap: worst {worst} over {checked} texels");
    assert!(checked > 300, "{checked}");
    assert_eq!(SKY_CUBEMAP_SIZE, 128);
}

/// A face a frame after a bake, nothing while the sky holds still, all six again when the
/// sun moves.
#[test]
fn the_cubemap_is_drawn_a_face_a_frame_and_not_while_still() {
    let Some(mut rig) = Rig::new([16, 16], false) else {
        return;
    };
    let mut inputs = capture_inputs();
    rig.env.set_sky_inputs(inputs);
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.0, EYE_M, -1.0));
    rig.env.set_sky_capture(true);
    for frame in 1..=6u64 {
        rig.render(&view);
        assert_eq!(rig.env.sky_cube_faces(), frame);
        assert_eq!(rig.env.sky_cubemap().is_some(), frame == 6);
    }
    for _ in 0..4 {
        rig.render(&view);
    }
    assert_eq!(rig.env.sky_cube_faces(), 6, "a still sky draws nothing");
    inputs.to_sun = Vec3::new(0.6, 0.1, -0.7).normalize_or_zero();
    rig.env.set_sky_inputs(inputs);
    for _ in 0..10 {
        rig.render(&view);
    }
    assert_eq!(rig.env.sky_cube_faces(), 12);
    let counters = rig.r.feature_counters(EnvironmentFeature::NAME);
    assert!(
        counters.contains(&("env.sky_cube_faces", 12)),
        "{counters:?}"
    );
    // Off: the sun moves and nothing is drawn.
    rig.env.set_sky_capture(false);
    inputs.to_sun = Vec3::new(0.6, 0.5, -0.7).normalize_or_zero();
    rig.env.set_sky_inputs(inputs);
    for _ in 0..4 {
        rig.render(&view);
    }
    assert_eq!(rig.env.sky_cube_faces(), 12);
}

/// The gate: with capture on, lighting holds the captured SH and the whole cubemap.
#[test]
fn lighting_takes_the_sky_sh_and_cubemap() {
    let Some((mut rig, lighting)) = Rig::lit([16, 16]) else {
        return;
    };
    rig.env.set_sky_inputs(capture_inputs());
    let view = rig.camera(at(0.0, EYE_M, 0.0), at(0.0, EYE_M, -1.0));
    for _ in 0..3 {
        rig.render(&view);
    }
    assert_eq!((lighting.sky_sh(), lighting.sky_cubemap()), (None, None));
    rig.env.set_sky_capture(true);
    let sh = until_captured(&mut rig, &view, 0, 8);
    rig.render(&view);
    assert_eq!(
        lighting.sky_sh(),
        Some(ShL2 {
            coeffs: sh.coefficients
        })
    );
    let cube = until_cubed(&mut rig, &view, 8);
    rig.render(&view);
    assert_eq!(lighting.sky_cubemap(), Some(cube));

    // Back to the analytic sky (ENV-31): its own light replaces the capture's, and the cubemap of
    // the sky no longer drawn goes, for good while the analytic sky draws.
    let sun = Vec3::new(-1.0, -0.4, 0.0).normalize_or_zero();
    lighting.set_light(1, euc_lighting::LightDesc::directional(sun, 50_000.0));
    rig.env.set_atmosphere(None);
    for _ in 0..3 {
        rig.render(&view);
        assert_eq!(lighting.sky_cubemap(), None);
    }
    let analytic = lighting.sky_sh().expect("the analytic sky's light");
    assert_ne!(analytic.coeffs, sh.coefficients);
    // And the atmosphere again: its cubemap comes back.
    rig.env.set_atmosphere(Some(starless()));
    for _ in 0..12 {
        rig.render(&view);
    }
    assert_eq!(lighting.sky_cubemap(), Some(cube));
    assert_ne!(lighting.sky_sh(), Some(analytic));
}
