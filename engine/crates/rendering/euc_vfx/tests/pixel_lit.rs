//! Sprites lit at each pixel (VFX-17), and ribbons, beams and meshes (VFX-28), on whatever adapter is present (lavapipe here), against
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
use euc_vfx::renderers::twin::{
    beam_corners, beam_tangent, mesh_triangles, ribbon_corners, ribbon_tangent, triangle_tangent,
};
use euc_vfx::sprite::twin::{
    bent_normal, corner, corner_lighting, interpolate, perturb_normal, pixel_normal, quad_tangent,
    SpriteCamera, CORNERS,
};
use euc_vfx::{
    MeshShape, Occluder, ParticleSample, SpawnVfx, StopMode, VfxFeature, VfxInstanceId, VfxSeed,
    VfxSystem,
};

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
    let run = |lighting: ParticleLighting, render: &str| -> Option<(Test, Vec<[f32; 4]>)> {
        // The same graph, normal map and all.
        let mut t = Test::new(
            origin,
            Some(near_lamp(origin)),
            vec![material("test.tier", lighting, Normal::Tilt)],
        )?;
        t.tilt("test.tier.0", [0.6, 0.0, 0.8]);
        t.set_tier("low");
        t.spawn(&cloud(render), CENTRE);
        t.frame();
        t.frame();
        let shot = t.shot();
        Some((t, shot))
    };
    let of = |render: &str| format!("{render}material: Some(\"test.tier.0\"))");
    for render in [
        sprite_render("test.tier.0"),
        of("Ribbon(blend: Alpha, "),
        of("Beam(blend: Alpha, "),
        of("Mesh("),
    ] {
        let Some((lit, lit_shot)) = run(ParticleLighting::Lit, &render) else {
            return;
        };
        assert_eq!(lit.lit_runs(), (1, 0));
        let (mut t, low) = run(ParticleLighting::LitPerPixel, &render).expect("second rig");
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
        println!("{render}: {changed} pixels differ between High and Low");
        assert!(changed >= 100, "{render}: {changed}");
    }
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

// ----- ribbons, beams and meshes (VFX-28) -----

/// One twin triangle: its corners, their normals and tangents as the pixel part writes them, their
/// uvs, and the face or segment it belongs to.
#[derive(Clone, Copy, Debug)]
struct Tri {
    p: [Vec3; 3],
    n: [Vec3; 3],
    t: [(Vec3, f32); 3],
    uv: [[f32; 2]; 3],
    part: usize,
}

/// What a triangle hands the fragment at a pixel.
struct Seen {
    part: usize,
    p: Vec3,
    n: Vec3,
    t: (Vec3, f32),
}

impl Tri {
    /// The ways in the triangle's plane that `u` grows and `v` shrinks, from its uvs alone.
    fn ways(&self) -> [Vec3; 2] {
        let [e1, e2] = [self.p[1] - self.p[0], self.p[2] - self.p[0]];
        let n = e1.cross(e2);
        // The gradient of a value from its rises along the two edges.
        let gradient = |c: usize| {
            let [a, b] = [1, 2].map(|k| self.uv[k][c] - self.uv[0][c]);
            (e2.cross(n) * a + n.cross(e1) * b) * (1.0 / n.dot(n))
        };
        [gradient(0), gradient(1) * -1.0].map(Vec3::normalize_or_zero)
    }

    /// The barycentric weights where a ray meets it (Moeller and Trumbore).
    fn hit(&self, o: Vec3, d: Vec3) -> Option<[f32; 3]> {
        let (e1, e2) = (self.p[1] - self.p[0], self.p[2] - self.p[0]);
        let h = d.cross(e2);
        let a = e1.dot(h);
        if a.abs() < 1e-9 {
            return None;
        }
        let s = o - self.p[0];
        let u = s.dot(h) / a;
        let q = s.cross(e1);
        let v = d.dot(q) / a;
        (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then_some([1.0 - u - v, u, v])
    }
}

/// The two triangles of a quad in `vfx_quad` order, from its corners in `CORNERS` order.
fn quad(
    p: [Vec3; 4],
    n: [Vec3; 4],
    t: [(Vec3, f32); 4],
    uv: [[f32; 2]; 4],
    part: usize,
) -> [Tri; 2] {
    [[0, 1, 2], [0, 2, 3]].map(|k| Tri {
        p: k.map(|i| p[i]),
        n: k.map(|i| n[i]),
        t: k.map(|i| t[i]),
        uv: k.map(|i| uv[i]),
        part,
    })
}

/// The triangle under a point of pixel `i`, `(0.5, 0.5)` its centre.
fn under(view: &View, tris: &[Tri], i: usize, (dx, dy): (f32, f32)) -> Option<Seen> {
    let inv = view.view_proj(WorldPos::ORIGIN).inverse().unwrap();
    let x = (i as u32 % view.width) as f32 + dx;
    let y = (i as u32 / view.width) as f32 + dy;
    let ndc_x = x / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - y / view.height as f32 * 2.0;
    let eye = view.position.relative_to(WorldPos::ORIGIN);
    let d = (inv.project_point(Vec3::new(ndc_x, ndc_y, 0.5)) - eye).normalize_or_zero();
    tris.iter().find_map(|t| {
        let w = t.hit(eye, d)?;
        let mix = |v: [Vec3; 3]| v[0] * w[0] + v[1] * w[1] + v[2] * w[2];
        Some(Seen {
            part: t.part,
            p: mix(t.p),
            n: mix(t.n).normalize_or_zero(),
            t: (
                mix(t.t.map(|t| t.0)),
                (0..3).map(|k| t.t[k].1 * w[k]).sum::<f32>().signum(),
            ),
        })
    })
}

/// The pixels whose middle is a third of a pixel inside one part, and what is seen there.
fn insides(view: &View, tris: &[Tri]) -> Vec<(usize, Seen)> {
    (0..(view.width * view.height) as usize)
        .filter_map(|i| {
            let seen = under(view, tris, i, (0.5, 0.5))?;
            [(0.17, 0.5), (0.83, 0.5), (0.5, 0.17), (0.5, 0.83)]
                .into_iter()
                .all(|at| under(view, tris, i, at).is_some_and(|s| s.part == seen.part))
                .then_some((i, seen))
        })
        .collect()
}

/// What each renderer draws from an effect's particles, seen by `cam`; `mesh` is a mesh's shape.
fn drawn(
    cam: &SpriteCamera,
    samples: &[ParticleSample],
    render: &str,
    mesh: Option<MeshShape>,
) -> Vec<Tri> {
    if let Some(shape) = mesh {
        let s = &samples[0];
        let front = mesh_triangles(
            cam.position,
            shape,
            s.position,
            s.velocity,
            s.size,
            STRETCH,
            0.0,
            s.age,
            s.random,
        );
        // Triangles of one face share their normal's bits.
        let mut normals: Vec<Vec3> = Vec::new();
        return front
            .iter()
            .map(|t| {
                let known = normals.iter().position(|n| *n == t.normal);
                let part = known.unwrap_or_else(|| {
                    normals.push(t.normal);
                    normals.len() - 1
                });
                Tri {
                    p: t.corners,
                    n: [t.normal; 3],
                    t: [triangle_tangent(t.normal, t.corners, t.uvs); 3],
                    uv: t.uvs,
                    part,
                }
            })
            .collect();
    }
    if render.starts_with("Beam") {
        let s = &samples[0];
        let to_cam = (cam.position - s.position).normalize_or_zero();
        return quad(
            beam_corners(cam, s.position, s.velocity, s.size, 1.0),
            [to_cam; 4],
            [beam_tangent(cam, s.position, s.velocity); 4],
            CORNERS.map(|q| [q[0] * 0.5 + 0.5, 0.5 - q[1] * 0.5]),
            0,
        )
        .to_vec();
    }
    let sizes: Vec<_> = samples.iter().map(|s| (s.position, s.size)).collect();
    let ages: Vec<_> = samples.iter().map(|s| (s.position, t_of(s))).collect();
    (0..samples.len() - 1)
        .flat_map(|s| {
            let ends = CORNERS.map(|q| if q[0] < 0.0 { s } else { s + 1 });
            let uv = [0, 1, 2, 3].map(|c| [ages[ends[c]].1, 0.5 - CORNERS[c][1] * 0.5]);
            quad(
                ribbon_corners(cam, &sizes, s),
                ends.map(|k| (cam.position - samples[k].position).normalize_or_zero()),
                ends.map(|k| ribbon_tangent(cam, &ages, k)),
                uv,
                s,
            )
        })
        .collect()
}

fn t_of(s: &ParticleSample) -> f32 {
    (s.age / s.lifetime.max(1e-6)).clamp(0.0, 1.0)
}

const STRETCH: f32 = 1.4;
/// What each renderer draws one of, for `effect`: how it is spawned, its render module without its
/// material, where from the hero's centre, and how many steps later it is looked at.
type Shape = (&'static str, &'static str, Vec3, u32);
/// A metre of beam, a little up from level.
const BEAM: Shape = (
    "SpawnBurst(at_s: 0.0, count: 1), Lifetime(min_s: 100.0, max_s: 100.0), \
     VelocityCone(direction: (1.0, 0.3, 0.2), angle_deg: 0.0, min_mps: 1.0, max_mps: 1.0), \
     InitSize(min_m: 0.5, max_m: 0.5)",
    "Beam(blend: Alpha, length_s: 1.0",
    Vec3::new(0.4, 0.0, 0.0),
    6,
);
/// Two metres of trail. No particle has died, and with lifetimes this far apart a younger one can be
/// further through its life than the one before it.
const RIBBON: Shape = (
    "SpawnRate(per_second: 4.0), Lifetime(min_s: 2.6, max_s: 20.0), \
     VelocityCone(direction: (1.0, 0.1, 0.0), angle_deg: 0.0, min_mps: 1.0, max_mps: 1.0), \
     InitSize(min_m: 0.5, max_m: 0.5)",
    "Ribbon(blend: Alpha",
    Vec3::new(-1.0, 0.0, 0.0),
    132,
);
const SOLID: &str = "SpawnBurst(at_s: 0.0, count: 1), Lifetime(min_s: 100.0, max_s: 100.0), \
     InitSize(min_m: 0.45, max_m: 0.45)";
const BOX: Shape = (
    SOLID,
    "Mesh(shape: Box, stretch: 1.4, spin_rps: 0.0",
    Vec3::ZERO,
    2,
);
const PRISM: Shape = (
    SOLID,
    "Mesh(shape: Prism, stretch: 1.4, spin_rps: 0.0",
    Vec3::ZERO,
    2,
);

fn mesh_of(render: &str) -> Option<MeshShape> {
    match render {
        r if r.contains("Box") => Some(MeshShape::Box),
        r if r.contains("Prism") => Some(MeshShape::Prism),
        _ => None,
    }
}

impl Test {
    /// Spawns `shape` drawn with `material` in `color` and runs to the step it is looked at.
    fn show(&mut self, shape: Shape, material: &str, [r, g, b, a]: [f32; 4]) -> VfxInstanceId {
        let (modules, render, offset, steps) = shape;
        let text = format!(
            "(version: 1, name: \"one\", category: Ambient, bounds_m: 3.0, emitters: [(name: \"e\", \
             max_particles: 64, modules: [{modules}, \
             ColorOverLife(keys: [(0.0, ({r:?}, {g:?}, {b:?}, {a:?}))]), \
             {render}, material: Some(\"{material}\"))])])"
        );
        let id = self.spawn(
            &VfxSystem::from_ron(&text).expect("effect"),
            CENTRE + offset,
        );
        for _ in 0..steps.div_ceil(6) {
            self.step += 6;
            self.rig.frame(self.step);
        }
        self.rig.wait();
        self.again();
        id
    }

    /// The same step drawn again.
    fn again(&mut self) -> Pixels {
        self.rig.frame(self.step);
        self.rig.read().hdr()
    }

    fn tris(&self, id: VfxInstanceId, render: &str) -> Vec<Tri> {
        let mut samples = self.rig.particles(id);
        samples.sort_by_key(|s| s.serial);
        drawn(
            &sprite_camera(&self.rig.view),
            &samples,
            render,
            mesh_of(render),
        )
    }
}

/// Goal: a lamp close to a ribbon, a beam or a solid with a normal map is a spot on it, where the
/// map turns it.
#[test]
fn ribbons_beams_and_meshes_are_lit_at_each_pixel() {
    let origin = WorldPos::ORIGIN;
    let materials = vec![
        material("test.lit", ParticleLighting::Lit, Normal::Tilt),
        material("test.px", ParticleLighting::LitPerPixel, Normal::Tilt),
    ];
    let Some(mut t) = Test::new(origin, Some(near_lamp(origin)), materials) else {
        return;
    };
    let tilt = [0.48, 0.36, 0.8];
    t.tilt("test.px.0", tilt);
    for shape in [RIBBON, BEAM, BOX, PRISM] {
        let render = shape.1;
        // Clear of a solid's faces.
        let off = match mesh_of(render) {
            Some(_) => Vec3::new(0.25, 0.3, 0.6),
            None => Vec3::new(0.0, 0.1, 0.25),
        };
        t.set_lamps(vec![Lamp {
            at: origin.offset(CENTRE + off),
            intensity: 1.0,
        }]);
        let pre = t.shot();
        let id = t.show(shape, "test.px.0", COLOR);
        assert_eq!(t.lit_runs(), (1, 1), "{render}");
        assert_eq!(t.rig.counter(MaterialFeature::NAME, "particle.fallback"), 0);
        let post = t.rig.read().hdr();
        let tris = t.tris(id, render);
        t.stop(id);
        t.frame();
        let id = t.show(shape, "test.lit.0", COLOR);
        assert_eq!(t.lit_runs(), (1, 0), "{render}");
        let lit = t.rig.read().hdr();
        t.stop(id);
        t.frame();

        let lamps = t.lamps.lock().unwrap().clone().unwrap();
        let light = lamp_light(&t.rig, &lamps);
        let eye = t.rig.view.position.relative_to(origin);
        let (mut worst, mut unlike) = (0.0f32, 0);
        let pixels = insides(&t.rig.view, &tris);
        for (i, seen) in &pixels {
            let n = perturb_normal(seen.n, seen.t, tilt);
            let l = light(seen.p, n, (eye - seen.p).normalize_or_zero());
            let rgb = [COLOR[0], COLOR[1], COLOR[2]];
            let want = over(pre[*i], shade(PIXEL, rgb, [0.0; 3], COLOR[3], l, 1.0));
            assert!(
                within(post[*i], want),
                "{render}: pixel {i}: gpu {:?} twin {want:?}",
                post[*i]
            );
            worst = worst.max(error(post[*i], want));
            unlike += usize::from(!within(post[*i], lit[*i]));
        }
        println!(
            "{render}: {} pixels, worst {worst:.3} of the tolerance, {unlike} unlike Lit",
            pixels.len()
        );
        assert!(pixels.len() >= 100 && unlike >= 100, "{render}");
    }
    assert_eq!(t.rig.r.device().take_validation_errors(), Vec::new());
}

/// With a lamp in front of a part's middle, a map that leans one way makes the side bright from
/// which the lamp is that way, by the uvs alone, and the flipped map the other.
fn assert_the_map_turns_it(t: &mut Test, tris: &[Tri], part: usize, what: &str) {
    let of: Vec<&Tri> = tris.iter().filter(|tri| tri.part == part).collect();
    let corners = of.iter().flat_map(|tri| tri.p);
    let middle = corners.fold(Vec3::ZERO, |sum, p| sum + p) * (1.0 / (3 * of.len()) as f32);
    let lamp = middle + of[0].n[0] * 0.15;
    t.set_lamps(vec![Lamp {
        at: WorldPos::ORIGIN.offset(lamp),
        intensity: 1.0,
    }]);
    let pixels = insides(&t.rig.view, tris);
    for (axis, way) in of[0].ways().into_iter().enumerate() {
        for sign in [1.0, -1.0] {
            let mut tilt = [0.0, 0.0, 0.8];
            tilt[axis] = 0.6 * sign;
            t.tilt("test.px.0", tilt);
            let shot = t.again();
            // The mean light of the side the map leans from, and of the other.
            let mut sides = [(0.0, 0); 2];
            for (i, seen) in pixels.iter().filter(|(_, seen)| seen.part == part) {
                let side = &mut sides[usize::from((seen.p - middle).dot(way) * sign > 0.0)];
                *side = (side.0 + luminance(shot[*i]), side.1 + 1);
            }
            let [bright, dark] = sides.map(|(sum, n)| sum / n as f32);
            let enough = sides[0].1 >= 25 && sides[1].1 >= 25;
            assert!(enough, "{what} {tilt:?}: {sides:?}");
            assert!(bright > 1.2 * dark, "{what} {tilt:?}: {bright} {dark}");
        }
    }
}

#[test]
fn a_turned_map_turns_the_light() {
    let origin = WorldPos::ORIGIN;
    let materials = vec![material(
        "test.px",
        ParticleLighting::LitPerPixel,
        Normal::Tilt,
    )];
    let Some(mut t) = Test::new(origin, Some(near_lamp(origin)), materials) else {
        return;
    };
    let opaque = [0.8, 0.7, 0.6, 1.0];
    let id = t.show(BEAM, "test.px.0", opaque);
    let tris = t.tris(id, BEAM.1);
    assert_the_map_turns_it(&mut t, &tris, 0, "beam");
    t.stop(id);

    // The segments whose ends agree with them on which way `u` runs.
    let id = t.show(RIBBON, "test.px.0", opaque);
    let tris = t.tris(id, RIBBON.1);
    let mut ways = [0, 0];
    for part in 0..tris.len() / 2 {
        let tri = &tris[2 * part];
        let u = tri.ways()[0];
        if tri.t.iter().all(|(along, _)| along.dot(u) > 0.9) {
            let forward = tri.uv[1][0] > tri.uv[0][0];
            ways[usize::from(forward)] += 1;
            assert_the_map_turns_it(&mut t, &tris, part, &format!("segment {part}"));
        }
    }
    println!("{ways:?} segments with u running back and forward");
    assert!(ways[0] > 0 && ways[1] > 0, "{ways:?}");
    t.stop(id);

    for (shape, faces) in [(BOX, 6), (PRISM, 8)] {
        let id = t.show(shape, "test.px.0", opaque);
        let solid = mesh_of(shape.1).unwrap();
        // Every face's own normal, turned as the particle is: seen from far off along each.
        let s = t.rig.particles(id)[0];
        let mut normals: Vec<Vec3> = Vec::new();
        for way in [Vec3::new(1.0, 1.0, 1.0), Vec3::new(-1.0, -1.0, -1.0)] {
            for turn in [
                Vec3::ZERO,
                Vec3::new(0.0, 0.0, -2.0),
                Vec3::new(-2.0, 0.0, 0.0),
            ] {
                let eye = s.position + (way + turn * way.x) * 50.0;
                let seen = mesh_triangles(
                    eye, solid, s.position, s.velocity, s.size, STRETCH, 0.0, s.age, s.random,
                );
                for tri in seen {
                    if !normals.contains(&tri.normal) {
                        normals.push(tri.normal);
                    }
                }
            }
        }
        assert_eq!(normals.len(), faces);
        for (k, n) in normals.into_iter().enumerate() {
            let eye = s.position + n * 0.85 + Vec3::new(0.05, 0.03, 0.04);
            t.rig.view = View::perspective(ViewId(0), origin.offset(eye), 1.0, 128, 128)
                .looking_at(origin.offset(s.position));
            let tris = t.tris(id, shape.1);
            let part = tris.iter().find(|tri| tri.n[0] == n).unwrap().part;
            assert_the_map_turns_it(&mut t, &tris, part, &format!("{solid:?} face {k}"));
        }
        t.rig.view = hero_view(origin, 128);
        t.stop(id);
    }
}
