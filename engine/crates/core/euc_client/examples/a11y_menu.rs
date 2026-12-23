//! UI-12's person check: the engine's sample menu in a window, for a screen reader to read.
//!
//! ```text
//! cargo run -p euc_client --example a11y_menu --no-default-features
//! ```
//!
//! On Windows start NVDA, on macOS VoiceOver (Cmd-F5), then run it. The reader should read the
//! window's title, the menu's title, each button, the subtitles toggle's state and the volume
//! slider's value; Tab and the arrow keys move focus and the reader says where it is; the
//! reader's own activate presses a button, and its up and down move the slider. Each command
//! the menu sends prints, so a press by the reader shows the same line a key press does. Esc
//! leaves the menu; closing the window quits. With `ui.screen_reader` off, the reader sees an empty
//! window. Linux (Orca) waits on UI-28.
//!
//! With `--narrate`, UI-31's person check: the same menu read aloud with the system's voice and no
//! screen reader. Listen for the title and each control as focus moves, "on" and "off" as the
//! toggle changes and the slider's new value. `--rate PERCENT` and `--volume PERCENT` set the
//! voice. With NVDA or VoiceOver running, narration says nothing.

use std::path::Path;

use euc_client::{run, Client, ClientDesc, EmptyCanvas, Game};
use euc_reflect::settings::SettingValue;
use euc_ui::{
    sample_menu, ReactiveCx, Slider, TextSource, UiTree, NARRATION_KEY, NARRATION_RATE_KEY,
    NARRATION_VOLUME_KEY, SAMPLE_HEIGHT, SAMPLE_WIDTH,
};

struct A11yMenu {
    canvas: EmptyCanvas,
    ui: UiTree,
    cx: ReactiveCx,
    size: ((u32, u32), f32),
}

impl A11yMenu {
    fn new(client: &mut Client) -> Result<Self, String> {
        narrate(client, std::env::args().skip(1))?;
        let canvas = EmptyCanvas::new(client)?;
        let font = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf"),
        )
        .map_err(|e| format!("the engine font: {e}"))?;
        let mut ui = sample_menu(font, SAMPLE_WIDTH, SAMPLE_HEIGHT).map_err(|e| e.to_string())?;
        // A slider, so the reader's value and its up and down have something to move.
        let panel = ui.find("Panel")[0];
        let volume = ui
            .insert(
                panel,
                Slider::new(TextSource::Raw("Volume".into()), 6.0, 0.0, 10.0, 1.0),
            )
            .map_err(|e| e.to_string())?;
        ui.set_id(volume, "volume");
        // The screen's name, read when the menu opens.
        let screen = ui.find("Screen")[0];
        ui.set_a11y_label(screen, Some(TextSource::key("sample.menu.title")));
        Ok(Self {
            canvas,
            ui,
            cx: ReactiveCx::new(),
            size: ((0, 0), 0.0),
        })
    }
}

impl Game for A11yMenu {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        let dt = client.begin_frame();
        client.input.sample(self.ui.wants_input());
        let size = (client.size(), client.ui_scale());
        if self.size != size {
            self.size = size;
            let ((w, h), scale) = size;
            self.ui.set_viewport(w as f32, h as f32, scale);
        }
        let out = client.update_ui(&mut self.ui, &mut self.cx, dt);
        for command in &out.commands {
            println!("{:?} {:?}", command.id, command.action);
        }
        let canvas = client.features.canvas()?.clone();
        canvas.submit(self.canvas.frame_at(client.time));
        client.render_2d(None)?;
        Ok(true)
    }
}

/// Turns narration on as the arguments ask, for this run only.
fn narrate(client: &mut Client, args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut args = args;
    while let Some(arg) = args.next() {
        let key = match arg.as_str() {
            "--narrate" => NARRATION_KEY,
            "--rate" => NARRATION_RATE_KEY,
            "--volume" => NARRATION_VOLUME_KEY,
            _ => return Err(format!("unknown argument {arg}")),
        };
        let value = if key == NARRATION_KEY {
            SettingValue::Bool(true)
        } else {
            let percent = args.next().and_then(|v| v.parse().ok());
            SettingValue::Int(percent.ok_or(format!("{arg} needs a whole number"))?)
        };
        let set = client.settings.store.set(key, value);
        set.map_err(|e| e.to_string())?;
    }
    client.apply_settings();
    Ok(())
}

fn main() -> Result<(), String> {
    let mut desc = ClientDesc::new("Screen reader menu", "euc_a11y_menu").two_d();
    desc.input = EmptyCanvas::input();
    run(desc, A11yMenu::new)
}
