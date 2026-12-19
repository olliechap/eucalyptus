//! The sample screens as a screen reader reads them, the audit, and template annotations
//! (UI-12). No OS: the tree is read headless, as tests, agents and CI do.

use std::path::Path;

use euc_ui::{
    a11y_audit, sample_hud, sample_menu, A11yAction, A11yActions, A11yIssueKind, A11yRequest,
    A11yRole, Button, Image, ImageId, Panel, ReactiveCx, ScreenLayer, TemplateProps, TextSource,
    UiAction, UiDriver, UiFrameInput, UiKey, UiRootDesc, UiTemplate, UiTree, WidgetFactory,
    SAMPLE_HEIGHT, SAMPLE_WIDTH,
};

fn font() -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf"),
    )
    .expect("engine font")
}

#[test]
fn sample_menu_passes_the_a11y_audit() {
    let driver = UiDriver::new(
        sample_menu(font(), SAMPLE_WIDTH, SAMPLE_HEIGHT).unwrap(),
        ReactiveCx::new(),
    );
    let tree = driver.tree.accessibility_tree();
    assert_eq!(a11y_audit(&tree), []);
    // Every focusable node has a name, a role and, where it applies, a value (the spec's
    // Definition of done).
    let focusable: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| n.actions.contains(A11yActions::FOCUS))
        .collect();
    assert_eq!(focusable.len(), 4);
    for n in &focusable {
        assert!(!n.label.is_empty(), "{n:?}");
        assert!(
            matches!(n.role, A11yRole::Button | A11yRole::CheckBox),
            "{n:?}"
        );
        if n.role == A11yRole::CheckBox {
            assert_eq!(n.checked, Some(true), "the subtitles toggle's state");
        }
    }
    let title = tree
        .nodes
        .iter()
        .find(|n| n.role == A11yRole::Text)
        .unwrap();
    assert_eq!(title.label, "Main menu");
    let screen = tree.node(tree.nodes[0].children[0]).unwrap();
    assert_eq!(screen.role, A11yRole::Screen);
    assert!(!screen.modal);
}

#[test]
fn sample_hud_tree_reads_without_an_os() {
    let mut ui = sample_hud(font(), SAMPLE_WIDTH, SAMPLE_HEIGHT).unwrap();
    let mut cx = ReactiveCx::new();
    ui.update(&mut cx, &UiFrameInput::default());
    let tree = ui.accessibility_tree();
    assert_eq!(a11y_audit(&tree), []);
    let roles: Vec<(A11yRole, &str)> = tree
        .nodes
        .iter()
        .map(|n| (n.role, n.label.as_str()))
        .collect();
    assert_eq!(
        roles,
        [
            (A11yRole::Window, ""),
            (A11yRole::Screen, ""),
            (A11yRole::Text, "Open"),
            (A11yRole::ProgressBar, "Stamina"),
            (A11yRole::Image, "Compass"),
            (A11yRole::Text, "Checkpoint reached"),
        ]
    );
    let meter = &tree.nodes[3];
    let range = meter.range.expect("the meter's range");
    assert!((range.value - 0.6).abs() < 1e-6);
    assert_eq!((range.min, range.max), (0.0, 1.0));
    assert!(meter.actions.is_empty(), "the HUD meter takes no requests");
    assert_eq!(tree.focus, tree.root, "the HUD never takes focus");
}

#[test]
fn audit_finds_an_unnamed_button() {
    let mut ui = UiTree::new(UiRootDesc::default());
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let icon_button = ui
        .insert(screen, Button::new(TextSource::Raw(String::new())))
        .unwrap();
    // An image left in the tree by a name override has one; an unnamed one is decoration.
    let picture = ui.insert(screen, Image::new(ImageId(0))).unwrap();
    let mut cx = ReactiveCx::new();
    ui.update(&mut cx, &UiFrameInput::default());
    let tree = ui.accessibility_tree();
    let issues = a11y_audit(&tree);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].node, ui.a11y_id(icon_button));
    assert_eq!(issues[0].kind, A11yIssueKind::MissingName);
    assert!(tree.node(ui.a11y_id(picture)).is_none());

    ui.set_a11y_label(icon_button, Some(TextSource::key("menu.close")));
    assert_eq!(a11y_audit(&ui.accessibility_tree()), []);

    // A control with no area cannot be pointed at.
    ui.set_style(icon_button, "display", "none");
    let other = ui.insert(screen, Panel).unwrap();
    let empty = ui
        .insert(other, Button::new(TextSource::Raw("Go".into())))
        .unwrap();
    ui.set_style(empty, "width", "0");
    ui.set_style(empty, "height", "0");
    for (property, value) in [
        ("padding", "0"),
        ("border-width", "0"),
        ("min-width", "0"),
        ("min-height", "0"),
    ] {
        ui.set_style(empty, property, value);
    }
    ui.update(&mut cx, &UiFrameInput::default());
    let issues = a11y_audit(&ui.accessibility_tree());
    assert!(
        issues
            .iter()
            .any(|i| i.node == ui.a11y_id(empty) && i.kind == A11yIssueKind::EmptyBounds),
        "{issues:?} {:?}",
        ui.layout_rect(empty)
    );
}

#[test]
fn template_a11y_label_and_hidden() {
    let template = UiTemplate::from_ron(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Button", id: Some("close"), a11y: Some((label: Some(Raw("Close"))))),
            (widget: "Panel", id: Some("flair"), a11y: Some((hidden: true)), children: [
                (widget: "Button", id: Some("inner"), props: {"label": Raw("Hidden")}),
            ]),
            (widget: "Button", id: Some("bad"), a11y: Some((label: Some(Float(1.0))))),
        ]))"#,
    );
    // A label that is not text is refused.
    let mut ui = UiTree::new(UiRootDesc::default());
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let err = template.unwrap().instantiate(
        &mut ui,
        screen,
        &WidgetFactory::standard(),
        &TemplateProps::default(),
    );
    assert!(err.is_err());

    let template = UiTemplate::from_ron(
        r#"UiTemplate(root: (widget: "Panel", children: [
            (widget: "Button", id: Some("close"), a11y: Some((label: Some(Raw("Close"))))),
            (widget: "Panel", id: Some("flair"), a11y: Some((hidden: true)), children: [
                (widget: "Button", id: Some("inner"), props: {"label": Raw("Hidden")}),
            ]),
        ]))"#,
    )
    .unwrap();
    // The field is optional and leaves the format alone.
    assert_eq!(template.version, euc_ui::TEMPLATE_VERSION);
    template
        .instantiate(
            &mut ui,
            screen,
            &WidgetFactory::standard(),
            &TemplateProps::default(),
        )
        .unwrap();
    let mut cx = ReactiveCx::new();
    ui.update(&mut cx, &UiFrameInput::default());
    let tree = ui.accessibility_tree();
    let close = ui.find("#close")[0];
    assert_eq!(tree.node(ui.a11y_id(close)).unwrap().label, "Close");
    assert!(ui.is_a11y_hidden(ui.find("#flair")[0]));
    let inner = ui.find("#inner")[0];
    assert!(tree.node(ui.a11y_id(inner)).is_none());
    assert!(tree.nodes.iter().all(|n| n.label != "Hidden"));
    // And it round-trips: the serialized node keeps it.
    let text = ron::to_string(&template).unwrap();
    assert!(text.contains("hidden:true"), "{text}");
}

#[test]
fn the_driver_replays_screen_reader_requests() {
    let mut keys = UiDriver::new(
        sample_menu(font(), SAMPLE_WIDTH, SAMPLE_HEIGHT).unwrap(),
        ReactiveCx::new(),
    );
    let mut reader = UiDriver::new(
        sample_menu(font(), SAMPLE_WIDTH, SAMPLE_HEIGHT).unwrap(),
        ReactiveCx::new(),
    );
    keys.press(UiKey::Down);
    keys.press(UiKey::Down);
    keys.press(UiKey::Down);
    let by_key = keys.press(UiKey::Accept);
    let subtitles = reader.tree.find("#subtitles")[0];
    let by_reader = reader.a11y(A11yRequest {
        target: reader.tree.a11y_id(subtitles),
        action: A11yAction::Activate,
    });
    assert_eq!(by_key.len(), 1);
    assert!(matches!(by_key[0].action, UiAction::Changed(_)));
    assert_eq!(by_key, by_reader);
}
