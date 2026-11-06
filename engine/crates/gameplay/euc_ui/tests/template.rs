//! `.mui` templates and ECS bindings (UI-07).

use euc_ecs::{Component, Resource, World, WorldDesc};
use euc_reflect::Reflect;
use euc_ui::{
    Meter, PropValue, ReactiveCx, ScreenLayer, TemplateProps, Text, TextSource, Toggle, UiError,
    UiFrameInput, UiRootDesc, UiTemplate, UiTree, WidgetFactory,
};

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Health {
    current: f32,
    max: f32,
}
impl Component for Health {}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Weapon {
    name: String,
    ammo: i32,
}
impl Component for Weapon {}

#[derive(Clone, Debug, PartialEq, Reflect)]
struct Match {
    paused: bool,
}
impl Resource for Match {}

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
            (widget: "Text", id: Some("weapon"),
             bind: [(prop: "text", source: Component(entity: "pawn", path: "Weapon.name"))]),
            (widget: "Meter", id: Some("health"), props: {"threshold": Float(0.25)},
             bind: [(prop: "value", source: Component(entity: "pawn", path: "Health.current"),
                     over: Some("Health.max"))]),
            (widget: "Toggle", id: Some("paused"), props: {"label": Prop("pause_label")},
             bind: [(prop: "value", source: Resource(path: "Match.paused"))]),
        ],
    ),
)
"##;

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    world.register_reflect::<Health>();
    world.register_reflect::<Weapon>();
    world.register_reflect_resource::<Match>();
    world
}

fn tree() -> UiTree {
    UiTree::new(UiRootDesc {
        width: 320.0,
        height: 180.0,
        scale: 1.0,
    })
}

fn text_of(ui: &UiTree, selector: &str) -> TextSource {
    let node = ui.find(selector)[0];
    ui.widget_as::<Text>(node).unwrap().text.clone()
}

fn raw(text: &str) -> TextSource {
    TextSource::Raw(text.to_string())
}

#[test]
fn template_round_trip() {
    let template = UiTemplate::from_ron(HUD).unwrap();
    assert_eq!(template.root.children.len(), 5);
    assert_eq!(template.entities(), ["pawn"]);
    let text = template.to_ron();
    assert_eq!(UiTemplate::from_ron(&text).unwrap(), template);
    // A minimal document needs only a widget type.
    let small = UiTemplate::from_ron(r#"UiTemplate(root: (widget: "Panel"))"#).unwrap();
    assert_eq!(small.version, 1);
    assert!(small.to_ron().contains("Panel"));
}

#[test]
fn template_rejects_bad_documents_without_panicking() {
    let bad = [
        "",
        "UiTemplate(",
        r#"UiTemplate(version: 2, root: (widget: "Panel"))"#,
        r#"UiTemplate(root: (widget: ""))"#,
        r#"UiTemplate(root: (widget: "Text", bind: [(prop: "text", source: Resource(path: ""))]))"#,
        r#"UiTemplate(root: (widget: "Text", bind: [(prop: "text", source: Resource(path: "A..b"))]))"#,
        r#"UiTemplate(root: (widget: "Text", bind: [(prop: "text", source: Component(entity: "", path: "A.b"))]))"#,
        r#"UiTemplate(root: (widget: "Meter", bind: [(prop: "value", source: Resource(path: "A.b"), over: Some("B.c"))]))"#,
    ];
    for text in bad {
        assert!(
            matches!(UiTemplate::from_ron(text), Err(UiError::Template(_))),
            "{text}"
        );
    }
    // Too deep.
    let mut deep = String::from(r#"(widget: "Panel")"#);
    for _ in 0..40 {
        deep = format!(r#"(widget: "Panel", children: [{deep}])"#);
    }
    assert!(UiTemplate::from_ron(&format!("UiTemplate(root: {deep})")).is_err());

    // Random and truncated documents are errors, never panics.
    let mut seed = 0x2545_f491_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..500 {
        let len = (next() % 64) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| (next() % 128) as u8).collect();
        let _ = UiTemplate::from_ron(&String::from_utf8_lossy(&bytes));
    }
    for cut in 0..HUD.len() {
        if HUD.is_char_boundary(cut) {
            let _ = UiTemplate::from_ron(&HUD[..cut]);
        }
    }
    let mut flipped = HUD.as_bytes().to_vec();
    for i in 0..flipped.len() {
        let keep = flipped[i];
        flipped[i] = b"(){}[],:\"x0"[(next() % 11) as usize];
        let _ = UiTemplate::from_ron(&String::from_utf8_lossy(&flipped));
        flipped[i] = keep;
    }
}

#[test]
fn template_bindings_are_typed_against_reflection() {
    let world = world();
    UiTemplate::from_ron(HUD).unwrap().check(&world).unwrap();
    let wrong = |path: &str, kind: &str| {
        let text = format!(
            r#"UiTemplate(root: (widget: "Text", bind: [(prop: "text", source: Component(entity: "e", path: "{path}"), kind: Some({kind}))]))"#
        );
        UiTemplate::from_ron(&text).unwrap().check(&world)
    };
    assert!(matches!(
        wrong("Armour.value", "Float"),
        Err(UiError::Template(_))
    ));
    assert!(matches!(
        wrong("Health.shield", "Float"),
        Err(UiError::Template(_))
    ));
    assert!(matches!(
        wrong("Weapon.name", "Float"),
        Err(UiError::BindingType { .. })
    ));
    assert!(matches!(
        wrong("Health.current", "Bool"),
        Err(UiError::BindingType { .. })
    ));
    wrong("Weapon.ammo", "Text").unwrap();
}

#[test]
fn instantiate_builds_the_tree_and_reports_missing_names() {
    let template = UiTemplate::from_ron(HUD).unwrap();
    let factory = WidgetFactory::standard();
    let mut world = world();
    let pawn = world.spawn();
    let mut ui = tree();
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);

    // Without the entity or the prop it fails and leaves nothing behind.
    let err = template
        .instantiate(&mut ui, screen, &factory, &TemplateProps::default())
        .unwrap_err();
    assert!(matches!(err, UiError::Template(_)), "{err}");
    let only_entity = TemplateProps::default().entity("pawn", pawn);
    assert!(template
        .instantiate(&mut ui, screen, &factory, &only_entity)
        .is_err());
    assert!(ui.children(screen).is_empty());

    let props = only_entity.value("pause_label", PropValue::Text(raw("Paused")));
    let (root, bindings) = template
        .instantiate(&mut ui, screen, &factory, &props)
        .unwrap();
    assert_eq!(ui.find("#hud"), [root]);
    assert_eq!(ui.find(".corner"), [root]);
    assert_eq!(ui.children(root).len(), 5);
    assert_eq!(bindings.len(), 4);
    assert_eq!(text_of(&ui, "#title"), TextSource::key("hud.title"));
    let meter = ui.find("#health")[0];
    assert_eq!(ui.widget_as::<Meter>(meter).unwrap().threshold, 0.25);
    let toggle = ui.find("#paused")[0];
    assert_eq!(ui.widget_as::<Toggle>(toggle).unwrap().label, raw("Paused"));

    // An unknown widget type is an error.
    let odd = UiTemplate::from_ron(
        r#"UiTemplate(root: (widget: "Panel", children: [(widget: "Gizmo")]))"#,
    )
    .unwrap();
    assert!(odd.instantiate(&mut ui, screen, &factory, &props).is_err());
    assert_eq!(ui.children(screen), [root]);
}

#[test]
fn binding_updates_on_component_change() {
    let template = UiTemplate::from_ron(HUD).unwrap();
    let mut world = world();
    template.check(&world).unwrap();
    let pawn = world.spawn();
    world
        .insert(
            pawn,
            Health {
                current: 50.0,
                max: 100.0,
            },
        )
        .unwrap();
    world
        .insert(
            pawn,
            Weapon {
                name: "Rifle".into(),
                ammo: 30,
            },
        )
        .unwrap();
    world.insert_resource(Match { paused: false });

    let mut ui = tree();
    let mut cx = ReactiveCx::new();
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    let props = TemplateProps::default()
        .entity("pawn", pawn)
        .value("pause_label", PropValue::Text(raw("Paused")));
    let (_, mut bindings) = template
        .instantiate(&mut ui, screen, &WidgetFactory::standard(), &props)
        .unwrap();
    let frame = |ui: &mut UiTree, cx: &mut ReactiveCx| {
        ui.update(cx, &UiFrameInput::default());
    };

    // The first extract reads every row.
    let stats = bindings.extract(&world, &mut ui, &mut cx);
    assert_eq!((stats.read, stats.written, stats.skipped), (4, 4, 0));
    frame(&mut ui, &mut cx);
    assert_eq!(text_of(&ui, "#ammo"), raw("30"));
    assert_eq!(text_of(&ui, "#weapon"), raw("Rifle"));
    let meter = ui.find("#health")[0];
    assert_eq!(ui.widget_as::<Meter>(meter).unwrap().value, 0.5);
    let toggle = ui.find("#paused")[0];
    assert!(!ui.widget_as::<Toggle>(toggle).unwrap().on);

    // Writes stamped at the tick of an extract are read again by the next one, since they may
    // have come after it; after that a tick with no writes reads only the resource row.
    world.run_schedule();
    let stats = bindings.extract(&world, &mut ui, &mut cx);
    assert_eq!((stats.read, stats.written, stats.skipped), (4, 0, 0));
    world.run_schedule();
    let stats = bindings.extract(&world, &mut ui, &mut cx);
    assert_eq!((stats.read, stats.written, stats.skipped), (1, 0, 3));

    // Firing a shot changes one component: its two rows are read, one value changed.
    world.run_schedule();
    world.get_mut::<Weapon>(pawn).unwrap().ammo = 29;
    let before = ui.stats().bindings_run;
    let stats = bindings.extract(&world, &mut ui, &mut cx);
    assert_eq!((stats.read, stats.written, stats.skipped), (3, 1, 1));
    frame(&mut ui, &mut cx);
    assert_eq!(text_of(&ui, "#ammo"), raw("29"));
    assert_eq!(text_of(&ui, "#weapon"), raw("Rifle"));
    assert_eq!(ui.stats().bindings_run - before, 1);

    // Damage through reflection, and a paused match.
    world.run_schedule();
    world
        .set_value(
            pawn,
            "Health",
            &Health {
                current: 20.0,
                max: 100.0,
            }
            .to_value(),
        )
        .unwrap();
    world.resource_mut::<Match>().unwrap().paused = true;
    let stats = bindings.extract(&world, &mut ui, &mut cx);
    assert_eq!(stats.written, 2);
    frame(&mut ui, &mut cx);
    assert!((ui.widget_as::<Meter>(meter).unwrap().value - 0.2).abs() < 1e-6);
    assert!(ui.widget_as::<Toggle>(toggle).unwrap().on);

    // Pointing the bindings at another pawn reads it on the next extract.
    let other = world.spawn();
    world
        .insert(
            other,
            Weapon {
                name: "Pistol".into(),
                ammo: 12,
            },
        )
        .unwrap();
    bindings.set_entity("pawn", other);
    bindings.extract(&world, &mut ui, &mut cx);
    frame(&mut ui, &mut cx);
    assert_eq!(text_of(&ui, "#ammo"), raw("12"));
    assert_eq!(text_of(&ui, "#weapon"), raw("Pistol"));
    // The new pawn has no health: the meter keeps its last value.
    assert!((ui.widget_as::<Meter>(meter).unwrap().value - 0.2).abs() < 1e-6);
    let ammo = ui.find("#ammo")[0];
    let signal = bindings.signal(ammo, "text").unwrap();
    assert_eq!(signal.get_untracked(&cx), PropValue::Text(raw("12")));
}

mod a {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    pub struct Shield {
        pub value: f32,
    }
    impl euc_ecs::Component for Shield {}
}

mod b {
    #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
    pub struct Shield {
        pub value: f32,
    }
    impl euc_ecs::Component for Shield {}
}

fn shield_template(path: &str) -> UiTemplate {
    UiTemplate::from_ron(&format!(
        r#"UiTemplate(root: (widget: "Text", id: Some("shield"), bind: [(prop: "text", source: Component(entity: "pawn", path: "{path}"), kind: Some(Text))]))"#
    ))
    .unwrap()
}

/// ECS-22: a binding names its type by path or by a unique short name; an ambiguous short name
/// is refused when the template is checked, naming both paths.
#[test]
fn bindings_name_types_by_path() {
    let mut world = world();
    world.register_reflect::<a::Shield>();
    world.register_reflect::<b::Shield>();
    let pawn = world.spawn();
    world.insert(pawn, a::Shield { value: 3.0 }).unwrap();
    world.insert(pawn, b::Shield { value: 4.0 }).unwrap();

    // The path grammar: segments, a raw segment, and the field path after the type.
    for good in [
        "template::a::Shield.value",
        "r#mod::x::T.f",
        "Health.current",
    ] {
        shield_template(good);
    }
    for bad in [
        "::Shield.value",
        "a::::Shield.value",
        "a::Shi-eld.value",
        "r#.value",
    ] {
        let text = format!(
            r#"UiTemplate(root: (widget: "Text", bind: [(prop: "text", source: Component(entity: "pawn", path: "{bad}"))]))"#
        );
        assert!(
            matches!(UiTemplate::from_ron(&text), Err(UiError::Template(_))),
            "{bad}"
        );
    }

    let refused = shield_template("Shield.value").check(&world).unwrap_err();
    let message = refused.to_string();
    assert!(
        message.contains("template::a::Shield, template::b::Shield"),
        "{message}"
    );

    let template = shield_template("template::b::Shield.value");
    template.check(&world).unwrap();
    let mut ui = tree();
    let mut cx = ReactiveCx::new();
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    let props = TemplateProps::default().entity("pawn", pawn);
    let (_, mut bindings) = template
        .instantiate(&mut ui, screen, &WidgetFactory::standard(), &props)
        .unwrap();
    let stats = bindings.extract(&world, &mut ui, &mut cx);
    assert_eq!(stats.written, 1);
    ui.update(&mut cx, &UiFrameInput::default());
    assert_eq!(text_of(&ui, "#shield"), raw("4"));
}

/// ECS-22 (U1, U2): a row's cached path follows the world. A short name that becomes ambiguous
/// reads nothing and counts as unresolved, as `check` refuses it; another world resolves again.
#[test]
fn cached_paths_follow_new_registrations() {
    let template = shield_template("Shield.value");
    let mut world = world();
    world.register_reflect::<a::Shield>();
    let pawn = world.spawn();
    world.insert(pawn, a::Shield { value: 3.0 }).unwrap();
    world.insert(pawn, b::Shield { value: 4.0 }).unwrap();
    template.check(&world).unwrap();

    let mut ui = tree();
    let mut cx = ReactiveCx::new();
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    let props = TemplateProps::default().entity("pawn", pawn);
    let (_, mut bindings) = template
        .instantiate(&mut ui, screen, &WidgetFactory::standard(), &props)
        .unwrap();
    let stats = bindings.extract(&world, &mut ui, &mut cx);
    assert_eq!((stats.read, stats.unresolved), (1, 0));
    ui.update(&mut cx, &UiFrameInput::default());
    assert_eq!(text_of(&ui, "#shield"), raw("3"));

    // A second `Shield` makes the short name ambiguous: the runtime and `check` agree.
    world.register_reflect::<b::Shield>();
    assert!(template.check(&world).is_err());
    let stats = bindings.extract(&world, &mut ui, &mut cx);
    assert_eq!((stats.read, stats.unresolved), (0, 1));

    // A world that has only `b::Shield` resolves the same bindings to it.
    let mut other = World::new(WorldDesc::default());
    other.register_reflect::<b::Shield>();
    let moved = other.spawn();
    other.insert(moved, b::Shield { value: 9.0 }).unwrap();
    bindings.set_entity("pawn", moved);
    let stats = bindings.extract(&other, &mut ui, &mut cx);
    assert_eq!((stats.read, stats.unresolved, stats.written), (1, 0, 1));
    ui.update(&mut cx, &UiFrameInput::default());
    assert_eq!(text_of(&ui, "#shield"), raw("9"));

    // An unknown name is counted every extract.
    let unknown = shield_template("Armour.value");
    let (_, mut rows) = unknown
        .instantiate(&mut ui, screen, &WidgetFactory::standard(), &props)
        .unwrap();
    assert_eq!(rows.extract(&world, &mut ui, &mut cx).unresolved, 1);
    assert_eq!(rows.extract(&world, &mut ui, &mut cx).unresolved, 1);
}
