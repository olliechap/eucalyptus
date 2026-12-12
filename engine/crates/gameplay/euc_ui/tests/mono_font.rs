//! UI-21: the built-in monospace font (`mono-font` feature) is the file in `engine/content/fonts`
//! with its licence, `font-family: monospace` and the theme's `.mono` pick it, and it lays out
//! with equal advances.

use std::path::Path;

use euc_ui::{
    add_mono_font, Panel, ReactiveCx, ScreenLayer, Text, TextAlign, TextSource, UiFrameInput,
    UiRootDesc, UiTree, MONO_FAMILY, MONO_FONT, MONO_FONT_FILE, MONO_FONT_LICENCE,
};

fn fonts() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts")
}

#[test]
fn the_built_in_font_is_the_content_file_with_its_licence() {
    let file = std::fs::read(fonts().join(MONO_FONT_FILE)).unwrap();
    assert_eq!(MONO_FONT, file.as_slice());
    assert_eq!(
        MONO_FONT_LICENCE,
        std::fs::read_to_string(fonts().join("OFL.txt")).unwrap()
    );
    assert!(MONO_FONT_LICENCE.starts_with("Copyright 2020 The JetBrains Mono Project Authors"));
    assert!(MONO_FONT_LICENCE.contains("SIL OPEN FONT LICENSE Version 1.1"));
}

#[test]
fn monospace_text_in_a_tree_lays_out_with_equal_advances() {
    let mut ui = UiTree::new(UiRootDesc {
        width: 640.0,
        height: 360.0,
        scale: 1.0,
    });
    ui.text_system()
        .load_font(&fonts().join("Ubuntu-Light.ttf"))
        .unwrap();
    let mono = add_mono_font(ui.text_system()).unwrap();
    assert_eq!(ui.text().font_family(mono), Some(MONO_FAMILY));
    assert!(ui.text().is_monospace(mono));
    assert_eq!(ui.text().find_font(&["monospace".into()], None), Some(mono));

    // The theme's `.mono` class carries the family to the text under it.
    let (_, root) = ui.push_screen(ScreenLayer::Hud);
    let panel = ui.insert(root, Panel).unwrap();
    ui.add_class(panel, "mono");
    ui.set_style(panel, "font-size", "13");
    let line = "HP  042/100";
    let text = ui
        .insert(panel, Text::new(TextSource::Raw(line.into())))
        .unwrap();
    let plain = ui
        .insert(root, Text::new(TextSource::Raw(line.into())))
        .unwrap();
    ui.update(&mut ReactiveCx::new(), &UiFrameInput::default());
    let style = ui.shown_style(text).unwrap().clone();
    assert_eq!(ui.text().find_font(&style.font_family, None), Some(mono));
    assert_eq!(style.font_size, 13.0);
    let plain_style = ui.shown_style(plain).unwrap().clone();
    assert_eq!(ui.text().find_font(&plain_style.font_family, None), None);

    let layout = ui
        .text_system()
        .layout_in(Some(mono), line, 13.0, None, TextAlign::Start);
    let glyphs = &layout.lines[0].glyphs;
    assert_eq!(glyphs.len(), line.chars().count());
    let advance = glyphs[1].x - glyphs[0].x;
    for pair in glyphs.windows(2) {
        assert!((pair[1].x - pair[0].x - advance).abs() < 1e-3);
    }
    assert!((layout.width - advance * line.chars().count() as f32).abs() < 1.0);
}
