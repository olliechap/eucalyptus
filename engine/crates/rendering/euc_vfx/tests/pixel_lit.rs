//! Sprites lit at each pixel (VFX-17) on whatever adapter is present (lavapipe here), against
//! the CPU twin: `euc_vfx::sprite::twin`'s pixel normal, tangent frame and forward lighting at
//! each pixel's point on the quad. No golden: every check is against a twin or another frame of
//! the same run. Each test returns early when there is no adapter.

mod common;

use std::sync::{Arc, Mutex};

use common::capture::{neighbourhood_edge, within};
use common::rig::{
    at, covers, published, published_lamps, quad_coord, sprite_camera, sprites, ForwardFixture,
    Lamp, Rig, Sprite,
};
use euc_materials::particle::twin::{over, shade};
use euc_materials::{
    Material, MaterialDomain, MaterialFeature, MaterialGraph, MaterialInstance, NodeId, NodeOp,
    ParameterDecl, ParameterValue, ParticleBlend, ParticleLighting, ParticleOptions, TextureRef,
};
use euc_math::{Quat, SightShape, SightVolume, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::forward_light::twin::{probe_sh, ForwardInputs};
use euc_renderer::{View, ViewId};
use euc_rhi::{Format, TextureDesc, TextureUsage};
use euc_vfx::sprite::twin::{
    bent_normal, corner, corner_lighting, interpolate, perturb_normal, pixel_normal, quad_tangent,
    SpriteCamera, CORNERS,
};
use euc_vfx::{Occluder, SpawnVfx, StopMode, VfxFeature, VfxInstanceId, VfxSeed, VfxSystem};

const PIXEL: ParticleOptions = ParticleOptions {
    lighting: ParticleLighting::LitPerPixel,
    blend: ParticleBlend::Alpha,
};
const COLOR: [f32; 4] = [0.8, 0.7, 0.6, 0.6];
const BEND: f32 = 0.6;
/// The hero sprite's centre from the rig's base, and its diameter.
const CENTRE: Vec3 = Vec3::new(0.0, 1.3, -1.0);
const HERO_M: f32 = 2.0;
const FLAT: [f32; 3] = [0.0, 0.0, 1.0];

/// What drives a test material's `normal`.
enum Normal {
    Unconnected,
    /// The `tilt` parameter.
    Tilt,
    /// A normal map sampled at both flipbook UVs and blended by `frame_blend`.
    Flipbook,
}

/// `base = VertexColor.rgb`, `opacity = VertexColor.a`, and `normal`.
fn material(name: &str, lighting: ParticleLighting, normal: Normal) -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    let colour = g.add(NodeOp::VertexColor);
    g.connect_output(colour, "rgb", "base_color");
    g.connect_output(colour, "a", "opacity");
    match normal {
        Normal::Unconnected => {}
        Normal::Tilt => {
            g.parameters = vec![ParameterDecl::vec3("tilt", FLAT)];
            let tilt = g.add(NodeOp::Parameter {
                name: "tilt".into(),
            });
            g.connect_output(tilt, "out", "normal");
        }
        Normal::Flipbook => {
            g.parameters = vec![ParameterDecl::texture(
                "map",
                TextureRef::Builtin(euc_materials::BuiltinTexture::White),
            )];
            let map = g.add(NodeOp::Parameter { name: "map".into() });
            let frame = |g: &mut MaterialGraph, uv: NodeOp| -> NodeId {
                let uv = g.add(uv);
                let sample = g.add(NodeOp::TextureSample);
                g.connect(map, "out", sample, "texture");
                g.connect(uv, "out", sample, "uv");
                let unpack = g.add(NodeOp::NormalMapUnpack { two_channel: false });
                g.connect(sample, "rgb", unpack, "texel");
                unpack
            };
            let a = frame(&mut g, NodeOp::TexCoord);
            let b = frame(&mut g, NodeOp::TexCoord1);
            let data = g.add(NodeOp::ParticleData);
            let blend = g.add(NodeOp::Lerp);
            g.connect(a, "out", blend, "a");
            g.connect(b, "out", blend, "b");
            g.connect(data, "frame_blend", blend, "t");
            g.connect_output(blend, "out", "normal");
        }
    }
    let mut material = Material::new(name, g);
    material.particle = ParticleOptions { lighting, ..PIXEL };
    material
}

/// A frame's `scene.hdr`.
type Pixels = Vec<[f32; 4]>;
type Lamps = Arc<Mutex<Option<Vec<Lamp>>>>;

/// The rig of these tests: floor and wall, the forward fixture with `lamps`, and
/// each material with an instance `<name>.0`. Everything stands `base` from the origin.
struct Test {
    rig: Rig,
    base: WorldPos,
    lamps: Lamps,
    step: u32,
}

fn hero_view(base: WorldPos, size: u32) -> View {
    let eye = Vec3::new(0.0, CENTRE.y, 2.5);
    let ahead = Vec3::new(0.0, CENTRE.y, 0.0);
    View::perspective(ViewId(0), base.offset(eye), 1.0, size, size).looking_at(base.offset(ahead))
}

impl Test {
    fn new(base: WorldPos, lamps: Option<Vec<Lamp>>, materials: Vec<Material>) -> Option<Self> {
        let fixture = ForwardFixture::default();
        *fixture.lamps.lock().unwrap() = lamps;
        let lamps = fixture.lamps.clone();
        let mut rig = Rig::new(vec![Box::new(fixture)])?;
        let shift = base.relative_to(WorldPos::ORIGIN);
        rig.add_box(
            shift + Vec3::new(0.0, -0.5, 0.0),
            Vec3::new(20.0, 1.0, 20.0),
        );
        rig.add_box(shift + Vec3::new(0.0, 1.5, -2.5), Vec3::new(6.0, 3.0, 1.0));
        for material in materials {
            let name = material.name.clone();
            let mut rt = rig.runtime.lock().unwrap();
            rt.add_material(material).unwrap();
            rt.add_instance(
                rig.r.scene_mut(),
                MaterialInstance::new(format!("{name}.0"), name),
            )
            .unwrap();
        }
        rig.view = hero_view(base, 128);
        rig.wait();
        Some(Self {
            rig,
            base,
            lamps,
            step: 0,
        })
    }

    fn frame(&mut self) {
        self.step += 1;
        self.rig.frame(self.step);
    }

    fn shot(&mut self) -> Vec<[f32; 4]> {
        self.rig.wait();
        self.frame();
        self.rig.read().hdr()
    }

    fn spawn(&self, system: &VfxSystem, offset: Vec3) -> VfxInstanceId {
        let id = self.rig.vfx.load(system).expect("load");
        self.rig
            .vfx
            .spawn(SpawnVfx::new(id, self.base.offset(offset), VfxSeed(7)))
            .expect("spawn")
    }

    /// The backdrop, then `material`'s hero sprite of `color` drawn over it.
    fn hero(&mut self, material: &str, bend: f32, color: [f32; 4]) -> Hero {
        let pre = self.shot();
        let id = self.spawn(&hero(material, bend, color, ""), CENTRE);
        self.frame();
        self.frame();
        let post = self.shot();
        let samples = self.rig.particles(id);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].size, HERO_M);
        let sprite = sprites(&samples, 0, color)[0];
        Hero {
            id,
            pre,
            post,
            sprite,
        }
    }

    fn stop(&self, id: VfxInstanceId) {
        self.rig.vfx.stop(id, StopMode::Immediate);
    }

    fn set_lamps(&self, lamps: Vec<Lamp>) {
        *self.lamps.lock().unwrap() = Some(lamps);
    }

    fn tilt(&self, instance: &str, tilt: [f32; 3]) {
        let mut rt = self.rig.runtime.lock().unwrap();
        rt.set_parameter(instance, "tilt", ParameterValue::Vec3(tilt))
            .unwrap();
    }

    fn lit_runs(&self) -> (u64, u64) {
        let count = |name| self.rig.counter(VfxFeature::NAME, name);
        (count("lit_runs"), count("pixel_lit_runs"))
    }

    fn set_tier(&mut self, tier: &str) {
        let applied = self
            .rig
            .r
            .apply_settings(&|key| (key == "vfx.tier").then(|| SettingValue::Text(tier.into())));
        assert!(applied.iter().any(|k| k == "vfx.tier"));
    }

    /// The per-pixel twin of `hero` at quad coordinate `c`, over the backdrop.
    fn pixel_twin(&self, hero: &Hero, bend: f32, m: [f32; 3], i: usize, c: [f32; 2]) -> [f32; 4] {
        let cam = sprite_camera(&self.rig.view);
        let lamps = self.lamps.lock().unwrap().clone().expect("lamps");
        let light = lamp_light(&self.rig, &lamps);
        let l = pixel_light(&cam, &hero.sprite, bend, m, c, &light);
        composite(&hero.sprite, l, hero.pre[i])
    }

    /// The per-vertex twin: the corners' light, interpolated.
    fn vertex_twin(&self, hero: &Hero, bend: f32, i: usize, c: [f32; 2]) -> [f32; 4] {
        let cam = sprite_camera(&self.rig.view);
        let lamps = self.lamps.lock().unwrap().clone().expect("lamps");
        let light = lamp_light(&self.rig, &lamps);
        let s = &hero.sprite;
        let to_cam = (cam.position - s.centre).normalize_or_zero();
        let values = CORNERS.map(|q| {
            let p = corner(&cam, s.centre, s.size, q);
            let n = bent_normal(to_cam, cam.right, cam.up, q, bend);
            light(p, n, (cam.position - p).normalize_or_zero())
        });
        composite(s, interpolate(values, c), hero.pre[i])
    }

    /// Every pixel whose centre the hero covers, with its quad coordinate. The outermost
    /// thousandth of the quad is left out: which side of the edge it falls on is rounding.
    fn covered(&self, hero: &Hero) -> Vec<(usize, [f32; 2])> {
        let cam = sprite_camera(&self.rig.view);
        (0..hero.post.len())
            .filter_map(|i| quad_coord(&self.rig.view, &cam, &hero.sprite, i).map(|c| (i, c)))
            .filter(|(_, c)| c.iter().all(|v| v.abs() < 0.999))
            .collect()
    }

    /// Asserts that the frame is the per-pixel twin at every covered pixel; returns how many
    /// and the worst error as a share of the tolerance.
    fn assert_twin(&self, hero: &Hero, bend: f32, m: [f32; 3], what: &str) -> (usize, f32) {
        let covered = self.covered(hero);
        let mut worst = 0.0f32;
        for &(i, c) in &covered {
            let want = self.pixel_twin(hero, bend, m, i, c);
            let gpu = hero.post[i];
            assert!(
                within(gpu, want),
                "{what}: pixel {i} at {c:?}: gpu {gpu:?} twin {want:?}"
            );
            worst = worst.max(error(gpu, want));
        }
        println!("{what}: {} pixels, worst {worst:.3}", covered.len());
        (covered.len(), worst)
    }
}

struct Hero {
    id: VfxInstanceId,
    pre: Vec<[f32; 4]>,
    post: Vec<[f32; 4]>,
    sprite: Sprite,
}

/// `|a − b|` as a share of the tolerance `within` allows, the worst of RGB.
fn error(a: [f32; 4], b: [f32; 4]) -> f32 {
    (0..3)
        .map(|c| (a[c] - b[c]).abs() / (2e-3 + 1e-2 * b[c].abs()))
        .fold(0.0, f32::max)
}

fn luminance(c: [f32; 4]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The fixture's light at a point along a normal, as the twin reads it.
fn lamp_light(rig: &Rig, lamps: &[Lamp]) -> impl Fn(Vec3, Vec3, Vec3) -> [f32; 3] {
    assert_eq!(rig.r.scene().origin(), WorldPos::ORIGIN);
    let light = rig.r.scene().forward_light().clone();
    let data = published_lamps(WorldPos::ORIGIN, lamps);
    move |p, n, v| {
        let inputs = ForwardInputs {
            position: p,
            locals: &data.lights,
            sun_visibility: 1.0,
            probe: None,
        };
        corner_lighting(&light, &inputs, n, v)
    }
}

/// The light at quad coordinate `c` of `s` along the material's tangent-space normal `m`.
fn pixel_light(
    cam: &SpriteCamera,
    s: &Sprite,
    bend: f32,
    m: [f32; 3],
    c: [f32; 2],
    light: &dyn Fn(Vec3, Vec3, Vec3) -> [f32; 3],
) -> [f32; 3] {
    let p = corner(cam, s.centre, s.size, c);
    let v = (cam.position - p).normalize_or_zero();
    let to_cam = (cam.position - s.centre).normalize_or_zero();
    let frame = quad_tangent(to_cam, cam.right, cam.up * -1.0);
    let n = perturb_normal(pixel_normal(cam, to_cam, bend, c, v), frame, m);
    light(p, n, v)
}

fn composite(s: &Sprite, lighting: [f32; 3], under: [f32; 4]) -> [f32; 4] {
    let rgb = [s.color[0], s.color[1], s.color[2]];
    over(
        under,
        shade(PIXEL, rgb, [0.0; 3], s.color[3], lighting, 1.0),
    )
}

/// One 2 m sprite that stands still, drawn with `material`.
fn hero(material: &str, bend: f32, color: [f32; 4], extra: &str) -> VfxSystem {
    let [r, g, b, a] = color;
    let text = format!(
        "(version: 1, name: \"hero\", category: Ambient, bounds_m: 3.0, emitters: [(name: \"e\", \
         max_particles: 1, modules: [SpawnBurst(at_s: 0.0, count: 1), \
         Lifetime(min_s: 100.0, max_s: 100.0), InitSize(min_m: {HERO_M:?}, max_m: {HERO_M:?}), \
         ColorOverLife(keys: [(0.0, ({r:?}, {g:?}, {b:?}, {a:?}))]), \
         Sprite(blend: Alpha, soft_m: 0.0, material: Some(\"{material}\"), \
         normal_bend: {bend:?}){extra}])])"
    );
    VfxSystem::from_ron(&text).expect("effect")
}

/// Twelve small ones, drawn by `render`.
fn cloud(render: &str) -> VfxSystem {
    let [r, g, b, a] = COLOR;
    let text = format!(
        "(version: 1, name: \"cloud\", category: Ambient, bounds_m: 2.0, emitters: [(name: \"e\", \
         max_particles: 64, modules: [SpawnBurst(at_s: 0.0, count: 12), \
         Lifetime(min_s: 100.0, max_s: 100.0), ShapeBox(half_extents_m: (0.9, 0.4, 0.3)), \
         InitSize(min_m: 0.5, max_m: 0.5), \
         ColorOverLife(keys: [(0.0, ({r:?}, {g:?}, {b:?}, {a:?}))]), {render}])])"
    );
    VfxSystem::from_ron(&text).expect("effect")
}

fn sprite_render(material: &str) -> String {
    format!(
        "Sprite(blend: Alpha, soft_m: 0.0, material: Some(\"{material}\"), normal_bend: {BEND})"
    )
}

/// A light 0.25 m in front of the hero's centre.
fn near_lamp(base: WorldPos) -> Vec<Lamp> {
    vec![Lamp {
        at: base.offset(CENTRE + Vec3::new(0.0, 0.0, 0.25)),
        intensity: 1.0,
    }]
}

fn assert_same_bits(a: &[[f32; 4]], b: &[[f32; 4]], what: &str) {
    assert_eq!(a.len(), b.len());
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        assert_eq!(
            a.map(f32::to_bits),
            b.map(f32::to_bits),
            "{what}: pixel {i}"
        );
    }
}

/// Goal and D6: a light close to a sprite is a spot on it, at any target size, and the same far
/// from the origin.
#[test]
fn a_near_light_is_lit_at_each_pixel() {
    let materials = || {
        vec![material(
            "test.px",
            ParticleLighting::LitPerPixel,
            Normal::Unconnected,
        )]
    };
    let origin = WorldPos::ORIGIN;
    let Some(mut t) = Test::new(origin, Some(near_lamp(origin)), materials()) else {
        return;
    };
    let shot = t.hero("test.px.0", 0.0, COLOR);
    assert_eq!(t.lit_runs(), (1, 1));
    assert_eq!(t.rig.counter(MaterialFeature::NAME, "particle.fallback"), 0);
    let (compared, _) = t.assert_twin(&shot, 0.0, FLAT, "near light");
    assert!(compared >= 4000, "{compared} compared pixels");
    // The control: per-vertex light misses the spot.
    let covered = t.covered(&shot);
    let &(centre, c) = covered
        .iter()
        .min_by(|a, b| (a.1[0].hypot(a.1[1])).total_cmp(&b.1[0].hypot(b.1[1])))
        .unwrap();
    let vertex = t.vertex_twin(&shot, 0.0, centre, c);
    println!(
        "centre: gpu {:?}, per-vertex twin {vertex:?}",
        shot.post[centre]
    );
    assert!(!within(shot.post[centre], vertex));
    assert_eq!(t.rig.r.device().take_validation_errors(), Vec::new());

    // The same view at half resolution, and with the bent normal.
    t.stop(shot.id);
    t.rig.view = hero_view(origin, 64);
    let half = t.hero("test.px.0", BEND, COLOR);
    let (compared, _) = t.assert_twin(&half, BEND, FLAT, "half resolution, bent");
    assert!(compared >= 1000, "{compared} compared pixels");

    // 100 km out.
    let base = at(100_000.0, 0.0, 0.0);
    let mut far = Test::new(base, Some(near_lamp(base)), materials()).expect("second rig");
    let distant = far.hero("test.px.0", 0.0, COLOR);
    assert_ne!(far.rig.r.scene().origin(), WorldPos::ORIGIN);
    let mut worst = 0.0f32;
    for &(i, _) in &covered {
        assert!(
            within(distant.post[i], shot.post[i]),
            "pixel {i}: {:?} at 100 km, {:?} at the origin",
            distant.post[i],
            shot.post[i]
        );
        worst = worst.max(error(distant.post[i], shot.post[i]));
    }
    println!("100 km: worst {worst:.3} of the tolerance");
}

/// D5: the normal map turns the light, in a frame that follows the sprite's `u` and `v`.
#[test]
fn a_normal_map_turns_the_light() {
    let materials = vec![
        material(
            "test.plain",
            ParticleLighting::LitPerPixel,
            Normal::Unconnected,
        ),
        material("test.tilt", ParticleLighting::LitPerPixel, Normal::Tilt),
    ];
    let origin = WorldPos::ORIGIN;
    let Some(mut t) = Test::new(origin, Some(near_lamp(origin)), materials) else {
        return;
    };
    // A lamp off to one side, so the tilt matters everywhere.
    let side = |axis: Vec3| {
        vec![Lamp {
            at: origin.offset(CENTRE + axis * 1.5 + Vec3::new(0.0, 0.0, 1.0)),
            intensity: 6.0,
        }]
    };
    let x = Vec3::new(1.0, 0.0, 0.0);
    let y = Vec3::new(0.0, 1.0, 0.0);
    t.set_lamps(side(x));
    let plain = t.hero("test.plain.0", BEND, COLOR);
    t.assert_twin(&plain, BEND, FLAT, "unconnected");
    t.stop(plain.id);

    // A flat map is an unconnected pin.
    let flat = t.hero("test.tilt.0", BEND, COLOR);
    let covered = t.covered(&flat);
    let mut worst = 0.0f32;
    for &(i, _) in &covered {
        assert!(within(flat.post[i], plain.post[i]), "pixel {i}");
        worst = worst.max(error(flat.post[i], plain.post[i]));
    }
    println!("flat map: worst {worst:.3} of the tolerance");
    t.stop(flat.id);

    // Tilted along +u and along decreasing v, upright and with the sprite turned 90 degrees in
    // the world, lit from the tilt's side and from the other.
    let upright = t.rig.view.clone();
    let turned = Quat::from_axis_angle(Vec3::new(0.0, 0.0, 1.0), std::f32::consts::FRAC_PI_2);
    for (name, rotation) in [("upright", None), ("turned", Some(turned))] {
        t.rig.view = upright.clone();
        if let Some(turn) = rotation {
            t.rig.view.rotation = turn * upright.rotation;
        }
        let cam = sprite_camera(&t.rig.view);
        if rotation.is_some() {
            assert!((cam.right - y).length() < 1e-5, "{:?}", cam.right);
        }
        for (axis, tilt, toward) in [
            ("+X", [0.6, 0.0, 0.8], cam.right),
            ("+Y", [0.0, 0.6, 0.8], cam.up),
        ] {
            t.tilt("test.tilt.0", tilt);
            let mut light = Vec::new();
            for sign in [1.0, -1.0] {
                t.set_lamps(side(toward * sign));
                let what = format!("{name} {axis} lamp {sign:+}");
                let shot = t.hero("test.tilt.0", BEND, COLOR);
                let (compared, _) = t.assert_twin(&shot, BEND, tilt, &what);
                assert!(compared >= 4000, "{what}: {compared} compared pixels");
                // The control: the twin without the map, which agrees only where the tilt
                // happens to leave the light's angle alone.
                let covered = t.covered(&shot);
                let wrong = covered
                    .iter()
                    .filter(|&&(i, c)| !within(shot.post[i], t.pixel_twin(&shot, BEND, FLAT, i, c)))
                    .count();
                println!("{what}: {wrong} of {} off the unmapped twin", covered.len());
                assert!(wrong as f32 >= 0.5 * covered.len() as f32, "{what}");
                // Against the same sprite without the map: brighter where it leans to the lamp,
                // darker where it leans away.
                let mean = |of: &dyn Fn(usize, [f32; 2]) -> [f32; 4]| {
                    let sum: f32 = covered.iter().map(|&(i, c)| luminance(of(i, c))).sum();
                    sum / covered.len() as f32
                };
                let mapped = mean(&|i, _| shot.post[i]);
                let unmapped = mean(&|i, c| t.pixel_twin(&shot, BEND, FLAT, i, c));
                println!("{what}: mean luminance {mapped:.4}, unmapped {unmapped:.4}");
                assert!(
                    (mapped - unmapped) * sign > 0.0,
                    "{what}: {mapped} {unmapped}"
                );
                light.push(mapped);
                t.stop(shot.id);
            }
            println!(
                "{name} {axis}: {:.4} toward, {:.4} away",
                light[0], light[1]
            );
            assert!(light[0] > light[1], "{name} {axis}: {light:?}");
        }
    }
}

/// D5: a flipbook's two frames share one tangent frame and blend by `frame_blend`.
#[test]
fn a_flipbook_of_normal_maps_blends_its_relief() {
    let materials = vec![material(
        "test.flip",
        ParticleLighting::LitPerPixel,
        Normal::Flipbook,
    )];
    let origin = WorldPos::ORIGIN;
    // On the sprite's axis, so opposite tilts mirror each other about the centre.
    let lamp = Lamp {
        at: origin.offset(CENTRE + Vec3::new(0.0, 0.0, 1.0)),
        intensity: 3.0,
    };
    let Some(mut t) = Test::new(origin, Some(vec![lamp]), materials) else {
        return;
    };
    // Two 16 px frames, tilted to -X and to +X.
    let texel = |frame: usize| -> [u8; 4] { [[51, 128, 230, 255], [204, 128, 230, 255]][frame] };
    let bytes: Vec<u8> = (0..16 * 32).flat_map(|i| texel((i % 32) / 16)).collect();
    let desc = TextureDesc::d2(
        "test.normals",
        32,
        16,
        Format::Rgba8Unorm,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    );
    let texture = t
        .rig
        .r
        .device()
        .create_texture_with_levels(&desc, &[bytes.as_slice()])
        .unwrap();
    {
        let mut rt = t.rig.runtime.lock().unwrap();
        rt.add_texture("test.normals", texture);
        rt.set_parameter(
            "test.flip.0",
            "map",
            ParameterValue::Texture(TextureRef::Named("test.normals".into())),
        )
        .unwrap();
    }
    // As `mat_unpack_normal` reads a frame.
    let unpacked: [Vec3; 2] = [0, 1].map(|k| {
        let [x, y, z, _] = texel(k).map(|v| f32::from(v) / 255.0 * 2.0 - 1.0);
        Vec3::new(x, y, z).normalize_or_zero()
    });
    let opaque = [0.8, 0.7, 0.6, 1.0];
    let pre = t.shot();
    // One frame a second, looping: the blend is the age's fraction.
    let system = hero(
        "test.flip.0",
        0.0,
        opaque,
        ", Flipbook(columns: 2, rows: 1, frames: 2, mode: Rate, fps: 1.0, end: Loop)",
    );
    let book = system.compile().unwrap().emitters[0].flipbook.unwrap();
    let id = t.spawn(&system, CENTRE);
    t.shot();
    let mut frames = Vec::new();
    for age in [0.5f32, 1.0, 2.0] {
        loop {
            let now = t.rig.particles(id)[0].age;
            if now > age - 1e-3 {
                assert!((now - age).abs() < 1e-3, "{now} is not {age}");
                break;
            }
            // At most eight steps a frame.
            t.step += (((age - now) * 60.0).round() as u32).clamp(1, 8) - 1;
            t.frame();
        }
        let samples = t.rig.particles(id);
        let sprite = sprites(&samples, 0, opaque)[0];
        let f = book.frame_at(
            sprite.sample.age,
            sprite.sample.lifetime,
            sprite.sample.random,
        );
        let (a, b) = (unpacked[f.a as usize], unpacked[f.b as usize]);
        let m = a + (b - a) * f.blend;
        // How much of the second frame shows, whichever slot holds it.
        let second = if f.a == 1 { 1.0 - f.blend } else { f.blend };
        let shot = Hero {
            id,
            pre: pre.clone(),
            post: t.rig.read().hdr(),
            sprite,
        };
        // Away from the frame's edges, where the sampler reads its neighbour.
        let covered: Vec<_> = t
            .covered(&shot)
            .into_iter()
            .filter(|(_, c)| c.iter().all(|v| v.abs() < 0.8))
            .collect();
        let mut worst = 0.0f32;
        for &(i, c) in &covered {
            let want = t.pixel_twin(&shot, 0.0, [m.x, m.y, m.z], i, c);
            assert!(
                within(shot.post[i], want),
                "blend {second}: pixel {i}: gpu {:?} twin {want:?}",
                shot.post[i]
            );
            worst = worst.max(error(shot.post[i], want));
        }
        println!(
            "blend {second:.4}: {} pixels, worst {worst:.3}",
            covered.len()
        );
        assert!(covered.len() >= 2500);
        // Left against right: the light sits on the axis.
        let width = t.rig.view.width as usize;
        let mirrored = |i: usize| i / width * width + (width - 1 - i % width);
        let uneven = covered
            .iter()
            .filter(|&&(i, _)| !within(shot.post[i], shot.post[mirrored(i)]))
            .count();
        frames.push((second, uneven, covered.len()));
    }
    println!("(second frame's share, pixels unlike their mirror, compared): {frames:?}");
    let [half, second, first] = frames[..] else {
        panic!("{frames:?}")
    };
    assert!((half.0 - 0.5).abs() < 1e-3 && half.1 == 0, "{half:?}");
    assert!((second.0 - 1.0).abs() < 1e-3, "{second:?}");
    assert!(first.0.abs() < 1e-3, "{first:?}");
    for f in [first, second] {
        assert!(
            f.1 as f32 > 0.5 * f.2 as f32,
            "a tilted frame is uneven: {f:?}"
        );
    }
}

/// Overlapping sprites under the lit goldens' point, spot and probes.
#[test]
fn overlapping_pixel_lit_sprites_match_the_twin() {
    let materials = vec![material(
        "test.px",
        ParticleLighting::LitPerPixel,
        Normal::Unconnected,
    )];
    let Some(mut t) = Test::new(WorldPos::ORIGIN, None, materials) else {
        return;
    };
    t.rig.view = common::rig::camera();
    let pre = t.shot();
    let id = t.spawn(
        &cloud(&sprite_render("test.px.0")),
        Vec3::new(0.0, 0.9, -0.6),
    );
    t.frame();
    t.frame();
    let post = t.shot();
    let all = sprites(&t.rig.particles(id), 0, COLOR);
    assert_eq!(all.len(), 12);
    let cam = sprite_camera(&t.rig.view);
    common::rig::assert_uncovered_unchanged(&t.rig.view, &cam, &all, &pre, &post);
    let data = published(WorldPos::ORIGIN);
    let forward = t.rig.r.scene().forward_light().clone();
    let light = |p: Vec3, n: Vec3, v: Vec3| {
        let inputs = ForwardInputs {
            position: p,
            locals: &data.lights,
            sun_visibility: 1.0,
            probe: probe_sh(&data.view, &data.probes, p),
        };
        corner_lighting(&forward, &inputs, n, v)
    };
    let ids = t.rig.read().ids();
    let (mut compared, mut double, mut worst) = (0, 0, 0.0f32);
    for (i, &gpu) in post.iter().enumerate() {
        if neighbourhood_edge(&ids, t.rig.view.width, t.rig.view.height, i) {
            continue;
        }
        let Some(covers) = covers(&t.rig.view, &cam, &all, i).filter(|c| !c.is_empty()) else {
            continue;
        };
        let mut want = pre[i];
        for &(k, c) in &covers {
            let l = pixel_light(&cam, &all[k], BEND, FLAT, c, &light);
            want = composite(&all[k], l, want);
        }
        assert!(within(gpu, want), "pixel {i}: gpu {gpu:?} twin {want:?}");
        worst = worst.max(error(gpu, want));
        compared += 1;
        double += usize::from(covers.len() >= 2);
    }
    println!("{compared} pixels, {double} under two or more, worst {worst:.3}");
    assert!(compared >= 300 && double >= 40, "{compared} {double}");
    assert_eq!(t.lit_runs(), (1, 1));
}

/// D7: Low draws the per-vertex pipeline, and moving between tiers compiles nothing.
#[test]
fn low_tier_draws_per_vertex_and_a_tier_change_compiles_nothing() {
    let origin = WorldPos::ORIGIN;
    let run = |lighting: ParticleLighting| -> Option<(Test, Vec<[f32; 4]>)> {
        // The same graph, normal map and all.
        let mut t = Test::new(
            origin,
            Some(near_lamp(origin)),
            vec![material("test.tier", lighting, Normal::Tilt)],
        )?;
        t.tilt("test.tier.0", [0.6, 0.0, 0.8]);
        t.set_tier("low");
        t.spawn(&cloud(&sprite_render("test.tier.0")), CENTRE);
        t.frame();
        t.frame();
        let shot = t.shot();
        Some((t, shot))
    };
    let Some((lit, lit_shot)) = run(ParticleLighting::Lit) else {
        return;
    };
    assert_eq!(lit.lit_runs(), (1, 0));
    let (mut t, low) = run(ParticleLighting::LitPerPixel).expect("second rig");
    assert_eq!(t.lit_runs(), (1, 0));
    assert_same_bits(&low, &lit_shot, "Low against Lit");

    let compiled = |t: &Test| {
        let c = t.rig.runtime.lock().unwrap().counters();
        (c.pso_compiles, c.pso_misses, c.pso_live)
    };
    let before = compiled(&t);
    let mut shots = Vec::new();
    for (tier, pixel) in [("medium", 1), ("high", 1), ("ultra", 1), ("low", 0)] {
        t.set_tier(tier);
        // The first frame of the tier already draws with it, no fallback between.
        t.frame();
        assert_eq!(t.lit_runs(), (1, pixel), "{tier}");
        assert_eq!(
            t.rig.counter(MaterialFeature::NAME, "particle.fallback"),
            0,
            "{tier}"
        );
        shots.push(t.rig.read().hdr());
    }
    assert_eq!(compiled(&t), before, "a tier change compiled a pipeline");
    let changed = shots[1]
        .iter()
        .zip(&shots[3])
        .filter(|(a, b)| !within(**a, **b))
        .count();
    println!("{changed} pixels differ between High and Low");
    assert!(changed >= 100, "{changed}");
}

/// D8: smoke paint is unlit on every tier, so the tier cannot change what shows through it.
#[test]
fn occluding_paint_is_the_same_on_every_tier() {
    let origin = WorldPos::ORIGIN;
    let run = |tier: &str| -> Option<(Test, Pixels, Pixels)> {
        let mut t = Test::new(
            origin,
            Some(near_lamp(origin)),
            vec![material(
                "test.smoke",
                ParticleLighting::LitPerPixel,
                Normal::Tilt,
            )],
        )?;
        t.set_tier(tier);
        let pre = t.shot();
        let system = cloud(&sprite_render("test.smoke.0"));
        let system = t.rig.vfx.load(&system).unwrap();
        let centre = origin.offset(CENTRE);
        let occluder = Occluder {
            volume: SightVolume {
                centre,
                shape: SightShape::Sphere { radius: 1.0 },
                core_depth: 2.0,
            },
            colour: [0.5, 0.5, 0.55],
        };
        let id = t
            .rig
            .vfx
            .spawn(SpawnVfx::new(system, centre, VfxSeed(7)).occluding(occluder))
            .unwrap();
        t.rig.vfx.set_spawn_scale(id, 1.0).unwrap();
        t.frame();
        t.frame();
        let shot = t.shot();
        assert_eq!(t.rig.particles(id).len(), 12, "{tier}");
        // It draws a run, and no lit one.
        assert_eq!(t.rig.counter(VfxFeature::NAME, "draw_runs"), 1, "{tier}");
        assert_eq!(t.lit_runs(), (0, 0), "{tier}");
        Some((t, pre, shot))
    };
    let Some((_, pre, first)) = run("low") else {
        return;
    };
    let painted = pre
        .iter()
        .zip(&first)
        .filter(|(a, b)| !within(**b, **a))
        .count();
    assert!(painted >= 1000, "{painted} smoky pixels");
    for tier in ["medium", "high", "ultra"] {
        let (_, _, shot) = run(tier).expect("another rig");
        assert_same_bits(&shot, &first, tier);
    }
}

/// D4: the other renderers have no pixel part, so they draw the material as `Lit`.
#[test]
fn other_renderers_draw_it_per_vertex() {
    let origin = WorldPos::ORIGIN;
    let materials = vec![
        material("test.lit", ParticleLighting::Lit, Normal::Tilt),
        material("test.px", ParticleLighting::LitPerPixel, Normal::Tilt),
    ];
    let Some(mut t) = Test::new(origin, Some(near_lamp(origin)), materials) else {
        return;
    };
    for render in ["Ribbon(blend: Alpha", "Beam(blend: Alpha", "Mesh("] {
        let mut shots = Vec::new();
        let pre = t.shot();
        for name in ["test.lit.0", "test.px.0"] {
            let system =
                cloud(&format!("{render}, material: Some(\"{name}\"))").replace("(,", "("));
            let id = t.spawn(&system, CENTRE);
            t.frame();
            t.frame();
            shots.push(t.shot());
            assert_eq!(t.lit_runs(), (1, 0), "{render} {name}");
            assert_eq!(t.rig.counter(MaterialFeature::NAME, "particle.fallback"), 0);
            t.stop(id);
            t.frame();
        }
        let drawn = pre
            .iter()
            .zip(&shots[0])
            .filter(|(a, b)| !within(**b, **a))
            .count();
        println!("{render}: {drawn} pixels drawn");
        assert!(drawn >= 100, "{render}: {drawn}");
        assert_same_bits(&shots[1], &shots[0], render);
    }
}
