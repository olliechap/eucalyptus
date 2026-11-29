//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_ecs::{World, WorldDesc};
use euc_memory::CountingAllocator;
use euc_ui::{
    PropValue, ScreenLayer, TemplateProps, TextSource, UiRootDesc, UiTemplate, UiTree,
    WidgetFactory,
};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

const HUD: &str = r##"
UiTemplate(
    root: (
        widget: "Panel",
        id: Some("hud"),
        classes: ["hud", "corner"],
        children: [
            (widget: "Text", id: Some("title"), props: {"text": Key("hud.title")}),
            (widget: "Text", id: Some("ammo"),
             bind: [(prop: "text", source: Component(entity: "pawn", path: "Weapon.ammo"), kind: Some(Text))]),
            (widget: "Meter", id: Some("health"), props: {"threshold": Float(0.25)},
             bind: [(prop: "value", source: Component(entity: "pawn", path: "game::Health.current"),
                     over: Some("game::Health.max"))]),
            (widget: "Toggle", id: Some("paused"), props: {"label": Prop("pause_label")},
             bind: [(prop: "value", source: Resource(path: "Match.paused"))]),
            (widget: "List", children: [(widget: "Button", props: {"text": Key("menu.play")})]),
        ],
    ),
)
"##;

fn template_text(bytes: &[u8]) -> Result<UiTemplate, euc_ui::UiError> {
    UiTemplate::from_ron(&String::from_utf8_lossy(bytes))
}

#[test]
fn fuzz_decoders() {
    let seeds: Vec<Vec<u8>> = vec![
        br#"UiTemplate(root: (widget: "Panel"))"#.to_vec(),
        HUD.as_bytes().to_vec(),
    ];
    for seed in &seeds {
        assert!(template_text(seed).is_ok());
    }
    let mut world = World::new(WorldDesc::default());
    let pawn = world.spawn();
    let factory = WidgetFactory::standard();
    Fuzzer::new(Some(PROBE))
        .target(Target::new("ui_template", seeds, move |bytes| {
            round_trip(bytes, template_text, |t| t.to_ron().into_bytes());
            // A loaded template is built into a tree next.
            if let Ok(template) = template_text(bytes) {
                let _ = template.entities();
                let mut ui = UiTree::new(UiRootDesc {
                    width: 320.0,
                    height: 180.0,
                    scale: 1.0,
                });
                let (_, screen) = ui.push_screen(ScreenLayer::Hud);
                let props = TemplateProps::default().entity("pawn", pawn).value(
                    "pause_label",
                    PropValue::Text(TextSource::Raw("Pause".into())),
                );
                let _ = template.instantiate(&mut ui, screen, &factory, &props);
            }
        }))
        .run_or_panic();
}
