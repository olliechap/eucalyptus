//! UI materials (MAT-18) on whatever adapter is present (lavapipe here): a `DrawCmd::Material`
//! quad is drawn by its Ui-domain material in its place in the draw list, clipped like any
//! other, and writes what the materials' CPU twin says. Each test returns early without an
//! adapter. Built with the `materials` feature only.

use std::time::Duration;

use euc_materials::ui::twin;
use euc_materials::{
    Material, MaterialDomain, MaterialFeature, MaterialGraph, MaterialInstance, MaterialRuntime,
    MaterialSettings, NodeOp, SharedRuntime, ValueType,
};
use euc_math::WorldPos;
use euc_renderer::{FrameInput, MaterialId, Renderer, RendererDesc, View, ViewId};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureUsage};
use euc_ui::{Color, DrawCmd, DrawList, GlyphAtlas, ImageStore, Rect, UiFrameHandle, UiRenderer};

const W: u32 = 96;
const H: u32 = 64;
const WAIT: Duration = Duration::from_secs(120);

/// A renderer that owns the GPU scene the material runtime gives ids from, and runs the
/// runtime's frames.
struct Rig {
    r: Renderer,
    runtime: SharedRuntime,
}

impl Rig {
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(
            &device,
            MaterialSettings {
                param_buffer_mb: 16,
                ..MaterialSettings::default()
            },
        )
        .expect("runtime")
        .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("material feature");
        Some(Self { r, runtime })
    }

    fn device(&self) -> Device {
        self.r.device().clone()
    }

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

    /// Waits for pipelines and runs two renderer frames, which bind the instances.
    fn settle(&mut self) {
        self.runtime.lock().unwrap().wait_idle(WAIT);
        let view = View::perspective(ViewId(0), WorldPos::default(), 1.0, 8, 8);
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: 0.0,
                })
                .expect("frame");
        }
    }

    /// A UI renderer for `format` drawing materials from the runtime.
    fn ui(&self, format: Format) -> UiRenderer {
        let mut ui = UiRenderer::new(self.r.device(), format).unwrap();
        ui.set_materials(self.runtime.clone()).unwrap();
        ui
    }
}

fn target(device: &Device, format: Format) -> Texture {
    device
        .create_texture(&TextureDesc::d2(
            "test.ui.target",
            W,
            H,
            format,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap()
}

fn draw(rig: &mut Rig, ui: &mut UiRenderer, list: &DrawList, format: Format) -> Vec<u8> {
    let device = rig.device();
    let frame = UiFrameHandle::new();
    frame.submit_parts(list, &GlyphAtlas::default(), &ImageStore::new());
    let out = target(&device, format);
    // The runtime's counters are this frame's once the renderer has begun one.
    rig.settle();
    ui.render_frame(&frame, out, Some(Color::BLACK)).unwrap();
    device.read_texture_rgba8(out).unwrap()
}

fn pixel(image: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [image[i], image[i + 1], image[i + 2], image[i + 3]]
}

/// `base_color` = (u, v, 0.25) times the tint, `opacity` = `opacity`.
fn gradient(opacity: f32) -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Ui);
    let uv = g.add(NodeOp::TexCoord);
    let u = g.add(NodeOp::Swizzle { mask: "x".into() });
    let v = g.add(NodeOp::Swizzle { mask: "y".into() });
    g.connect(uv, "out", u, "x");
    g.connect(uv, "out", v, "x");
    let quarter = g.add(NodeOp::Constant { value: vec![0.25] });
    let rgb = g.add(NodeOp::Combine);
    g.connect(u, "out", rgb, "x");
    g.connect(v, "out", rgb, "y");
    g.connect(quarter, "out", rgb, "z");
    let tint = g.add(NodeOp::VertexColor);
    let tinted = g.add(NodeOp::Multiply);
    g.connect(rgb, "out", tinted, "a");
    g.connect(tint, "rgb", tinted, "b");
    g.connect_output(tinted, "out", "base_color");
    let alpha = g.add(NodeOp::Constant {
        value: vec![opacity],
    });
    g.connect_output(alpha, "out", "opacity");
    g
}

fn quad(material: MaterialId, rect: Rect, tint: Color) -> DrawCmd {
    DrawCmd::Material {
        rect,
        material: material.0,
        uv: Rect::new(0.0, 0.0, 1.0, 1.0),
        tint,
    }
}

fn byte(c: f32) -> f32 {
    (c.clamp(0.0, 1.0) * 255.0).round()
}

fn near(got: [u8; 4], want: [f32; 3], what: &str) {
    for i in 0..3 {
        assert!(
            (f32::from(got[i]) - want[i]).abs() <= 1.0,
            "{what}: got {got:?}, want {want:?}"
        );
    }
}

#[test]
fn a_ui_material_matches_the_twin_on_srgb_and_unorm_targets() {
    let Some(mut rig) = Rig::new() else {
        eprintln!("no adapter: skipped");
        return;
    };
    let id = rig.material("gradient", gradient(1.0));
    let half = rig.material("gradient_half", gradient(0.5));
    let rect = Rect::new(8.0, 8.0, 64.0, 32.0);
    // A tint of sRGB 0.5 grey on the quad: linear 0.214 a channel.
    let grey = Color::rgba(0.5, 0.5, 0.5, 1.0);
    let tint = twin::srgb_decode(0.5);
    for (format, linear) in [(Format::Rgba8UnormSrgb, true), (Format::Rgba8Unorm, false)] {
        let mut ui = rig.ui(format);
        let mut list = DrawList::new();
        list.push(quad(id, rect, Color::WHITE));
        list.push(quad(id, Rect::new(8.0, 44.0, 32.0, 16.0), grey));
        list.push(quad(half, Rect::new(48.0, 44.0, 32.0, 16.0), Color::WHITE));
        let image = draw(&mut rig, &mut ui, &list, format);
        for (x, y) in [(8, 8), (20, 30), (71, 39), (40, 10)] {
            let (u, v) = ((x as f32 + 0.5 - 8.0) / 64.0, (y as f32 + 0.5 - 8.0) / 32.0);
            let shaded = twin::shade([u, v, 0.25], 1.0, linear, 1.0);
            // What is stored is sRGB either way: the target encodes linear values.
            let stored = shaded.map(|c| if linear { twin::srgb_encode(c) } else { c });
            near(
                pixel(&image, x, y),
                [byte(stored[0]), byte(stored[1]), byte(stored[2])],
                &format!("{format:?} ({x}, {y})"),
            );
        }
        // The tint is the vertex colour, linear.
        let (x, y) = (20, 50);
        let (u, v) = (
            (x as f32 + 0.5 - 8.0) / 32.0,
            (y as f32 + 0.5 - 44.0) / 16.0,
        );
        let shaded = twin::shade([u * tint, v * tint, 0.25 * tint], 1.0, linear, 1.0);
        let stored = shaded.map(|c| if linear { twin::srgb_encode(c) } else { c });
        near(
            pixel(&image, x, y),
            [byte(stored[0]), byte(stored[1]), byte(stored[2])],
            &format!("{format:?} tint"),
        );
        // Half opacity blends over black as the UI blends: in the target's own values.
        let (x, y) = (60, 50);
        let (u, v) = (
            (x as f32 + 0.5 - 48.0) / 32.0,
            (y as f32 + 0.5 - 44.0) / 16.0,
        );
        let shaded = twin::shade([u, v, 0.25], 0.5, linear, 1.0);
        let stored = if linear {
            [0, 1, 2].map(|i| twin::srgb_encode(shaded[i] * 0.5))
        } else {
            [0, 1, 2].map(|i| shaded[i] * 0.5)
        };
        near(
            pixel(&image, x, y),
            [byte(stored[0]), byte(stored[1]), byte(stored[2])],
            &format!("{format:?} half"),
        );
        // Outside the quads the clear colour stays.
        assert_eq!(pixel(&image, 2, 2), [0, 0, 0, 255]);
    }
    let counters = rig.runtime.lock().unwrap().counters();
    assert_eq!(counters.ui_targets, 2);
    assert_eq!(counters.ui_pending, 0);
}

#[test]
fn a_material_quad_is_clipped_and_drawn_in_list_order() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    let id = rig.material("flat", {
        let mut g = MaterialGraph::new(MaterialDomain::Ui);
        let green = g.add(NodeOp::Color {
            value: [0.0, 1.0, 0.0, 1.0],
        });
        g.connect_output(green, "out", "base_color");
        g
    });
    let format = Format::Rgba8Unorm;
    let mut ui = rig.ui(format);
    let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
    let blue = Color::rgba(0.0, 0.0, 1.0, 1.0);
    let mut list = DrawList::new();
    list.push(DrawCmd::Rect {
        rect: Rect::new(0.0, 0.0, W as f32, H as f32),
        color: red,
    });
    list.push(DrawCmd::PushClip(Rect::new(0.0, 0.0, 40.0, H as f32)));
    list.push(quad(id, Rect::new(10.0, 10.0, 60.0, 40.0), Color::WHITE));
    list.push(DrawCmd::PopClip);
    list.push(DrawCmd::Rect {
        rect: Rect::new(20.0, 20.0, 8.0, 8.0),
        color: blue,
    });
    let image = draw(&mut rig, &mut ui, &list, format);
    assert_eq!(pixel(&image, 15, 15), [0, 255, 0, 255], "the material");
    assert_eq!(pixel(&image, 50, 15), [255, 0, 0, 255], "clipped");
    assert_eq!(pixel(&image, 22, 22), [0, 0, 255, 255], "drawn after it");
    assert_eq!(pixel(&image, 5, 5), [255, 0, 0, 255], "under it");
    // Without materials the same list draws the quad's tint, white.
    let mut plain = UiRenderer::new(rig.r.device(), format).unwrap();
    let image = draw(&mut rig, &mut plain, &list, format);
    assert_eq!(pixel(&image, 15, 15), [255, 255, 255, 255], "tint");
}

#[test]
fn a_ui_material_that_fails_draws_nothing_and_is_counted() {
    let Some(mut rig) = Rig::new() else {
        return;
    };
    // The graph checks pass; the device refuses the module.
    rig.runtime
        .lock()
        .unwrap()
        .set_include(
            "broken",
            "fn broken(x: vec3<f32>) -> vec3<f32> { return no_such_value; }",
        )
        .unwrap();
    let mut g = MaterialGraph::new(MaterialDomain::Ui);
    let uv = g.add(NodeOp::VertexColor);
    let call = g.add(NodeOp::Custom {
        include: "broken".into(),
        function: "broken".into(),
        inputs: vec![("x".into(), ValueType::Vec3)],
        output: ValueType::Vec3,
    });
    g.connect(uv, "rgb", call, "x");
    g.connect_output(call, "out", "base_color");
    let broken = rig.material("broken", g);
    let format = Format::Rgba8Unorm;
    let mut ui = rig.ui(format);
    let mut list = DrawList::new();
    list.push(quad(broken, Rect::new(0.0, 0.0, 16.0, 16.0), Color::WHITE));
    let image = draw(&mut rig, &mut ui, &list, format);
    assert_eq!(pixel(&image, 4, 4), [0, 0, 0, 255]);
    let counters = rig.runtime.lock().unwrap().counters();
    assert_eq!((counters.ui_drawn, counters.ui_pending), (0, 1));
}

#[test]
fn the_ui_and_materials_share_the_ui_layouts() {
    let [globals, textures, depth] = euc_ui::layout_descs();
    assert_eq!(globals, euc_materials::ui_globals_layout_desc());
    assert_eq!(textures, euc_materials::ui_textures_layout_desc());
    assert_eq!(depth, euc_materials::ui_depth_layout_desc());
    assert_eq!(
        euc_ui::instance_layout(),
        euc_materials::ui_instance_layout()
    );
    assert_eq!(euc_ui::INSTANCE_BYTES, euc_materials::UI_INSTANCE_BYTES);
}
