//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_ecs::{Component, World, WorldDesc};
use euc_memory::CountingAllocator;
use euc_reflect::Reflect;
use euc_ui::{
    PropValue, ReactiveCx, ScreenLayer, TemplateProps, TextSource, UiRootDesc, UiTemplate, UiTree,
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

/// Parts, slots, lists and conditions (UI-44).
const BAG: &str = r##"
UiTemplate(
    parts: {
        "Slot": (
            props: {"item": None, "tint": Some(Color("#ffffff"))},
            root: (widget: "Panel", classes: ["slot"], children: [
                (slot: Some("top"), children: [(widget: "Text", props: {"text": Raw("-")})]),
                (widget: "Text", bind: [(prop: "text", source: Prop(name: "item", path: "name"))],
                 when: Some((source: Prop(name: "item", path: "count"), test: Above(1.0)))),
                (widget: "Text", each: Some((source: Prop(name: "item", path: "tags"), item: "tag", max: 4)),
                 bind: [(prop: "text", source: Item(name: "tag"))]),
                (slot: Some("children")),
            ]),
        ),
    },
    root: (widget: "Panel", children: [
        (part: Some("Slot"),
         each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
         when: Some((source: Item(name: "it", path: "name"), test: Not(Raw("hidden")))),
         bind: [(prop: "item", source: Item(name: "it"))],
         children: [
            (widget: "Text", fill: Some("top"), bind: [(prop: "text", source: Index(name: "it"), kind: Some(Text))]),
            (widget: "Button", props: {"label": Prop("pause_label")}),
         ]),
        (widget: "Text", props: {"text": Key("bag.empty")},
         when: Some((source: Component(entity: "pawn", path: "Bag.items"), test: No))),
    ]),
)
"##;

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Thing {
    id: i32,
    name: String,
    count: i32,
    tags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Bag {
    items: Vec<Thing>,
}
impl Component for Bag {}

fn template_text(bytes: &[u8]) -> Result<UiTemplate, euc_ui::UiError> {
    UiTemplate::from_ron(&String::from_utf8_lossy(bytes))
}

#[test]
fn fuzz_decoders() {
    let seeds: Vec<Vec<u8>> = vec![
        br#"UiTemplate(root: (widget: "Panel"))"#.to_vec(),
        HUD.as_bytes().to_vec(),
        BAG.as_bytes().to_vec(),
    ];
    for seed in &seeds {
        assert!(template_text(seed).is_ok());
    }
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Bag>();
    let pawn = world.spawn();
    let items = (0..6)
        .map(|id| Thing {
            id,
            name: format!("thing{id}"),
            count: id,
            tags: vec!["a".into(); id as usize],
        })
        .collect();
    world.insert(pawn, Bag { items }).unwrap();
    let factory = WidgetFactory::standard();
    Fuzzer::new(Some(PROBE))
        .target(Target::new("ui_template", seeds, move |bytes| {
            round_trip(bytes, template_text, |t| t.to_ron().into_bytes());
            // A loaded template is built into a tree next.
            if let Ok(template) = template_text(bytes) {
                let _ = template.entities();
                let _ = template.check(&world);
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
                let built = template.instantiate(&mut ui, screen, &factory, &props);
                // Its lists and conditions build more as it reads the world.
                if let Ok((_, mut bindings)) = built {
                    let mut cx = ReactiveCx::new();
                    bindings.extract(&world, &mut ui, &mut cx);
                    bindings.extract(&world, &mut ui, &mut cx);
                }
            }
        }))
        .run_or_panic();
}
