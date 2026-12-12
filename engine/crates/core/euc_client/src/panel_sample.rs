//! A small sample game whose UI goes through [`Client::update_ui`] (KERN-46): the empty 2D scene
//! ([`EmptyCanvas`]) with a panel of 13 px monospace text in the engine's monospace font
//! (`euc_ui`'s `mono-font`, UI-22) and the drawn touch controls with their "turn your phone"
//! prompt (`euc_ui::TouchUi`, UI-23). It needs the `mono-font` feature.
//!
//! What a game copies from it: the tree and its signals live in the game; each frame the game
//! sets its signals, keeps the tree's viewport at the window's size and the UI scale
//! ([`Client::ui_scale`]: the display's scale factor times `ui.scale`, KERN-47, so a 3x phone
//! draws its labels three times as large), and calls `update_ui`, which
//! adds the overlay's panel, runs the update with the frame's menu input and submits the tree to
//! the UI feature, which [`Client::render_2d`] draws over the canvas.

use std::path::PathBuf;

use euc_ui::{
    add_mono_font, thumb_layout, Panel, PropValue, ReactiveCx, ScreenLayer, Signal, Text,
    TextSource, ThumbLayout, TouchButtonLook, TouchUi, UiNodeId, UiRootDesc, UiTree,
};

use crate::client::Client;
use crate::input::{InputDesc, PLAYER};
use crate::run::Game;
use crate::starter::{EmptyCanvas, QUIT};

/// The panel's class and its look over the default theme: the theme's `.mono` font at 13 px.
pub const PANEL_SAMPLE_STYLE: &str = r#"
.sample-panel { position: absolute; left: 12; top: 12; padding: 8 10; gap: 2; corner-radius: 4; font-size: 13; }
"#;

/// The rows the panel shows, each a label padded to one width so the values line up, as only
/// a monospace font lines them up.
const ROWS: [&str; 3] = ["frame", "time", "size"];

/// The empty 2D scene with a monospace panel and touch controls, as a [`Game`]. Esc, or Start
/// on a gamepad, quits.
pub struct PanelSample {
    canvas: EmptyCanvas,
    ui: UiTree,
    cx: ReactiveCx,
    rows: Vec<Signal<String>>,
    panel: UiNodeId,
    touch: TouchUi,
    /// The window size and UI scale the viewport and touch layout were last set for.
    layout_for: ((u32, u32), f32),
    shot: Option<PathBuf>,
}

impl PanelSample {
    /// What the sample reads from input: Esc and the gamepad's Start quit.
    pub fn input() -> InputDesc {
        EmptyCanvas::input()
    }

    /// Builds the scene, the tree with the monospace font, the panel and the touch controls.
    pub fn new(client: &mut Client) -> Result<Self, String> {
        let canvas = EmptyCanvas::new(client)?;
        let (w, h) = client.size();
        let mut ui = UiTree::new(UiRootDesc {
            width: w as f32,
            height: h as f32,
            scale: client.ui_scale(),
        });
        add_mono_font(ui.text_system()).map_err(|e| e.to_string())?;
        ui.add_style_sheet(PANEL_SAMPLE_STYLE)
            .map_err(|e| e.to_string())?;
        let mut cx = ReactiveCx::new();
        let (_, root) = ui.push_screen(ScreenLayer::Hud);
        let panel = ui.insert(root, Panel).map_err(|e| e.to_string())?;
        ui.add_class(panel, "mono");
        ui.add_class(panel, "sample-panel");
        let mut rows = Vec::new();
        for label in ROWS {
            let value = cx.signal(String::new());
            let node = ui
                .insert(panel, Text::new(TextSource::Raw(String::new())))
                .map_err(|e| e.to_string())?;
            let shown = value;
            ui.bind(&cx, node, "text", move |cx| {
                PropValue::Text(TextSource::Raw(format!("{label:<6}{}", shown.get(cx))))
            })
            .map_err(|e| e.to_string())?;
            rows.push(value);
        }
        let touch = TouchUi::new(
            &mut ui,
            vec![
                TouchButtonLook::aiming(TextSource::Raw("A".into())),
                TouchButtonLook::new(TextSource::Raw("B".into())),
                TouchButtonLook::new(TextSource::Raw("C".into())),
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            canvas,
            ui,
            cx,
            rows,
            panel,
            touch,
            layout_for: ((0, 0), 0.0),
            shot: None,
        })
    }

    /// Draws one frame offscreen to `path` and quits, when `path` is given. The client must be
    /// offscreen.
    pub fn with_shot(mut self, path: Option<PathBuf>) -> Self {
        self.shot = path;
        self
    }

    /// The tree, for a test or a tool to read.
    pub fn ui(&self) -> &UiTree {
        &self.ui
    }

    /// The panel's node.
    pub fn panel(&self) -> UiNodeId {
        self.panel
    }

    /// The touch controls.
    pub fn touch(&self) -> &TouchUi {
        &self.touch
    }

    /// One frame of UI: the rows, the viewport and touch layout at the window's size and UI
    /// scale, the touch view, then [`Client::update_ui`].
    fn ui_frame(&mut self, client: &mut Client, dt: f32) {
        let size = client.size();
        let scale = client.ui_scale();
        if self.layout_for != (size, scale) {
            self.layout_for = (size, scale);
            self.ui.set_viewport(size.0 as f32, size.1 as f32, scale);
            let thumbs = ThumbLayout {
                scale,
                ..ThumbLayout::default()
            };
            client
                .input
                .set_touch_layout(thumb_layout(&thumbs, size.0, size.1));
        }
        let values = [
            format!("{:>6}", client.frame_index()),
            format!("{:>8.2} s", client.time),
            format!("{}x{}", size.0, size.1),
        ];
        for (signal, value) in self.rows.iter().zip(values) {
            signal.set(&mut self.cx, value);
        }
        let view = client.input.touch_view();
        self.touch.update(&mut self.ui, &view, size.0, size.1);
        client.update_ui(&mut self.ui, &mut self.cx, dt);
    }
}

impl Game for PanelSample {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        let canvas = client.features.canvas()?.clone();
        if let Some(path) = self.shot.take() {
            self.ui_frame(client, 0.0);
            // A screenshot shows the panel's text whole: its glyphs land before the frame.
            self.ui.wait_fields();
            client.update_ui(&mut self.ui, &mut self.cx, 0.0);
            canvas.submit(self.canvas.frame_at(client.time));
            client.render_2d(Some(&path))?;
            println!("shot {}", path.display());
            return Ok(false);
        }
        let dt = client.begin_frame();
        client.input.sample(false);
        if client.input.map().pressed(PLAYER, QUIT.id) {
            return Ok(false);
        }
        self.ui_frame(client, dt);
        canvas.submit(self.canvas.frame_at(client.time));
        client.render_2d(None)?;
        Ok(true)
    }
}
