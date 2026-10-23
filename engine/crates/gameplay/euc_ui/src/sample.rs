//! The sample screens: a main menu and a HUD built from the engine's own widgets and font, with
//! no game content. GPU golden captures check them on the software driver, and the `ui_*`
//! agent tools open them.

use crate::hud::{Compass, Meter, Prompt};
use crate::tree::{ScreenLayer, UiNodeId, UiRootDesc, UiTree};
use crate::widgets::{Button, Panel, Text, TextSource, Toggle};
use crate::UiError;

/// The size the goldens are captured at.
pub const SAMPLE_WIDTH: u32 = 320;
pub const SAMPLE_HEIGHT: u32 = 240;

/// The `#id`s of the sample menu's buttons, top to bottom.
pub const SAMPLE_MENU_BUTTONS: [&str; 4] = ["play", "options", "subtitles", "quit"];

const MENU_STYLE: &str = r#"
Screen { align-items: center; justify-content: center; }
Panel { background: #202833; padding: 10; gap: 6; corner-radius: 6; width: 180; }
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
/// from [`SAMPLE_MENU_BUTTONS`]. Nothing is focused until the first navigation.
pub fn sample_menu(font: Vec<u8>, width: u32, height: u32) -> Result<UiTree, UiError> {
    let mut ui = tree(font, width, height, MENU_STYLE)?;
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let panel = ui.insert(screen, Panel)?;
    let title = ui.insert(panel, Text::new(raw("Main menu")))?;
    ui.set_id(title, "title");
    let entries: [(&str, Option<bool>); 4] = [
        ("Play", None),
        ("Options", None),
        ("Subtitles", Some(true)),
        ("Quit", None),
    ];
    for ((label, toggle), id) in entries.into_iter().zip(SAMPLE_MENU_BUTTONS) {
        let node: UiNodeId = match toggle {
            Some(on) => ui.insert(panel, Toggle::new(raw(label), on))?,
            None => ui.insert(panel, Button::new(raw(label)))?,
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
    let compass = Compass::new(90.0)
        .with_mark(0.0, Some(raw("N")))
        .with_mark(30.0, None);
    let compass = ui.insert(screen, compass)?;
    ui.set_id(compass, "compass");
    let status = ui.insert(screen, Text::new(raw("Checkpoint reached")))?;
    ui.set_id(status, "status");
    Ok(ui)
}
