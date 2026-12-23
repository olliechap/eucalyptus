//! `UiTree::loc_audit` (UI-35) over the standard widgets, and the layout of a locale switch.
//! The strings are written for the tests.

use std::path::Path;

use euc_ui::{
    Button, Choice, LocAudit, LocAuditKind, LocKey, Panel, PseudoLoc, ReactiveCx, ScreenLayer,
    Slider, StringTable, Text, TextField, TextSource, UiFrameInput, UiNodeId, UiRootDesc, UiTree,
    Widget,
};

const LONG: &str = "A line of text much longer than the box it was drawn for";

fn table(locale: &str, lines: &[(&str, &str)]) -> StringTable {
    let mut t = StringTable::new(locale);
    for (id, text) in lines {
        t.insert(id, *text).unwrap();
    }
    t
}

/// A panel 200 pixels wide on a menu screen, with an `en` and a `fr` table.
fn screen(en: &[(&str, &str)], fr: &[(&str, &str)]) -> (UiTree, UiNodeId) {
    let mut ui = UiTree::new(UiRootDesc {
        width: 640.0,
        height: 480.0,
        scale: 1.0,
    });
    let font =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    ui.text_system().load_font(&font).unwrap();
    ui.add_style_sheet(
        "Panel { width: 200; } .short { height: 24; } Screen { align-items: start; }",
    )
    .unwrap();
    ui.strings_mut().add(table("en", en));
    ui.strings_mut().add(table("fr", fr));
    let (_, root) = ui.push_screen(ScreenLayer::Menu);
    let panel = ui.insert(root, Panel).unwrap();
    (ui, panel)
}

fn add(ui: &mut UiTree, parent: UiNodeId, id: &str, widget: impl Widget) -> UiNodeId {
    let node = ui.insert(parent, widget).unwrap();
    ui.set_id(node, id);
    node
}

fn frame(ui: &mut UiTree) {
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
}

/// `#id kind key` of each issue.
fn lines(ui: &UiTree, audit: &LocAudit) -> Vec<String> {
    audit
        .issues
        .iter()
        .map(|i| {
            format!(
                "{} {} {}",
                ui.node_id(i.node).unwrap_or("-"),
                i.kind.name(),
                i.key.as_deref().unwrap_or("-")
            )
        })
        .collect()
}

#[test]
fn audit_reports_keys_a_locale_lacks() {
    let en = [
        ("a", "Alpha"),
        ("b", "Beta"),
        ("c", "Gamma"),
        ("d", "Delta"),
    ];
    let (mut ui, panel) = screen(&en, &[("a", "Alpha")]);
    ui.set_style(panel, "width", "300");
    add(&mut ui, panel, "a", Text::new(TextSource::key("a")));
    add(&mut ui, panel, "b", Button::new(TextSource::key("b")));
    // The option not showing counts; so does a name only a screen reader reads.
    let options = vec![TextSource::key("a"), TextSource::key("c")];
    add(
        &mut ui,
        panel,
        "choice",
        Choice::new(TextSource::key("a"), options, 0),
    );
    let silent = add(&mut ui, panel, "silent", Panel);
    ui.set_a11y_label(silent, Some(TextSource::key("d")));
    add(
        &mut ui,
        panel,
        "nowhere",
        Text::new(TextSource::key("nowhere")),
    );
    let hidden = add(&mut ui, panel, "hidden", Text::new(TextSource::key("b")));
    ui.set_style(hidden, "display", "none");
    frame(&mut ui);

    let fr = ui.loc_audit(Some("fr")).unwrap();
    assert_eq!(fr.locale, "fr");
    assert_eq!(fr.keys, 5);
    let nowhere = format!("nowhere missing_key {:016x}", LocKey::from_id("nowhere").0);
    assert_eq!(
        lines(&ui, &fr),
        [
            "b missing_key b",
            "choice missing_key c",
            "silent missing_key d",
            nowhere.as_str(),
        ]
    );
    let en = ui.loc_audit(None).unwrap();
    assert_eq!(en.locale, "en");
    assert_eq!(lines(&ui, &en), [nowhere]);
}

#[test]
fn audit_reports_text_bigger_than_its_box() {
    let en = [("label", "Volume"), ("note", "Note"), ("grows", "Note")];
    let fr = [("label", LONG), ("note", LONG), ("grows", LONG)];
    let (mut ui, panel) = screen(&en, &fr);
    add(
        &mut ui,
        panel,
        "button",
        Button::new(TextSource::key("label")),
    );
    // A slider's label may fit the row and still run into the track.
    add(
        &mut ui,
        panel,
        "slider",
        Slider::new(TextSource::Raw("Master level".into()), 0.5, 0.0, 1.0, 0.1),
    );
    let note = add(&mut ui, panel, "note", Text::new(TextSource::key("note")));
    ui.add_class(note, "short");
    // Wrapped text in a box that grows with it fits.
    add(&mut ui, panel, "grows", Text::new(TextSource::key("grows")));
    // A text field scrolls what the player types.
    add(&mut ui, panel, "field", TextField::new(LONG));
    frame(&mut ui);

    let en = ui.loc_audit(Some("en")).unwrap();
    assert_eq!(lines(&ui, &en), ["slider overflow -"]);
    let fr = ui.loc_audit(Some("fr")).unwrap();
    assert_eq!(
        lines(&ui, &fr),
        [
            "button overflow label",
            "slider overflow -",
            "note overflow note"
        ]
    );
    for issue in &fr.issues {
        let LocAuditKind::Overflow { need, room } = &issue.kind else {
            panic!("{issue:?}");
        };
        assert!(need.w > room.w || need.h > room.h, "{issue:?}");
    }
    // The pseudo-locale finds a label with no room to grow before any translation exists.
    ui.strings_mut()
        .add(table("de", &[("label", "Music volume")]));
    ui.strings_mut().set_locale("de").unwrap();
    frame(&mut ui);
    let has_button = |ui: &mut UiTree| {
        let audit = ui.loc_audit(None).unwrap();
        lines(ui, &audit).contains(&"button overflow label".to_string())
    };
    assert!(!has_button(&mut ui));
    ui.strings_mut().set_pseudo(PseudoLoc::Expanded);
    assert!(has_button(&mut ui));
}

#[test]
fn audit_reports_characters_no_font_has() {
    let (mut ui, panel) = screen(&[("a", "Play")], &[("a", "\u{958b}\u{59cb} \u{958b} ok")]);
    add(&mut ui, panel, "a", Text::new(TextSource::key("a")));
    add(
        &mut ui,
        panel,
        "name",
        Text::new(TextSource::Raw("Ana \u{958b}".into())),
    );
    frame(&mut ui);
    let fr = ui.loc_audit(Some("fr")).unwrap();
    assert_eq!(
        lines(&ui, &fr),
        ["a missing_glyphs a", "name missing_glyphs -"]
    );
    assert_eq!(
        fr.issues[0].kind,
        LocAuditKind::MissingGlyphs(vec!['\u{958b}', '\u{59cb}'])
    );
    let en = ui.loc_audit(Some("en")).unwrap();
    assert_eq!(lines(&ui, &en), ["name missing_glyphs -"]);
}

#[test]
fn audit_leaves_the_tree_as_it_was() {
    let (mut ui, panel) = screen(
        &[("a", "Play"), ("b", "Quit")],
        &[("a", "Encore une phrase bien plus longue \u{958b}")],
    );
    let a = add(&mut ui, panel, "a", Text::new(TextSource::key("a")));
    let b = add(&mut ui, panel, "b", Button::new(TextSource::key("b")));
    frame(&mut ui);
    ui.strings().take_missing();
    ui.text_system().take_missing();
    let state = |ui: &UiTree| {
        (
            ui.draw_list().clone(),
            ui.layout_rect(a),
            ui.layout_rect(b),
            ui.strings().locale().to_string(),
            ui.strings().revision(),
            ui.text().shaped_count(),
            ui.text().atlas().revision(),
        )
    };
    let before = state(&ui);
    let audit = ui.loc_audit(Some("fr")).unwrap();
    assert_eq!(audit.issues.len(), 2, "{audit:?}");
    assert!(state(&ui) == before);
    assert!(ui.strings().take_missing().is_empty());
    assert!(ui.text_system().take_missing().is_empty());
    frame(&mut ui);
    assert!(state(&ui) == before);
    assert!(ui.loc_audit(Some("ja")).is_err());
    assert!(state(&ui) == before);
    // What the game draws after the audit is reported as if there had been none.
    ui.strings_mut().set_locale("fr").unwrap();
    frame(&mut ui);
    assert_eq!(ui.strings().take_missing(), [LocKey::from_id("b")]);
    assert_eq!(ui.text_system().take_missing(), ['\u{958b}']);
}

#[test]
fn a_locale_switch_measures_text_again() {
    let (mut ui, panel) = screen(&[("a", "Play")], &[("a", LONG)]);
    let a = add(&mut ui, panel, "a", Text::new(TextSource::key("a")));
    frame(&mut ui);
    let en = ui.layout_rect(a).unwrap();
    ui.strings_mut().set_locale("fr").unwrap();
    frame(&mut ui);
    let fr = ui.layout_rect(a).unwrap();
    assert!(fr.h >= en.h * 2.0, "{en:?} {fr:?}");
    ui.strings_mut().set_locale("en").unwrap();
    frame(&mut ui);
    assert_eq!(ui.layout_rect(a), Some(en));
}

#[test]
fn a_scale_change_measures_text_again() {
    let (mut ui, _) = screen(&[("a", "Play")], &[]);
    // Straight on the screen, whose size in pixels stays, so only the text's own size changes.
    let (_, root) = ui.push_screen(ScreenLayer::Menu);
    let a = add(&mut ui, root, "a", Text::new(TextSource::key("a")));
    frame(&mut ui);
    let small = ui.layout_rect(a).unwrap();
    ui.set_viewport(640.0, 480.0, 2.0);
    frame(&mut ui);
    let big = ui.layout_rect(a).unwrap();
    assert!(big.h >= small.h * 1.8, "{small:?} {big:?}");
    ui.set_viewport(640.0, 480.0, 1.0);
    frame(&mut ui);
    assert_eq!(ui.layout_rect(a), Some(small));
}
