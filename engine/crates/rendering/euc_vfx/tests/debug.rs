//! GPU tests of `vfx.debug_view` on whatever adapter is present (lavapipe here). Each test
//! returns early when there is no adapter.

use euc_math::{DVec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;
use euc_vfx::{
    budget_rows, SpawnVfx, Vfx, VfxDebugView, VfxFeature, VfxSeed, VfxSystem, VfxSystemId,
    DEBUG_VIEW,
};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn setup(settings: &[(&str, SettingValue)]) -> Option<(Renderer, Vfx)> {
    let device = Device::headless().ok()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = VfxFeature::new();
    let vfx = feature.vfx();
    r.add_feature(Box::new(feature)).expect("feature");
    r.apply_settings(&|key| {
        if key == "vfx.heap_mb" {
            return Some(SettingValue::Int(8));
        }
        settings
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    });
    Some((r, vfx))
}

fn load(vfx: &Vfx) -> VfxSystemId {
    let text = "(version: 1, name: \"dots\", category: Ambient, bounds_m: 1.5, emitters: [(name: \
                \"e\", max_particles: 1024, modules: [SpawnBurst(at_s: 0.0, count: 400), \
                Lifetime(min_s: 10.0, max_s: 10.0), ShapeSphere(radius_m: 0.25), \
                InitSize(min_m: 0.15, max_m: 0.15), ColorOverLife(keys: [(0.0, (4.0, 0.0, 0.0, \
                1.0))]), Sprite(blend: Alpha, soft_m: 0.0)])])";
    vfx.load(&VfxSystem::from_ron(text).expect("asset"))
        .expect("load")
}

/// Renders a frame with the effect right of centre and returns the view's RGBA8.
fn render(r: &mut Renderer, step: u32) -> Vec<u8> {
    let view = View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE)
        .looking_at(WorldPos::ORIGIN);
    r.render(&FrameInput {
        views: &[view],
        time: step as f32 / 60.0,
    })
    .expect("frame");
    r.capture(ViewId(0)).unwrap().to_rgba8().unwrap()
}

fn px(image: &[u8], x: u32, y: u32) -> [i32; 3] {
    let i = ((y * SIZE + x) * 4) as usize;
    [image[i] as i32, image[i + 1] as i32, image[i + 2] as i32]
}

fn count(image: &[u8], test: impl Fn([i32; 3]) -> bool) -> usize {
    (0..SIZE * SIZE)
        .filter(|i| test(px(image, i % SIZE, i / SIZE)))
        .count()
}

#[test]
fn overdraw_draws_heat_where_sprites_stack() {
    let Some((mut r, vfx)) = setup(&[]) else {
        return;
    };
    let system = load(&vfx);
    vfx.spawn(SpawnVfx::new(system, at(1.0, 0.0, 0.0), VfxSeed(3)))
        .unwrap();
    let off = render(&mut r, 1);
    let [red, green, _] = px(&off, 46, 32);
    assert!(
        red > green + 60,
        "the effect draws red: {:?}",
        px(&off, 46, 32)
    );
    vfx.set_debug_view(VfxDebugView::Overdraw);
    let heat = render(&mut r, 2);
    let [hr, hg, hb] = px(&heat, 46, 32);
    // Heat adds every channel, warmest in red, over what was there.
    let back = px(&heat, 18, 32);
    assert!(
        hg > back[1] + 10 && hr > hg && hg > hb,
        "heat {:?} over {back:?}",
        [hr, hg, hb]
    );
    // Where no sprite is, the image is unchanged.
    assert_eq!(px(&heat, 18, 32), px(&off, 18, 32));
    assert!(r.device().take_validation_errors().is_empty());
}

#[test]
fn emitter_bounds_draw_the_emitter_box_and_the_authored_bounds() {
    let Some((mut r, vfx)) = setup(&[(DEBUG_VIEW, SettingValue::Text("emitter_bounds".into()))])
    else {
        return;
    };
    assert_eq!(vfx.debug_view(), VfxDebugView::EmitterBounds);
    let system = load(&vfx);
    vfx.spawn(SpawnVfx::new(system, WorldPos::ORIGIN, VfxSeed(3)))
        .unwrap();
    let bounds = vfx.emitter_bounds();
    assert_eq!(bounds.len(), 1);
    // A 0.25 m ball of still 0.15 m sprites: 0.325 m each way.
    let extent = bounds[0].max.relative_to(bounds[0].origin);
    assert!((extent.x - 0.325).abs() < 1e-4, "{extent:?}");
    let image = render(&mut r, 1);
    let cyan = |[r, g, b]: [i32; 3]| g > 150 && b > 150 && r < 100;
    let yellow = |[r, g, b]: [i32; 3]| r > 150 && g > 120 && b < 80;
    assert!(count(&image, cyan) > 10, "the emitter's box is drawn");
    assert!(count(&image, yellow) > 10, "the authored bounds are drawn");
    vfx.set_debug_view(VfxDebugView::Off);
    let off = render(&mut r, 2);
    assert_eq!(count(&off, cyan), 0);
    assert_eq!(count(&off, yellow), 0);
    assert!(r.device().take_validation_errors().is_empty());
}

#[test]
fn the_budget_panel_fills_a_bar_per_category() {
    let budget = ("vfx.budget.ambient.particles", SettingValue::Int(1024));
    let Some((mut r, vfx)) = setup(&[budget]) else {
        return;
    };
    let system = load(&vfx);
    vfx.spawn(SpawnVfx::new(system, at(1.0, 0.0, 0.0), VfxSeed(3)))
        .unwrap();
    vfx.set_debug_view(VfxDebugView::Budgets);
    let image = render(&mut r, 1);
    let rows = budget_rows(&vfx.stats(), &vfx.budgets());
    let ambient = rows.iter().position(|row| row.name == "ambient").unwrap();
    assert_eq!(rows[ambient].fraction(), 1.0, "{rows:?}");
    // A full bar is red; the heap bar's empty part is the panel's dark background.
    let y = |row: usize| {
        let ndc = 0.95 - row as f32 * 0.09 - 0.03;
        ((1.0 - ndc) * 0.5 * SIZE as f32) as u32
    };
    let [red, green, blue] = px(&image, 4, y(ambient));
    assert!(
        red > green + 100 && red > blue + 100,
        "{:?}",
        [red, green, blue]
    );
    let empty = px(&image, 18, y(0));
    assert!(
        rows[0].fraction() < 0.5 && empty.iter().all(|c| *c < 60),
        "{empty:?}"
    );
    assert!(r.device().take_validation_errors().is_empty());
}
