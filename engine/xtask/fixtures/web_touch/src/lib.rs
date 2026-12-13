//! A touch page for the phone checks (VER-60): what a person with a phone loads to check the
//! touch controls, the "turn your phone" prompt, the UI scale and the page's events (VER-23).
//!
//! It draws the touch controls over `euc_ui::thumb_layout` at `Client::ui_scale` (one stick and
//! three buttons, "Aim", "Mode" and "Act", the first aiming) and a monospace panel of what they
//! read: the pointer's kind, whether the page is hidden, the UI scale, the game time, each
//! control's value, how long each button is held, the aim and the stick's last tap. A tap on the
//! stick (`Control::TouchTap`) moves a marker to it; a mouse or a finger off the controls moves
//! a smaller one with the cursor (`Client::cursor_canvas`). "Mode" toggles a mode that relabels
//! the buttons in place and hides "Act". The panel's lower rows cycle when clicked or tapped:
//! `input.touch_controls`, `ui.scale`, the prompt's `force_prompt`, the rings' width and the
//! drawing path. A quiet chip tune loops from the first gesture. Each finger, button and tap
//! logs an `euc: touch ...` line.
//!
//! Two drawing paths: `TouchUi` and a UI panel through `Client::update_ui` (the `ui` feature,
//! on by default), and `TouchCanvas` with the panel in the canvas's built-in font. Built
//! without `ui`, the page has only the canvas path and links no UI tree (KERN-48).

use euc_audio::EventInstance;
use euc_audio_chip::{load_song, ChipChannel, ChipEvent, ChipSong, ChipTrack};
use euc_client::{console_line, Client, Game, InputDesc, TouchCanvas, TouchCanvasLook, PLAYER};
use euc_input::{
    Binding, Control, InputAction, InputContext, TouchButtonId, TouchLayout, TouchStickId,
    TouchView, Trigger,
};
use euc_math::Vec2;
use euc_platform::{KeyCode, MouseButton, PointerKind};
use euc_reflect::settings::SettingValue;
use euc_renderer::{BitmapFont, CanvasFrame, CanvasQuad, CanvasTexture};
use euc_ui::{thumb_layout, ThumbLayout};

/// Esc quits natively.
pub const QUIT: InputAction = InputAction::button("web_touch.quit");
/// A tap on the stick: the marker moves to it.
pub const TAP: InputAction = InputAction::button("web_touch.tap");
/// The pointer's click (a mouse, or a finger off the controls): cycles a panel row.
pub const CLICK: InputAction = InputAction::button("web_touch.click");
/// The stick.
pub const MOVE: InputAction = InputAction::axis2d("web_touch.move");
/// The three buttons, and the first one's aim.
pub const AIM: InputAction = InputAction::button("web_touch.aim");
pub const MODE: InputAction = InputAction::button("web_touch.mode");
pub const ACT: InputAction = InputAction::button("web_touch.act");
pub const AIMING: InputAction = InputAction::axis2d("web_touch.aiming");

const BUTTONS: [InputAction; 3] = [AIM, MODE, ACT];
/// The buttons' labels in the play mode and in the other mode.
const LABELS: [[&str; 3]; 2] = [["Aim", "Mode", "Act"], ["Look", "Back", "Act"]];
const ACT_BUTTON: u8 = 2;

/// The input the page reads.
pub fn input() -> InputDesc {
    let mut context = InputContext::new("web_touch", 10)
        .bind(Binding::new(
            QUIT.id,
            Control::Key(KeyCode::Escape),
            Trigger::Pressed,
        ))
        .bind(Binding::new(
            TAP.id,
            Control::TouchTap(TouchStickId(0)),
            Trigger::Pressed,
        ))
        .bind(Binding::new(
            CLICK.id,
            Control::MouseButton(MouseButton::Left),
            Trigger::Pressed,
        ))
        .bind(Binding::new(
            MOVE.id,
            Control::TouchStick(TouchStickId(0)),
            Trigger::Down,
        ))
        .bind(Binding::new(
            AIMING.id,
            Control::TouchAim(TouchButtonId(0)),
            Trigger::Down,
        ));
    for (i, action) in BUTTONS.iter().enumerate() {
        context = context.bind(Binding::new(
            action.id,
            Control::TouchButton(TouchButtonId(i as u8)),
            Trigger::Down,
        ));
    }
    InputDesc {
        actions: vec![QUIT, TAP, CLICK, MOVE, AIM, MODE, ACT, AIMING],
        contexts: vec![context],
    }
}

/// How the controls and the panel are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// `TouchUi` and a UI panel through `Client::update_ui`.
    #[cfg(feature = "ui")]
    Ui,
    /// `TouchCanvas` and the panel in the canvas's built-in font.
    Canvas,
}

impl Path {
    /// The path a page starts on: the UI's when the build has it.
    pub const FIRST: Path = {
        #[cfg(feature = "ui")]
        {
            Path::Ui
        }
        #[cfg(not(feature = "ui"))]
        {
            Path::Canvas
        }
    };

    fn name(self) -> &'static str {
        match self {
            #[cfg(feature = "ui")]
            Path::Ui => "ui",
            Path::Canvas => "canvas",
        }
    }

    fn next(self) -> Path {
        match self {
            #[cfg(feature = "ui")]
            Path::Ui => Path::Canvas,
            Path::Canvas => Path::FIRST,
        }
    }
}

/// The rows a click cycles, after the rows that only show values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cycle {
    TouchControls,
    UiScale,
    Prompt,
    Ring,
    Path,
}

const CYCLES: [Cycle; 5] = [
    Cycle::TouchControls,
    Cycle::UiScale,
    Cycle::Prompt,
    Cycle::Ring,
    Cycle::Path,
];

/// The rows' labels, padded to one width so the values line up.
const VALUE_ROWS: [&str; 9] = [
    "pointer", "hidden", "ui scale", "time", "stick", "Aim", "Mode", "Act", "tap",
];
const CYCLE_ROWS: [&str; 5] = ["controls", "ui.scale", "prompt", "ring", "path"];
const ROWS: usize = VALUE_ROWS.len() + CYCLE_ROWS.len();
const LABEL_WIDTH: usize = 9;

/// The rings' widths the ring row cycles through (`stroke-width`).
const RINGS: [f32; 2] = [2.0, 5.0];
/// The `ui.scale` values the scale row cycles through.
const UI_SCALES: [f64; 2] = [1.0, 1.5];
/// The touch-controls modes the controls row cycles through.
const MODES: [&str; 3] = ["auto", "on", "off"];

/// The canvas's built-in font's glyph side, and the panel's padding, in font pixels.
const GLYPH: u32 = 8;
const PAD: u32 = 4;

/// The page, as a [`Game`].
pub struct TouchPage {
    path: Path,
    canvas_touch: TouchCanvas,
    font: BitmapFont,
    tiles: CanvasTexture,
    #[cfg(feature = "ui")]
    ui: ui::PanelUi,
    /// The other mode: buttons relabelled and "Act" hidden.
    mode: bool,
    ring: usize,
    force_prompt: bool,
    /// Where the last tap was, in window pixels.
    marker: Option<Vec2>,
    /// How long each button has been held, in seconds.
    held: [f32; 3],
    /// The last frame's view, for the log lines.
    last: Option<TouchView>,
    /// The window size and UI scale the touch layout was last set for, and the panel's
    /// bottom edge it kept the stick below.
    layout_for: ((u32, u32), f32, u32),
    tune: Option<EventInstance>,
    rows: [String; ROWS],
}

impl TouchPage {
    /// Builds the page on `path`.
    pub fn new(client: &mut Client, path: Path) -> Result<Self, String> {
        let canvas = client.features.canvas()?.clone();
        let looks = Self::canvas_looks(false);
        let canvas_touch = TouchCanvas::new(&canvas, looks)?;
        let font = BitmapFont::debug(&canvas)?;
        let mut rgba = Vec::with_capacity(32 * 16 * 4);
        for _y in 0..16 {
            for x in 0..32 {
                let c: [u8; 4] = if x < 16 {
                    [70, 78, 66, 255]
                } else {
                    [62, 70, 60, 255]
                };
                rgba.extend_from_slice(&c);
            }
        }
        let tiles = canvas.add_texture(32, 16, rgba)?;
        let mut page = Self {
            path,
            canvas_touch,
            font,
            tiles,
            #[cfg(feature = "ui")]
            ui: ui::PanelUi::new(client, &LABELS[0])?,
            mode: false,
            ring: 0,
            force_prompt: false,
            marker: None,
            held: [0.0; 3],
            last: None,
            layout_for: ((0, 0), 0.0, 0),
            tune: None,
            rows: Default::default(),
        };
        page.start_tune(client);
        Ok(page)
    }

    /// The drawing path in use.
    pub fn path(&self) -> Path {
        self.path
    }

    /// Whether the "turn your phone" prompt was drawn in the last frame.
    pub fn prompt_shown(&self, client: &Client) -> bool {
        let (w, h) = client.size();
        match self.path {
            #[cfg(feature = "ui")]
            Path::Ui => self.ui.touch.prompt_shown(),
            Path::Canvas => self
                .canvas_touch
                .prompt_shown(&client.input.touch_view(), w, h),
        }
    }

    /// The panel's rows as the last frame showed them.
    pub fn rows(&self) -> &[String] {
        &self.rows
    }

    fn canvas_looks(mode: bool) -> Vec<TouchCanvasLook> {
        let labels = LABELS[usize::from(mode)];
        vec![
            TouchCanvasLook::aiming(labels[0]),
            TouchCanvasLook::new(labels[1]),
            TouchCanvasLook::new(labels[2]),
        ]
    }

    /// A quiet looping chip tune, written here. The browser starts the sound at the player's
    /// first gesture.
    fn start_tune(&mut self, client: &mut Client) {
        let Some(audio) = &mut client.audio else {
            return;
        };
        let engine = &mut audio.engine;
        let started = load_song(engine, "web_touch.tune", &tune()).and_then(|(media, loops)| {
            let master = engine.master();
            engine.play_media(media, master, 0.15, loops)
        });
        match started {
            Ok(tune) => self.tune = Some(tune),
            Err(e) => console_line(&format!("euc: touch tune not played: {e}")),
        }
    }

    /// The touch layout for the window, with the stick's region kept below the panel so the
    /// panel's rows take taps.
    fn lay_out(&mut self, client: &mut Client) {
        let size = client.size();
        let scale = client.ui_scale();
        let panel_bottom = self.panel_bottom(client);
        if self.layout_for == (size, scale, panel_bottom) {
            return;
        }
        self.layout_for = (size, scale, panel_bottom);
        let thumbs = ThumbLayout {
            scale,
            ..ThumbLayout::default()
        };
        let mut layout: TouchLayout = thumb_layout(&thumbs, size.0, size.1);
        for stick in &mut layout.sticks {
            stick.region.min.y = stick.region.min.y.max(panel_bottom as f32);
        }
        client.input.set_touch_layout(layout);
        #[cfg(feature = "ui")]
        self.ui.set_viewport(size, scale);
    }

    /// The canvas panel's font scale, in window pixels a font pixel.
    fn font_scale(client: &Client) -> u32 {
        client.ui_scale().round().clamp(1.0, 16.0) as u32
    }

    /// The panel's bottom edge, in window pixels.
    fn panel_bottom(&self, client: &Client) -> u32 {
        match self.path {
            #[cfg(feature = "ui")]
            Path::Ui => self.ui.panel_bottom(),
            Path::Canvas => {
                let k = Self::font_scale(client);
                (PAD * 2 + (GLYPH + 2) * ROWS as u32 + PAD * 2) * k
            }
        }
    }

    /// The row under `at` (window pixels), if any.
    fn row_at(&self, client: &Client, at: Vec2) -> Option<usize> {
        match self.path {
            #[cfg(feature = "ui")]
            Path::Ui => self.ui.row_at(at),
            Path::Canvas => {
                let k = Self::font_scale(client) as f32;
                let (x0, y0) = ((PAD * 2) as f32 * k, (PAD * 2) as f32 * k);
                let line = (GLYPH + 2) as f32 * k;
                let width = (LABEL_WIDTH + 12) as f32 * GLYPH as f32 * k;
                if at.x < x0 || at.x > x0 + width || at.y < y0 {
                    return None;
                }
                let row = ((at.y - y0) / line) as usize;
                (row < ROWS).then_some(row)
            }
        }
    }

    /// Cycles the row `row`, when it is one that cycles.
    fn cycle(&mut self, client: &mut Client, row: usize) {
        let Some(cycle) = row
            .checked_sub(VALUE_ROWS.len())
            .and_then(|i| CYCLES.get(i).copied())
        else {
            return;
        };
        match cycle {
            Cycle::TouchControls => {
                let now = mode_of(client);
                let at = MODES.iter().position(|m| *m == now).unwrap_or(0);
                let next = MODES[(at + 1) % MODES.len()];
                set_setting(
                    client,
                    "input.touch_controls",
                    SettingValue::Text(next.into()),
                );
            }
            Cycle::UiScale => {
                let now = client.settings.ui_scale() as f64;
                let next = if (now - UI_SCALES[0]).abs() < 1e-3 {
                    UI_SCALES[1]
                } else {
                    UI_SCALES[0]
                };
                set_setting(client, "ui.scale", SettingValue::Float(next));
            }
            Cycle::Prompt => self.force_prompt = !self.force_prompt,
            Cycle::Ring => self.ring = (self.ring + 1) % RINGS.len(),
            Cycle::Path => {
                self.path = self.path.next();
                self.layout_for = ((0, 0), 0.0, 0);
            }
        }
        console_line(&format!(
            "euc: touch row {} -> {}",
            CYCLE_ROWS[row - VALUE_ROWS.len()],
            self.cycle_value(client, cycle)
        ));
    }

    fn cycle_value(&self, client: &Client, cycle: Cycle) -> String {
        match cycle {
            Cycle::TouchControls => mode_of(client),
            Cycle::UiScale => format!("{}", client.settings.ui_scale()),
            Cycle::Prompt => if self.force_prompt { "forced" } else { "auto" }.into(),
            Cycle::Ring => format!("{}", RINGS[self.ring]),
            Cycle::Path => self.path.name().into(),
        }
    }

    /// Toggles the mode: the buttons relabelled in place and "Act" hidden.
    fn toggle_mode(&mut self, client: &mut Client) {
        self.mode = !self.mode;
        self.canvas_touch.set_buttons(Self::canvas_looks(self.mode));
        #[cfg(feature = "ui")]
        self.ui.set_buttons(&LABELS[usize::from(self.mode)]);
        client
            .input
            .set_touch_button_hidden(TouchButtonId(ACT_BUTTON), self.mode);
        console_line(&format!(
            "euc: touch mode {}",
            if self.mode { "other" } else { "play" }
        ));
    }

    /// The `euc: touch ...` lines for what changed since the last frame.
    fn log_touch(&mut self, view: &TouchView) {
        let last = self.last.take();
        for (i, stick) in view.sticks.iter().enumerate() {
            let was = last
                .as_ref()
                .and_then(|l| l.sticks.get(i))
                .is_some_and(|s| s.active);
            if stick.active != was {
                let what = if stick.active { "down" } else { "up" };
                console_line(&format!(
                    "euc: touch finger {what} stick {i} at {:.0},{:.0}",
                    stick.knob.x, stick.knob.y
                ));
            }
            if let Some(tap) = stick.tap {
                console_line(&format!(
                    "euc: touch tap stick {i} at {:.0},{:.0}",
                    tap.x, tap.y
                ));
            }
        }
        for (i, button) in view.buttons.iter().enumerate() {
            let was = last
                .as_ref()
                .and_then(|l| l.buttons.get(i))
                .is_some_and(|b| b.pressed);
            if button.pressed != was {
                let what = if button.pressed {
                    "pressed"
                } else {
                    "released"
                };
                console_line(&format!(
                    "euc: touch button {} {what}",
                    LABELS[usize::from(self.mode)][i]
                ));
            }
        }
        self.last = Some(view.clone());
    }

    /// The panel's rows for this frame.
    fn fill_rows(&mut self, client: &Client, view: &TouchView) {
        let map = client.input.map();
        let pointer = match client.input.pointer_kind() {
            PointerKind::Mouse => "mouse",
            PointerKind::Touch => "touch",
        };
        let stick = map.axis2d(PLAYER, MOVE.id);
        let aim = map.axis2d(PLAYER, AIMING.id);
        let tap = view
            .sticks
            .first()
            .and_then(|s| s.tap)
            .or(self.marker)
            .map_or_else(|| "-".to_string(), |t| format!("{:.0},{:.0}", t.x, t.y));
        let button = |i: usize| {
            let on = map.pressed(PLAYER, BUTTONS[i].id);
            let hidden = view.buttons.get(i).is_some_and(|b| b.hidden);
            if hidden {
                "hidden".to_string()
            } else {
                format!("{} {:.1} s", if on { "down" } else { "up" }, self.held[i])
            }
        };
        let (w, h) = client.size();
        let values = [
            pointer.to_string(),
            client.page_hidden().to_string(),
            format!("{:.2} ({w}x{h})", client.ui_scale()),
            format!("{:.1} s", client.time),
            format!("{:+.2},{:+.2}", stick.x, stick.y),
            format!("{} aim {:+.2},{:+.2}", button(0), aim.x, aim.y),
            button(1),
            button(2),
            tap,
        ];
        for (i, value) in values.into_iter().enumerate() {
            self.rows[i] = format!("{:<LABEL_WIDTH$}{value}", VALUE_ROWS[i]);
        }
        for (i, cycle) in CYCLES.iter().enumerate() {
            self.rows[VALUE_ROWS.len() + i] = format!(
                "{:<LABEL_WIDTH$}{} >",
                CYCLE_ROWS[i],
                self.cycle_value(client, *cycle)
            );
        }
    }

    /// The canvas for this frame: the floor, the markers, then on the canvas path the panel and
    /// the controls.
    fn canvas_frame(&mut self, client: &Client, view: &TouchView) -> Result<CanvasFrame, String> {
        let (w, h) = client.size();
        let mut frame = CanvasFrame::new(w.max(1), h.max(1));
        for row in 0..h.div_ceil(16) {
            for col in 0..w.div_ceil(16) {
                let src = [((row + col) % 2) * 16, 0, 16, 16];
                frame.push(CanvasQuad::new(
                    self.tiles,
                    src,
                    [(col * 16) as i32, (row * 16) as i32],
                ));
            }
        }
        let k = Self::font_scale(client);
        if let Some(cursor) = client.cursor_canvas() {
            self.square(
                &mut frame,
                Vec2::new(cursor[0], cursor[1]),
                3 * k,
                [0.9, 0.9, 0.9, 1.0],
            );
        }
        if let Some(marker) = self.marker {
            self.square(&mut frame, marker, 6 * k, [0.95, 0.55, 0.1, 1.0]);
        }
        if self.path == Path::Canvas {
            self.canvas_panel(&mut frame, k);
            self.canvas_touch.style.ring_px = RINGS[self.ring];
            self.canvas_touch.force_prompt = self.force_prompt;
            self.canvas_touch
                .paint(&mut frame, view, (w, h), client.ui_scale())?;
        }
        Ok(frame)
    }

    fn square(&self, frame: &mut CanvasFrame, at: Vec2, side: u32, tint: [f32; 4]) {
        if let Some(solid) = self.font.solid {
            let mut q = CanvasQuad::new(
                self.font.texture,
                solid,
                [at.x as i32 - side as i32 / 2, at.y as i32 - side as i32 / 2],
            );
            q.size = [side, side];
            q.tint = tint;
            frame.push(q);
        }
    }

    /// The panel in the built-in font, `k` window pixels a font pixel.
    fn canvas_panel(&self, frame: &mut CanvasFrame, k: u32) {
        let line = (GLYPH + 2) * k;
        let x0 = (PAD * 2 * k) as i32;
        let y0 = (PAD * 2 * k) as i32;
        let width = self
            .rows
            .iter()
            .map(|r| r.chars().count() as u32)
            .max()
            .unwrap_or(0)
            * GLYPH
            * k;
        if let Some(solid) = self.font.solid {
            let mut q = CanvasQuad::new(
                self.font.texture,
                solid,
                [x0 - (PAD * k) as i32, y0 - (PAD * k) as i32],
            );
            q.size = [width + 2 * PAD * k, line * ROWS as u32 + 2 * PAD * k];
            q.tint = [0.02, 0.025, 0.03, 0.95];
            frame.push(q);
        }
        for (i, row) in self.rows.iter().enumerate() {
            let tint = if i >= VALUE_ROWS.len() {
                [0.55, 0.8, 1.0, 1.0]
            } else {
                [0.9, 0.92, 0.95, 1.0]
            };
            let y = y0 + (line * i as u32) as i32;
            for mut q in self.font.quads(row, 0, 0, tint) {
                q.dst = [x0 + q.dst[0] * k as i32, y + q.dst[1] * k as i32];
                q.size = [q.size[0] * k, q.size[1] * k];
                frame.push(q);
            }
        }
    }

    /// One frame of play, `dt` seconds after the last.
    fn step(&mut self, client: &mut Client, dt: f32) -> Result<(), String> {
        self.lay_out(client);
        let view = client.input.touch_view();
        self.log_touch(&view);
        let (tap, click, mode) = {
            let map = client.input.map();
            for (i, action) in BUTTONS.iter().enumerate() {
                if map.pressed(PLAYER, action.id) {
                    self.held[i] += dt;
                } else {
                    self.held[i] = 0.0;
                }
            }
            (
                map.triggered(PLAYER, TAP.id),
                map.triggered(PLAYER, CLICK.id),
                map.triggered(PLAYER, MODE.id),
            )
        };
        if tap && let Some(at) = view.sticks.first().and_then(|s| s.tap) {
            self.marker = Some(at);
        }
        if mode {
            self.toggle_mode(client);
        }
        if click
            && let Some(cursor) = client.input.map().cursor(PLAYER)
            && let Some(row) = self.row_at(client, cursor)
        {
            self.cycle(client, row);
        }
        let view = client.input.touch_view();
        self.fill_rows(client, &view);
        let frame = self.canvas_frame(client, &view)?;
        client.features.canvas()?.submit(frame);
        #[cfg(feature = "ui")]
        self.ui.frame(
            client,
            &view,
            &self.rows,
            self.path == Path::Ui,
            RINGS[self.ring],
            self.force_prompt,
            dt,
        )?;
        Ok(())
    }
}

impl Game for TouchPage {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        let dt = client.begin_frame();
        client.input.sample(false);
        if client.input.map().pressed(PLAYER, QUIT.id) {
            return Ok(false);
        }
        self.step(client, dt)?;
        client.render_2d(None)?;
        Ok(true)
    }
}

impl TouchPage {
    /// One frame drawn offscreen without the clock, for a test: the controls and the panel as a
    /// frame of play draws them.
    pub fn draw_once(&mut self, client: &mut Client) -> Result<(), String> {
        client.input.sample(false);
        self.step(client, 0.0)?;
        #[cfg(feature = "ui")]
        self.ui.settle(client);
        self.step(client, 0.0)?;
        client.render_2d(None)
    }

    /// Switches the drawing path.
    pub fn set_path(&mut self, path: Path) {
        self.path = path;
        self.layout_for = ((0, 0), 0.0, 0);
    }
}

fn mode_of(client: &Client) -> String {
    client
        .settings
        .value("input.touch_controls")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "auto".into())
}

fn set_setting(client: &mut Client, key: &str, value: SettingValue) {
    match client.settings.apply(key, value) {
        Ok(_) => client.apply_settings(),
        Err(e) => console_line(&format!("euc: touch setting {key} refused: {e}")),
    }
}

/// The page's tune: a slow arpeggio on the first pulse channel over a soft bass on the wave
/// channel, looping.
pub fn tune() -> ChipSong {
    let mut song = ChipSong::new("web_touch.tune");
    let mut lead = vec![
        ChipEvent::NoteType {
            speed: 12,
            volume: 6,
            fade: 2,
        },
        ChipEvent::Duty(2),
        ChipEvent::Octave(4),
    ];
    let loop_at = lead.len() as u32;
    for pitch in [0u8, 4, 7, 11, 9, 7, 4, 2] {
        lead.push(ChipEvent::Note { pitch, length: 2 });
    }
    lead.push(ChipEvent::Loop {
        count: 0,
        target: loop_at,
    });
    let bass_start = lead.len() as u32;
    let mut bass = vec![
        ChipEvent::NoteType {
            speed: 12,
            volume: 3,
            fade: 0,
        },
        ChipEvent::Octave(3),
    ];
    let bass_loop = bass_start + bass.len() as u32;
    for pitch in [0u8, 9, 5, 7] {
        bass.push(ChipEvent::Note { pitch, length: 4 });
    }
    bass.push(ChipEvent::Loop {
        count: 0,
        target: bass_loop,
    });
    song.events = lead;
    song.events.extend(bass);
    song.tracks = vec![
        ChipTrack {
            channel: ChipChannel::Pulse1,
            start: 0,
            tempo: None,
        },
        ChipTrack {
            channel: ChipChannel::Wave,
            start: bass_start,
            tempo: None,
        },
    ];
    song
}

/// The UI path: `TouchUi` and a monospace panel through `Client::update_ui`.
#[cfg(feature = "ui")]
mod ui {
    use euc_client::{Client, PANEL_SAMPLE_STYLE};
    use euc_input::TouchView;
    use euc_math::Vec2;
    use euc_ui::{
        add_mono_font, Panel, PropValue, ReactiveCx, ScreenLayer, Signal, Text, TextSource,
        TouchButtonLook, TouchUi, UiNodeId, UiRootDesc, UiTree,
    };

    use super::ROWS;

    /// The rings' classes, one a width.
    const RING_STYLE: &str = ".ring-5 { stroke-width: 5; } .off { display: none; }";

    pub(super) struct PanelUi {
        tree: UiTree,
        cx: ReactiveCx,
        rows: Vec<Signal<String>>,
        row_nodes: Vec<UiNodeId>,
        panel: UiNodeId,
        pub(super) touch: TouchUi,
        thick: bool,
        shown: bool,
    }

    fn looks(labels: &[&str; 3]) -> Vec<TouchButtonLook> {
        vec![
            TouchButtonLook::aiming(TextSource::Raw(labels[0].into())),
            TouchButtonLook::new(TextSource::Raw(labels[1].into())),
            TouchButtonLook::new(TextSource::Raw(labels[2].into())),
        ]
    }

    impl PanelUi {
        pub(super) fn new(client: &Client, labels: &[&str; 3]) -> Result<Self, String> {
            let (w, h) = client.size();
            let mut tree = UiTree::new(UiRootDesc {
                width: w as f32,
                height: h as f32,
                scale: client.ui_scale(),
            });
            add_mono_font(tree.text_system()).map_err(|e| e.to_string())?;
            tree.add_style_sheet(PANEL_SAMPLE_STYLE)
                .map_err(|e| e.to_string())?;
            tree.add_style_sheet(RING_STYLE)
                .map_err(|e| e.to_string())?;
            let mut cx = ReactiveCx::new();
            let (_, root) = tree.push_screen(ScreenLayer::Hud);
            let panel = tree.insert(root, Panel).map_err(|e| e.to_string())?;
            tree.add_class(panel, "mono");
            tree.add_class(panel, "sample-panel");
            let mut rows = Vec::new();
            let mut row_nodes = Vec::new();
            for _ in 0..ROWS {
                let value = cx.signal(String::new());
                let node = tree
                    .insert(panel, Text::new(TextSource::Raw(String::new())))
                    .map_err(|e| e.to_string())?;
                let shown = value;
                tree.bind(&cx, node, "text", move |cx| {
                    PropValue::Text(TextSource::Raw(shown.get(cx)))
                })
                .map_err(|e| e.to_string())?;
                rows.push(value);
                row_nodes.push(node);
            }
            let touch = TouchUi::new(&mut tree, looks(labels)).map_err(|e| e.to_string())?;
            Ok(Self {
                tree,
                cx,
                rows,
                row_nodes,
                panel,
                touch,
                thick: false,
                shown: true,
            })
        }

        pub(super) fn set_viewport(&mut self, size: (u32, u32), scale: f32) {
            self.tree.set_viewport(size.0 as f32, size.1 as f32, scale);
        }

        pub(super) fn set_buttons(&mut self, labels: &[&str; 3]) {
            self.touch.set_buttons(&mut self.tree, looks(labels));
        }

        pub(super) fn panel_bottom(&self) -> u32 {
            self.tree
                .layout_rect(self.panel)
                .map_or(0, |r| (r.y + r.h).ceil().max(0.0) as u32)
        }

        pub(super) fn row_at(&self, at: Vec2) -> Option<usize> {
            self.row_nodes.iter().position(|node| {
                self.tree.layout_rect(*node).is_some_and(|r| {
                    at.x >= r.x && at.x <= r.x + r.w && at.y >= r.y && at.y <= r.y + r.h
                })
            })
        }

        /// Lets the glyphs land, for a test's frame.
        pub(super) fn settle(&mut self, _client: &Client) {
            self.tree.wait_fields();
        }

        #[allow(clippy::too_many_arguments)]
        pub(super) fn frame(
            &mut self,
            client: &mut Client,
            view: &TouchView,
            rows: &[String],
            shown: bool,
            ring: f32,
            force_prompt: bool,
            dt: f32,
        ) -> Result<(), String> {
            for (signal, row) in self.rows.iter().zip(rows) {
                signal.set(&mut self.cx, row.clone());
            }
            let thick = ring > 2.0;
            if thick != self.thick {
                self.thick = thick;
                if thick {
                    self.tree.add_class(self.touch.overlay(), "ring-5");
                } else {
                    self.tree.remove_class(self.touch.overlay(), "ring-5");
                }
            }
            // On the canvas path the tree draws nothing: the panel and the controls' screen
            // are put out of the layout.
            if shown != self.shown {
                self.shown = shown;
                let touch_root = self.tree.screen_root(self.touch.screen());
                for node in [Some(self.panel), touch_root].into_iter().flatten() {
                    if shown {
                        self.tree.remove_class(node, "off");
                    } else {
                        self.tree.add_class(node, "off");
                    }
                }
            }
            self.touch.force_prompt = force_prompt;
            let (w, h) = client.size();
            self.touch.update(&mut self.tree, view, w, h);
            client.update_ui(&mut self.tree, &mut self.cx, dt);
            Ok(())
        }
    }
}
