//! GPU tests of weather under cover (VFX-23) on whatever adapter is present (lavapipe here):
//! `RainCover` and `RainSurface` against a rain occlusion map made by hand, on both kernels,
//! the gust a `Wind` module takes, and the wind textures `Vfx::set_wind` refuses. The map the
//! environment draws is tested with them in `euc_env_render`'s `tests/rain_map.rs`. Each test
//! returns early when there is no adapter.

mod common;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    BuildContext, FrameInput, PrepareContext, RainMap, RenderError, RenderFeature, RenderGraph,
    Renderer, ResourceUse, View, ViewId, RAIN_MAP_SIDE, RAIN_OCCLUSION, RAIN_PARAMS,
};
use euc_rhi::{
    AccessScope, Buffer, BufferDesc, BufferUsage, Device, Format, Texture, TextureDesc,
    TextureDimension, TextureRegion, TextureState, TextureUsage,
};
use euc_vfx::{
    ParticleSample, SpawnVfx, Vfx, VfxError, VfxInstanceId, VfxSeed, VfxSystem, VfxWind,
    WeatherDrive, WeatherEffects, WeatherLayer, WeatherVfx, WindVolumeRef,
};

/// Far from the world's origin, so nothing works by forgetting to move between spaces.
const HERE: WorldPos = WorldPos(DVec3::new(5_000.0, 30.0, -2_000.0));
/// The ground and a roof over the 6 m east of [`HERE`] and 6 m to each side, in world heights.
const GROUND: f32 = 30.0;
const ROOF: f32 = 35.0;

fn top_at(x: f32, z: f32) -> f32 {
    if (0.0..6.0).contains(&x) && z.abs() < 6.0 {
        ROOF
    } else {
        GROUND
    }
}

/// Publishes a map of the ground and the roof, as an environment does.
#[derive(Default)]
struct Roof(Option<(Texture, Buffer)>);

impl RenderFeature for Roof {
    fn name(&self) -> &'static str {
        "test.roof"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::creates(RAIN_OCCLUSION)]
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let map = RainMap::about(HERE);
        if self.0.is_none() {
            let side = RAIN_MAP_SIDE;
            let mut texels = Vec::with_capacity((side * side * 4) as usize);
            for j in 0..side {
                for i in 0..side {
                    // The texel's centre, 128 m from the map's corner to HERE.
                    let [x, z] = [i, j].map(|k| (k as f32 + 0.5) * 0.125 - 128.0);
                    texels.extend_from_slice(&top_at(x, z).to_le_bytes());
                }
            }
            let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
            let desc = TextureDesc::d2(RAIN_OCCLUSION, side, side, Format::R32Float, usage);
            let texture = ctx.device.create_texture(&desc)?;
            let region = TextureRegion::full(side, side);
            ctx.device
                .write_texture(texture, &region, &texels, Some(side * 4))?;
            let usage = BufferUsage::UNIFORM | BufferUsage::COPY_DST;
            let desc = BufferDesc::new(RAIN_PARAMS, RainMap::BYTES, usage);
            self.0 = Some((texture, ctx.device.create_buffer(&desc)?));
        }
        if let Some((_, params)) = self.0 {
            let bytes = map.to_bytes(ctx.scene.origin());
            ctx.device.write_buffer(params, 0, &bytes)?;
        }
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        if let Some((map, params)) = self.0 {
            graph.import_texture(RAIN_OCCLUSION, map, TextureState::ShaderRead);
            graph.import_buffer(RAIN_PARAMS, params, AccessScope::UNIFORM);
        }
    }
}

struct Rig {
    r: Renderer,
    vfx: Vfx,
    device: Device,
    step: u32,
}

impl Rig {
    /// VFX is added before the map's publisher: the build order must not depend on it.
    fn new(roof: bool, fused: bool) -> Option<Self> {
        let (mut r, runtime, feature) = common::renderer()?;
        let vfx = common::add_vfx(&mut r, &runtime, feature);
        if roof {
            r.add_feature(Box::new(Roof::default())).expect("roof");
        }
        vfx.set_fused_kernels(fused);
        let device = r.device().clone();
        Some(Self {
            r,
            vfx,
            device,
            step: 0,
        })
    }

    fn spawn(&self, modules: &str, max_particles: u32, at: WorldPos) -> VfxInstanceId {
        let text = format!(
            "(version: 1, name: \"probe\", category: Weather, bounds_m: 30.0, emitters: [(name: \
             \"e\", max_particles: {max_particles}, modules: [{modules}])])"
        );
        let system = VfxSystem::from_ron(&text).expect("asset");
        let system = self.vfx.load(&system).expect("load");
        let spawn = SpawnVfx::new(system, at, VfxSeed(5));
        self.vfx.spawn(spawn).expect("spawn")
    }

    fn run(&mut self, steps: u32) {
        let eye = HERE.offset(Vec3::new(0.0, 2.0, 12.0));
        let view = View::perspective(ViewId(0), eye, 1.0, 64, 64).looking_at(HERE);
        for _ in 0..steps {
            self.step += 1;
            let input = FrameInput {
                views: std::slice::from_ref(&view),
                time: self.step as f32 / 60.0,
            };
            self.r.render(&input).expect("frame");
        }
        assert!(self.device.take_validation_errors().is_empty());
        let stats = self.vfx.kernel_stats();
        assert!(stats.errors.is_empty(), "{:?}", stats.errors);
    }

    /// The live particles, in metres from [`HERE`].
    fn particles(&self, id: VfxInstanceId) -> Vec<ParticleSample> {
        let local = HERE.relative_to(self.r.scene().origin());
        let mut particles = self.vfx.read_particles(&self.device, id).expect("read");
        for p in &mut particles {
            p.position -= local;
        }
        particles
    }
}

fn metres_up(world: f32) -> f32 {
    world - HERE.0.y as f32
}

#[test]
fn no_particle_lives_under_cover() {
    // Drops that fall through a 12 m box, from 2 m under the ground to 6 m over the roof.
    let fall = "SpawnRate(per_second: 600.0), Lifetime(min_s: 1.5, max_s: 1.5), \
                ShapeBox(half_extents_m: (6.0, 6.0, 6.0)), \
                VelocityCone(direction: (0.0, -1.0, 0.0), angle_deg: 5.0, min_mps: 6.0, max_mps: 9.0), \
                WrapVolume(half_extents_m: (6.0, 6.0, 6.0))";
    let centre = HERE.offset(Vec3::new(0.0, 5.0, 0.0));
    for fused in [false, true] {
        let Some(mut rig) = Rig::new(true, fused) else {
            return;
        };
        let open = rig.spawn(fall, 1024, centre);
        // Little more room than it needs, so a slot that is never given back shows.
        let kept_off = rig.spawn(&format!("{fall}, RainCover"), 1024, centre);
        let under = |p: &ParticleSample| {
            let at = p.position;
            metres_up(top_at(at.x, at.z)) > at.y + 0.1
        };
        for second in 1..=6 {
            rig.run(60);
            let dry = rig.particles(kept_off);
            let covered = dry.iter().filter(|p| under(p)).count();
            assert_eq!(covered, 0, "second {second}, fused {fused}");
            let over = |p: &&ParticleSample| p.position.x > 0.0;
            let on_roof = dry.iter().filter(over).count();
            let beside = dry.len() - on_roof;
            println!("second {second}, fused {fused}: {on_roof} over the roof, {beside} beside");
            if second >= 2 {
                assert!(on_roof > 40 && beside > 150, "{on_roof} {beside}");
                let wet = rig.particles(open);
                assert!(wet.iter().filter(|p| under(p)).count() > 100);
            }
        }
    }
}

#[test]
fn splashes_start_on_the_surface_the_rain_meets() {
    let splash = |reach: f32| {
        format!(
            "SpawnRate(per_second: 1200.0), Lifetime(min_s: 0.5, max_s: 0.5), \
             ShapeBox(half_extents_m: (6.0, 0.0, 6.0)), RainSurface(reach_m: {reach:?})"
        )
    };
    for fused in [false, true] {
        let Some(mut rig) = Rig::new(true, fused) else {
            return;
        };
        let all = rig.spawn(&splash(8.0), 1024, HERE);
        let low = rig.spawn(&splash(2.0), 1024, HERE);
        rig.run(180);
        let on = |id| {
            let (mut roof, mut ground) = (0, 0);
            for p in rig.particles(id) {
                let top = metres_up(top_at(p.position.x, p.position.z));
                assert!((p.position.y - top - 0.05).abs() < 1e-3, "{p:?} on {top}");
                if top > 1.0 {
                    roof += 1;
                } else {
                    ground += 1;
                }
            }
            (roof, ground)
        };
        // Half the box is roof, and 600 live at once.
        let (roof, ground) = on(all);
        println!("fused {fused}: {roof} on the roof, {ground} on the ground");
        assert!((250..350).contains(&roof) && (250..350).contains(&ground));
        let (roof, ground) = on(low);
        assert!(roof == 0 && (250..350).contains(&ground), "{roof} {ground}");
    }
    // Nobody says where rain lands: nothing splashes, and everything falls as it did.
    let Some(mut rig) = Rig::new(false, true) else {
        return;
    };
    let none = rig.spawn(&splash(8.0), 1024, HERE);
    let open = rig.spawn(
        "SpawnBurst(at_s: 0.0, count: 100), Lifetime(min_s: 9.0, max_s: 9.0), RainCover",
        1024,
        HERE,
    );
    rig.run(60);
    assert!(rig.particles(none).is_empty());
    assert_eq!(rig.particles(open).len(), 100);
}

/// A wind texture of one value, four texels a side.
fn wind_texture(device: &Device, dimension: TextureDimension, format: Format) -> Texture {
    let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST;
    let mut desc = TextureDesc::d2("test.wind", 4, 4, format, usage);
    let mut region = TextureRegion::full(4, 4);
    if dimension == TextureDimension::D3 {
        desc.dimension = dimension;
        (desc.extent[2], region.extent[2]) = (4, 4);
    }
    let texture = device.create_texture(&desc).expect("texture");
    if format == Format::Rgba32Float {
        // 5 m/s along x, in a gust that adds half the mean wind.
        let texel: Vec<u8> = [5.0f32, 0.0, 0.0, 0.5]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let bytes = texel.repeat(16 * region.extent[2] as usize);
        device
            .write_texture(texture, &region, &bytes, None)
            .expect("upload");
    }
    texture
}

fn blowing(texture: Texture) -> VfxWind {
    VfxWind {
        velocity_m_s: Vec3::new(0.0, 2.0, 0.0),
        volume: Some(WindVolumeRef {
            texture,
            min_corner: HERE.offset(Vec3::new(-20.0, -20.0, -20.0)),
            extent_m: Vec3::new(40.0, 40.0, 40.0),
        }),
    }
}

#[test]
fn a_gust_in_the_volume_changes_the_velocity() {
    let float = Format::Rgba32Float;
    for fused in [false, true] {
        let Some(mut rig) = Rig::new(false, fused) else {
            return;
        };
        let texture = wind_texture(&rig.device, TextureDimension::D3, float);
        rig.vfx.set_wind(blowing(texture)).expect("wind");
        // A very quick response: after a step a particle moves with the wind it feels.
        let drift = |gust: &str| {
            let modules = format!(
                "SpawnBurst(at_s: 0.0, count: 20), Lifetime(min_s: 9.0, max_s: 9.0), \
                 Wind(response_per_s: 1000.0{gust})"
            );
            rig.spawn(&modules, 64, HERE)
        };
        let ids = ["", ", gust: 1.0", ", gust: 3.0"].map(drift);
        rig.run(3);
        let blown = |rig: &Rig, want: [Vec3; 3]| {
            for (id, want) in ids.iter().zip(want) {
                let particles = rig.particles(*id);
                assert_eq!(particles.len(), 20);
                for p in particles {
                    let off = (p.velocity - want).length();
                    assert!(off < 1e-3, "fused {fused}: {:?} for {want:?}", p.velocity);
                }
            }
        };
        blown(&rig, [5.0, 7.5, 12.5].map(|x| Vec3::new(x, 0.0, 0.0)));
        // Its texture gone, the wind is the one velocity, which has no gust.
        rig.device.destroy_texture(texture);
        rig.run(3);
        blown(&rig, [Vec3::new(0.0, 2.0, 0.0); 3]);
    }
}

#[test]
fn a_wind_volume_that_cannot_be_read_is_refused() {
    let Some(rig) = Rig::new(false, true) else {
        return;
    };
    let calm = rig.vfx.wind();
    let bad = [
        (TextureDimension::D2, Format::Rgba32Float),
        (TextureDimension::D3, Format::Rgba16Float),
        (TextureDimension::D3, Format::Rgba8Unorm),
    ];
    for (dimension, format) in bad {
        let wind = blowing(wind_texture(&rig.device, dimension, format));
        let refused = rig.vfx.set_wind(wind);
        assert!(matches!(refused, Err(VfxError::BadWindVolume)));
        assert_eq!(rig.vfx.wind(), calm);
    }
    let gone = wind_texture(&rig.device, TextureDimension::D3, Format::Rgba32Float);
    rig.vfx.set_wind(blowing(gone)).expect("a good one");
    rig.device.destroy_texture(gone);
    let refused = rig.vfx.set_wind(blowing(gone));
    assert!(matches!(refused, Err(VfxError::BadWindVolume)));
    // Weather with the lost volume still set runs on.
    let effects = WeatherEffects::examples(&rig.vfx).expect("examples");
    let mut weather = WeatherVfx::new(effects, VfxSeed(1));
    for rain in [50.0, 0.0] {
        let drive = WeatherDrive {
            rain_mm_per_h: rain,
            ..WeatherDrive::default()
        };
        weather.update(&rig.vfx, HERE, &drive).expect("update");
        let running = weather.instance(WeatherLayer::Rain).is_some();
        assert_eq!(running, rain > 0.0);
    }
}
