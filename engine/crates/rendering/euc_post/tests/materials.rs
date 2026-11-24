//! Post-process materials (MAT-17) on whatever adapter is present (lavapipe in CI): post draws
//! the materials a view's stack names before the grade, and what they draw is the materials'
//! CPU twin over a known image. Each test returns early without an adapter.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_materials::post::twin;
use euc_materials::{
    Material, MaterialDomain, MaterialFeature, MaterialGraph, MaterialInstance, MaterialRuntime,
    MaterialSettings, NodeId, NodeOp, SharedRuntime,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_post::{PostFeature, PostHandle, PostMaterial, PostStack, Stage};
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, InstanceDesc, MaterialId, MaterialParams, MeshData,
    PassKind, PrepareContext, RenderError, RenderFeature, RenderGraph, Renderer, RendererDesc,
    TextureWrite, View, ViewId, SCENE_HDR,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};

const SIZE: u32 = 64;
const WAIT: Duration = Duration::from_secs(120);

type Image = Arc<Mutex<Option<Vec<[f32; 4]>>>>;

/// Copies a CPU image into `scene.hdr` after the opaque pass, so post reads exactly it.
struct HdrSource {
    image: Image,
    texture: Option<Texture>,
}

impl RenderFeature for HdrSource {
    fn name(&self) -> &'static str {
        "test.hdr_source"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        self.texture = Some(ctx.device.create_texture(&TextureDesc::d2(
            "test.hdr_source",
            SIZE,
            SIZE,
            Format::Rgba16Float,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?);
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let pending = self.image.lock().ok().and_then(|mut i| i.take());
        if let (Some(texels), Some(texture)) = (pending, self.texture) {
            let bytes: Vec<u8> = texels
                .iter()
                .flat_map(|t| t.iter().flat_map(|v| euc_rhi::f32_to_f16(*v).to_le_bytes()))
                .collect();
            ctx.device
                .write_texture(texture, &TextureRegion::full(SIZE, SIZE), &bytes, None)?;
        }
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(source) = self.texture else { return };
        graph.add_pass(
            "test.hdr_source",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let target = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.write_texture(t, TextureWrite::Copy));
                Box::new(move |ctx| {
                    if let Some(dst) = target.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(SIZE, SIZE);
                        ctx.encoder.copy_texture(source, &region, dst, &region);
                    }
                })
            },
        );
    }
}

struct Rig {
    r: Renderer,
    runtime: SharedRuntime,
    post: PostHandle,
    image: Image,
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn view() -> View {
    View::perspective(ViewId(0), at(0.0, 0.0, 0.0), 1.0, SIZE, SIZE).looking_at(at(0.0, 0.0, -1.0))
}

/// Post without TAA, bloom or exposure changes, so the image before the grade is the
/// materials' over the scene.
fn quiet() -> PostStack {
    let mut stack = PostStack::default();
    stack.taa.enabled = false;
    stack.bloom.enabled = false;
    stack
}

impl Rig {
    /// The material feature, post drawing materials when `materials` is set, and with
    /// `source` a known image in `scene.hdr`.
    fn new(source: bool, materials: bool) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let settings = MaterialSettings {
            param_buffer_mb: 16,
            ..MaterialSettings::default()
        };
        let runtime = MaterialRuntime::new(&device, settings)
            .expect("runtime")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        let image: Image = Arc::default();
        if source {
            r.add_feature(Box::new(HdrSource {
                image: image.clone(),
                texture: None,
            }))
            .expect("source");
        }
        let feature = if materials {
            PostFeature::with_materials(runtime.clone())
        } else {
            PostFeature::new()
        };
        let post = feature.handle();
        post.set_stack(quiet());
        r.add_feature(Box::new(feature)).expect("post");
        post.request_capture(&[Stage::PreGrade, Stage::Final]);
        Some(Self {
            r,
            runtime,
            post,
            image,
        })
    }

    fn show(&self, f: impl Fn(u32, u32) -> [f32; 3]) {
        let texels = (0..SIZE * SIZE)
            .map(|i| {
                let c = f(i % SIZE, i / SIZE);
                [c[0], c[1], c[2], 1.0]
            })
            .collect();
        *self.image.lock().unwrap() = Some(texels);
    }

    /// Adds `graph` as a PostProcess material and one instance of it.
    fn material(&mut self, name: &str, graph: MaterialGraph) -> MaterialId {
        let mut runtime = self.runtime.lock().unwrap();
        runtime.add_material(Material::new(name, graph)).unwrap();
        runtime
            .add_instance(
                self.r.scene_mut(),
                MaterialInstance::new(format!("{name}.i"), name),
            )
            .unwrap()
    }

    fn draw(&self, materials: &[(MaterialId, f32)]) {
        self.post.update(|stack| {
            stack.materials = materials
                .iter()
                .map(|(material, weight)| PostMaterial {
                    material: *material,
                    weight: *weight,
                })
                .collect();
        });
    }

    fn render(&mut self, frames: u32) {
        for _ in 0..frames {
            self.r
                .render(&FrameInput {
                    views: &[view()],
                    time: 0.0,
                })
                .expect("frame");
        }
    }

    /// Waits for pipelines, then renders three frames: the instances bind on the first.
    fn settle(&mut self) {
        self.runtime.lock().unwrap().wait_idle(WAIT);
        self.render(3);
    }

    fn read(&self, stage: Stage) -> Vec<[f32; 4]> {
        self.post
            .read_capture(self.r.device(), ViewId(0), stage)
            .expect("capture")
            .to_f32()
            .expect("texels")
    }
}

fn scene_at(x: u32, y: u32) -> [f32; 3] {
    [x as f32 / 16.0, y as f32 / 32.0, 0.5]
}

/// `emissive` from `colour`, through `scale` (per channel) and `add`, at `opacity`.
fn graph(scale: [f32; 4], add: [f32; 4], opacity: f32) -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::PostProcess);
    let scene = g.add(NodeOp::SceneColor);
    let factor = g.add(NodeOp::Color { value: scale });
    let scaled = g.add(NodeOp::Multiply);
    g.connect(scene, "rgba", scaled, "a");
    g.connect(factor, "out", scaled, "b");
    let offset = g.add(NodeOp::Color { value: add });
    let sum = g.add(NodeOp::Add);
    g.connect(scaled, "out", sum, "a");
    g.connect(offset, "out", sum, "b");
    let rgb = g.add(NodeOp::Swizzle { mask: "rgb".into() });
    g.connect(sum, "out", rgb, "x");
    g.connect_output(rgb, "out", "emissive");
    let alpha = g.add(NodeOp::Constant {
        value: vec![opacity],
    });
    g.connect_output(alpha, "out", "opacity");
    g
}

fn close(got: [f32; 4], want: [f32; 4], what: &str) {
    for i in 0..3 {
        let tolerance = 2e-3 * want[i].abs().max(1.0);
        assert!(
            (got[i] - want[i]).abs() <= tolerance,
            "{what}: got {got:?}, want {want:?}"
        );
    }
}

#[test]
fn a_post_material_matches_the_twin_over_a_known_image() {
    let Some(mut rig) = Rig::new(true, true) else {
        eprintln!("no adapter: skipped");
        return;
    };
    rig.show(scene_at);
    let tint = rig.material("tint", graph([0.25, 2.0, 1.0, 1.0], [0.0; 4], 0.75));
    rig.draw(&[(tint, 0.5)]);
    rig.settle();
    let image = rig.read(Stage::PreGrade);
    for (x, y) in [(0, 0), (5, 9), (31, 40), (63, 63), (20, 2)] {
        let s = scene_at(x, y);
        let scene = [s[0], s[1], s[2], 1.0];
        let want = twin::blend(scene, [s[0] * 0.25, s[1] * 2.0, s[2]], 0.75, 0.5);
        close(image[(y * SIZE + x) as usize], want, &format!("({x}, {y})"));
    }
    let counters = rig.runtime.lock().unwrap().counters();
    assert_eq!((counters.post_drawn, counters.post_pending), (1, 0));
}

#[test]
fn post_materials_draw_before_the_grade_in_order() {
    let Some(mut rig) = Rig::new(true, true) else {
        return;
    };
    rig.show(scene_at);
    let plus_one = rig.material("plus_one", graph([1.0; 4], [1.0; 4], 1.0));
    let double = rig.material("double", graph([2.0; 4], [0.0; 4], 1.0));
    let (x, y) = (12, 20);
    let s = scene_at(x, y);
    for (order, want) in [
        ([plus_one, double], s.map(|c| (c + 1.0) * 2.0)),
        ([double, plus_one], s.map(|c| c * 2.0 + 1.0)),
    ] {
        rig.draw(&[(order[0], 1.0), (order[1], 1.0)]);
        rig.settle();
        let got = rig.read(Stage::PreGrade)[(y * SIZE + x) as usize];
        close(got, [want[0], want[1], want[2], 1.0], &format!("{order:?}"));
    }
    // A weight of zero draws nothing, and the final image is graded from the materials'.
    rig.draw(&[(plus_one, 0.0), (double, 1.0)]);
    rig.settle();
    let got = rig.read(Stage::PreGrade)[(y * SIZE + x) as usize];
    close(
        got,
        [s[0] * 2.0, s[1] * 2.0, s[2] * 2.0, 1.0],
        "zero weight",
    );
    assert_eq!(rig.runtime.lock().unwrap().counters().post_drawn, 1);
}

#[test]
fn scene_depth_reads_metres_and_the_sky() {
    let Some(mut rig) = Rig::new(false, true) else {
        return;
    };
    // A box whose near face is 4.5 m in front of the camera, over the middle of the view.
    let device = rig.r.device().clone();
    let scene = rig.r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let mut desc = InstanceDesc::new(geometry, at(0.0, 0.0, -5.0));
    desc.scale = Vec3::new(2.0, 2.0, 1.0);
    desc.material = scene.add_material(MaterialParams::default());
    scene.spawn(desc).unwrap();
    // Red: metres / 10; green: metres / 1e6 (the sky is 1); blue: the raw depth.
    let mut g = MaterialGraph::new(MaterialDomain::PostProcess);
    let depth = g.add(NodeOp::SceneDepth);
    let scale = |g: &mut MaterialGraph, by: f32| -> NodeId {
        let k = g.add(NodeOp::Constant { value: vec![by] });
        let m = g.add(NodeOp::Multiply);
        g.connect(depth, "linear", m, "a");
        g.connect(k, "out", m, "b");
        m
    };
    let red = scale(&mut g, 0.1);
    let green = scale(&mut g, 1e-6);
    let rgb = g.add(NodeOp::Combine);
    g.connect(red, "out", rgb, "x");
    g.connect(green, "out", rgb, "y");
    g.connect(depth, "raw", rgb, "z");
    g.connect_output(rgb, "out", "emissive");
    let id = rig.material("depth", g);
    rig.draw(&[(id, 1.0)]);
    rig.settle();
    let image = rig.read(Stage::PreGrade);
    let middle = image[(32 * SIZE + 32) as usize];
    assert!((middle[0] - 0.45).abs() < 2e-3, "{middle:?}");
    assert!(middle[2] > 0.0, "{middle:?}");
    let corner = image[0];
    assert!(
        (corner[1] - twin::SKY_DEPTH_M * 1e-6).abs() < 1e-3,
        "{corner:?}"
    );
    assert_eq!(corner[2], 0.0, "{corner:?}");
}

#[test]
fn a_post_material_that_fails_draws_nothing_and_is_counted() {
    let Some(mut rig) = Rig::new(true, true) else {
        return;
    };
    rig.show(scene_at);
    // The graph checks pass; the device refuses the module.
    rig.runtime
        .lock()
        .unwrap()
        .set_include(
            "broken",
            "fn broken(x: vec3<f32>) -> vec3<f32> { return no_such_value; }",
        )
        .unwrap();
    let mut g = MaterialGraph::new(MaterialDomain::PostProcess);
    let scene = g.add(NodeOp::SceneColor);
    let call = g.add(NodeOp::Custom {
        include: "broken".into(),
        function: "broken".into(),
        inputs: vec![("x".into(), euc_materials::ValueType::Vec3)],
        output: euc_materials::ValueType::Vec3,
    });
    g.connect(scene, "rgb", call, "x");
    g.connect_output(call, "out", "emissive");
    let broken = rig.material("broken", g);
    rig.draw(&[(broken, 1.0)]);
    rig.settle();
    let image = rig.read(Stage::PreGrade);
    let (x, y) = (7, 50);
    let s = scene_at(x, y);
    close(
        image[(y * SIZE + x) as usize],
        [s[0], s[1], s[2], 1.0],
        "skipped",
    );
    let counters = rig.runtime.lock().unwrap().counters();
    assert_eq!((counters.post_drawn, counters.post_pending), (0, 1));
}

#[test]
fn without_materials_post_draws_as_before() {
    let frames = |materials: bool| -> Option<Vec<[f32; 4]>> {
        let mut rig = Rig::new(true, materials)?;
        rig.show(scene_at);
        rig.settle();
        Some(rig.read(Stage::Final))
    };
    let (Some(plain), Some(with)) = (frames(false), frames(true)) else {
        return;
    };
    assert_eq!(plain, with);
}
