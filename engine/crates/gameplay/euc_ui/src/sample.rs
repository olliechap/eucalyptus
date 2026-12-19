//! The sample screens: a main menu and a HUD built from the engine's own widgets and font, with
//! no game content. GPU golden captures check them on the software driver, and the `ui_*`
//! agent tools open them.

use crate::hud::{Compass, Meter, Prompt};
use crate::loc::StringTable;
use crate::text::BitmapFontDesc;
use crate::tree::{ScreenLayer, UiNodeId, UiRootDesc, UiTree};
use crate::widgets::{Button, Panel, Text, TextSource, Toggle};
use crate::UiError;

/// The size the goldens are captured at.
pub const SAMPLE_WIDTH: u32 = 320;
pub const SAMPLE_HEIGHT: u32 = 240;

/// The `#id`s of the sample menu's buttons, top to bottom.
pub const SAMPLE_MENU_BUTTONS: [&str; 4] = ["play", "options", "subtitles", "quit"];

/// The sample menu's English text by string id (UI-11): the title, then the buttons in the
/// order of [`SAMPLE_MENU_BUTTONS`]. [`sample_menu`] adds them as its `en` table, so another
/// locale's table relabels the menu at run time.
pub const SAMPLE_MENU_STRINGS: [(&str, &str); 5] = [
    ("sample.menu.title", "Main menu"),
    ("sample.menu.play", "Play"),
    ("sample.menu.options", "Options"),
    ("sample.menu.subtitles", "Subtitles"),
    ("sample.menu.quit", "Quit"),
];

const MENU_STYLE: &str = r#"
Screen { align-items: center; justify-content: center; }
Panel { background: #202833; padding: 10; gap: 6; corner-radius: 6; min-width: 180; }
Text { color: #f0f0f0; font-size: 18; }
Button { background: #3a4656; color: #ffffff; corner-radius: 4; font-size: 14; }
Button:focus { border-color: #ffd24a; }
Toggle { color: #ffffff; font-size: 14; }
Toggle:focus { border-color: #ffd24a; }
"#;

const HUD_STYLE: &str = r#"
.hud { align-items: start; gap: 6; padding: 8; }
Compass { width: 160; }
Text { color: #ffffff; font-size: 14; }
"#;

fn raw(text: &str) -> TextSource {
    TextSource::Raw(text.into())
}

fn tree(font: Vec<u8>, width: u32, height: u32, style: &str) -> Result<UiTree, UiError> {
    let mut ui = UiTree::new(UiRootDesc {
        width: width as f32,
        height: height as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font)?;
    ui.add_style_sheet(style)?;
    Ok(ui)
}

/// A main menu on one Menu screen: a title, three buttons and a toggle, each with its `#id`
/// from [`SAMPLE_MENU_BUTTONS`] and its text from [`SAMPLE_MENU_STRINGS`] (the tree's `en`
/// table). Nothing is focused until the first navigation.
pub fn sample_menu(font: Vec<u8>, width: u32, height: u32) -> Result<UiTree, UiError> {
    let mut ui = tree(font, width, height, MENU_STYLE)?;
    let mut table = StringTable::new("en");
    for (id, text) in SAMPLE_MENU_STRINGS {
        table.insert(id, text)?;
    }
    ui.strings_mut().add(table);
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let panel = ui.insert(screen, Panel)?;
    let title = ui.insert(panel, Text::new(TextSource::key("sample.menu.title")))?;
    ui.set_id(title, "title");
    let entries: [(TextSource, Option<bool>); 4] = [
        (TextSource::key("sample.menu.play"), None),
        (TextSource::key("sample.menu.options"), None),
        (TextSource::key("sample.menu.subtitles"), Some(true)),
        (TextSource::key("sample.menu.quit"), None),
    ];
    for ((label, toggle), id) in entries.into_iter().zip(SAMPLE_MENU_BUTTONS) {
        let node: UiNodeId = match toggle {
            Some(on) => ui.insert(panel, Toggle::new(label, on))?,
            None => ui.insert(panel, Button::new(label))?,
        };
        ui.set_id(node, id);
    }
    Ok(ui)
}

/// A HUD on one HUD screen: an interaction prompt, a stamina meter, a compass and a status line.
pub fn sample_hud(font: Vec<u8>, width: u32, height: u32) -> Result<UiTree, UiError> {
    let mut ui = tree(font, width, height, HUD_STYLE)?;
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    ui.add_class(screen, "hud");
    let prompt = ui.insert(screen, Prompt::new(raw("Open"), raw("E")))?;
    ui.set_id(prompt, "prompt");
    let meter = ui.insert(screen, Meter::new(0.6, 0.25))?;
    ui.set_id(meter, "stamina");
    // A meter and a compass draw no text: their screen-reader names (UI-12).
    ui.set_a11y_label(meter, Some(raw("Stamina")));
    let compass = Compass::new(90.0)
        .with_mark(0.0, Some(raw("N")))
        .with_mark(30.0, None);
    let compass = ui.insert(screen, compass)?;
    ui.set_id(compass, "compass");
    ui.set_a11y_label(compass, Some(raw("Compass")));
    let status = ui.insert(screen, Text::new(raw("Checkpoint reached")))?;
    ui.set_id(status, "status");
    Ok(ui)
}

/// The cell size of [`sample_bitmap_font`].
pub const SAMPLE_GLYPH: u32 = 8;

/// Whether texel `x`, `y` of [`sample_bitmap_font`]'s glyph for `ch` is inked: a pattern made
/// from the character's code inside a one-texel margin, so each glyph differs. Space is blank.
pub fn sample_glyph_ink(ch: char, x: u32, y: u32) -> bool {
    let code = ch as u32;
    ch != ' '
        && (1..7).contains(&x)
        && (1..7).contains(&y)
        && (code * 31 + x * 7 + y * 13).is_multiple_of(3)
}

/// A generated 8x8 bitmap font covering ASCII from space to `~`, 16 cells a row, white ink on
/// transparent texels. Tests and samples use it so no font from a pack is ever committed.
pub fn sample_bitmap_font() -> (BitmapFontDesc, Vec<u8>) {
    let columns = 16;
    let chars: Vec<char> = (' '..='~').collect();
    let rows = (chars.len() as u32).div_ceil(columns);
    let (width, height) = (columns * SAMPLE_GLYPH, rows * SAMPLE_GLYPH);
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for (i, ch) in chars.iter().enumerate() {
        let (cx, cy) = (i as u32 % columns, i as u32 / columns);
        for y in 0..SAMPLE_GLYPH {
            for x in 0..SAMPLE_GLYPH {
                if sample_glyph_ink(*ch, x, y) {
                    let at =
                        (((cy * SAMPLE_GLYPH + y) * width + cx * SAMPLE_GLYPH + x) * 4) as usize;
                    rgba[at..at + 4].copy_from_slice(&[255; 4]);
                }
            }
        }
    }
    let desc = BitmapFontDesc {
        glyph_w: SAMPLE_GLYPH,
        glyph_h: SAMPLE_GLYPH,
        columns,
        first_char: ' ',
        map: Vec::new(),
    };
    (desc, rgba)
}
