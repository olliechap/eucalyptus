//! Touch controls painted straight into the 2D canvas (KERN-48): the light path beside
//! `euc_ui`'s `TouchUi` for a game that draws nothing else with the UI.
//!
//! [`TouchCanvas`] paints an `euc_input` [`TouchView`] (`Input::touch_view`) into a
//! [`CanvasFrame`] as quads: each stick's ring and knob, each button's disc, ring and label in
//! the canvas's built-in 8×8 bitmap font, an aiming button's reach and aim while held, and the
//! "turn your phone" prompt. It looks like `TouchOverlay` with the default theme, skips buttons
//! the game hid (INPUT-20), and asks to turn only while touch is in use (UI-25).
//!
//! It needs nothing of `euc_ui`: no layout, no shaped text, no UI feature. A game that drives
//! its touch controls through it and never calls `Client::update_ui` links no UI tree, layout
//! or font shaping, which a browser build pays for in size.
//!
//! The view is in window pixels and the frame in canvas pixels: [`TouchCanvas::paint`] maps
//! one to the other through the frame's [`CanvasLayout`], so the controls land under the
//! fingers whatever the canvas's size and scale mode. A small canvas scaled up draws them in
//! its own large pixels. Circles are textures the painter adds to the canvas the first time a
//! size is drawn, and keeps.

use std::collections::BTreeMap;

use euc_input::{turn_to_landscape, TouchView};
use euc_math::Vec2;
use euc_renderer::{BitmapFont, Canvas2d, CanvasFrame, CanvasLayout, CanvasQuad, CanvasTexture};

/// How a button of the layout looks on the canvas: its label (in the built-in font's ASCII)
/// and whether the game aims with it (`Control::TouchAim`), so its drag is drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TouchCanvasLook {
    pub label: String,
    pub aims: bool,
}

impl TouchCanvasLook {
    /// A button that only presses.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            aims: false,
        }
    }

    /// A button whose drag aims.
    pub fn aiming(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            aims: true,
        }
    }
}

/// The painter's colours (linear RGBA) and sizes (window pixels before the UI scale). The
/// default matches `TouchOverlay` and the `.touch-turn` prompt in the default theme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchCanvasStyle {
    /// Rings and a knob at rest (`border-color`).
    pub ring: [f32; 4],
    /// A button at rest (`background`).
    pub rest: [f32; 4],
    /// A held knob or button, and its aim (`accent-color`).
    pub held: [f32; 4],
    /// Labels and the prompt's phone and text (`color`).
    pub label: [f32; 4],
    /// The prompt's background.
    pub prompt: [f32; 4],
    /// Ring width (`stroke-width`; 2 by default).
    pub ring_px: f32,
    /// Label height (`font-size`).
    pub font_px: f32,
}

/// An sRGB colour as linear RGBA.
fn srgb(hex: u32, alpha: f32) -> [f32; 4] {
    let c = |shift: u32| {
        let v = ((hex >> shift) & 0xff) as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    [c(16), c(8), c(0), alpha]
}

impl Default for TouchCanvasStyle {
    fn default() -> Self {
        Self {
            ring: srgb(0xffffff, 160.0 / 255.0),
            rest: srgb(0x1d2129, 128.0 / 255.0),
            held: srgb(0x4fa3ff, 1.0),
            label: srgb(0xe8eaf0, 1.0),
            prompt: srgb(0x0c0e12, 1.0),
            ring_px: 2.0,
            font_px: 16.0,
        }
    }
}

/// The share of a stick's radius its knob covers, as `TouchOverlay` draws it.
const KNOB: f32 = 0.42;
/// How far past its radius an aiming button's reach ring is drawn.
const AIM_REACH: f32 = 1.8;
/// The built-in font's glyph side.
const GLYPH: u32 = 8;
/// Circle textures kept before the painter starts again (a window resized many times).
const MAX_CIRCLES: usize = 32;

/// The prompt's text when the game sets none: the built-in font has ASCII only.
pub const TOUCH_CANVAS_TURN_TEXT: &str = "Turn your phone sideways";

/// Paints touch controls into a canvas frame (see the module docs).
pub struct TouchCanvas {
    canvas: Canvas2d,
    font: BitmapFont,
    /// Circle textures by (radius, ring width) in canvas pixels; the width is the radius for a
    /// filled disc.
    circles: BTreeMap<(u32, u32), CanvasTexture>,
    /// One look a button of the layout, in its order; a button with none has no label.
    pub buttons: Vec<TouchCanvasLook>,
    pub style: TouchCanvasStyle,
    /// The game plays in landscape: the prompt shows while the window is upright and touch is
    /// in use.
    pub landscape: bool,
    /// Asks to turn while upright even when touch is not in use.
    pub force_prompt: bool,
    /// The prompt's words, in the built-in font's ASCII.
    pub prompt_text: String,
}

impl TouchCanvas {
    /// A painter for `canvas`, with the built-in font, labelled by `buttons`.
    pub fn new(canvas: &Canvas2d, buttons: Vec<TouchCanvasLook>) -> Result<Self, String> {
        Ok(Self {
            canvas: canvas.clone(),
            font: BitmapFont::debug(canvas)?,
            circles: BTreeMap::new(),
            buttons,
            style: TouchCanvasStyle::default(),
            landscape: true,
            force_prompt: false,
            prompt_text: TOUCH_CANVAS_TURN_TEXT.into(),
        })
    }

    /// Relabels the buttons, for a mode that changes what they do.
    pub fn set_buttons(&mut self, buttons: Vec<TouchCanvasLook>) {
        self.buttons = buttons;
    }

    /// Whether the prompt shows for `view` in a `width` by `height` window: the game wants
    /// landscape, the window is upright, and touch is in use or the game forces it.
    pub fn prompt_shown(&self, view: &TouchView, width: u32, height: u32) -> bool {
        self.landscape && (view.shown || self.force_prompt) && turn_to_landscape(width, height)
    }

    /// Paints `view` for a `width` by `height` window (`Client::size`) into `frame`, at UI
    /// scale `scale` (`Client::ui_scale`): the prompt over the whole canvas while it shows,
    /// else the controls while the view is `shown`. The quads go on the frame's HUD, which
    /// starts here if the game has not started it. Call it after the game's own quads.
    pub fn paint(
        &mut self,
        frame: &mut CanvasFrame,
        view: &TouchView,
        window: (u32, u32),
        scale: f32,
    ) -> Result<(), String> {
        let prompt = self.prompt_shown(view, window.0, window.1);
        if !prompt && !view.shown {
            return Ok(());
        }
        // Sizes left from earlier scales go before any quad of this frame is pushed: a texture
        // removed mid-frame would leave this frame's quads pointing at nothing.
        if self.circles.len() >= MAX_CIRCLES {
            for (_, t) in std::mem::take(&mut self.circles) {
                self.canvas.remove_texture(t);
            }
        }
        if frame.hud_from.is_none() {
            frame.begin_hud();
        }
        let map = Mapping::new(frame, window);
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        if prompt {
            return self.paint_prompt(frame, map, scale);
        }
        let s = self.style;
        let line = map.len(s.ring_px * scale).max(1.0);
        for stick in &view.sticks {
            let r = map.len(stick.radius_px.max(1.0));
            self.ring(frame, map.at(stick.base), r, line, s.ring)?;
            let knob = if stick.active { s.held } else { s.ring };
            self.disc(frame, map.at(stick.knob), r * KNOB, knob)?;
        }
        let text = self.text_scale(map.len(s.font_px * scale));
        for (i, button) in view.buttons.iter().enumerate() {
            if button.hidden {
                continue;
            }
            let center = map.at(button.center);
            let r = map.len(button.radius_px.max(1.0));
            let look = self.buttons.get(i).cloned();
            if look.as_ref().is_some_and(|l| l.aims) && button.pressed {
                self.ring(frame, center, r * AIM_REACH, line, s.ring)?;
                if button.aim != Vec2::ZERO {
                    let to = Vec2::new(
                        center.x + button.aim.x * r * AIM_REACH,
                        center.y - button.aim.y * r * AIM_REACH,
                    );
                    self.dots(frame, center, to, line, s.held)?;
                    self.disc(frame, to, r * 0.3, s.held)?;
                }
            }
            let fill = if button.pressed { s.held } else { s.rest };
            self.disc(frame, center, r, fill)?;
            self.ring(frame, center, r, line, s.ring)?;
            if let Some(look) = look.filter(|l| !l.label.is_empty()) {
                self.label(frame, &look.label, center, text, s.label);
            }
        }
        Ok(())
    }

    /// The prompt: the canvas covered, a phone, the quarter turn's arrow and the words.
    fn paint_prompt(
        &mut self,
        frame: &mut CanvasFrame,
        map: Mapping,
        scale: f32,
    ) -> Result<(), String> {
        let s = self.style;
        let (cw, ch) = (frame.width as f32, frame.height as f32);
        if let Some(solid) = self.font.solid {
            frame.push(
                CanvasQuad::new(self.font.texture, solid, [0, 0])
                    .sized([frame.width, frame.height])
                    .tinted(s.prompt),
            );
        }
        let side = cw.min(ch) * 0.5;
        let centre = Vec2::new(cw * 0.5, ch * 0.42);
        let line = map.len(3.0 * scale).max(1.0);
        // The phone: an upright outline.
        let (w, h) = (side * 0.34, side * 0.6);
        let (x0, y0) = (centre.x - w * 0.5, centre.y - h * 0.5);
        for (x, y, rw, rh) in [
            (x0, y0, w, line),
            (x0, y0 + h - line, w, line),
            (x0, y0, line, h),
            (x0 + w - line, y0, line, h),
        ] {
            self.rect(frame, x, y, rw, rh, s.label);
        }
        // The turn: an arc clockwise from about one o'clock, with a dot for its head.
        let radius = side * 0.44;
        let (start, sweep) = (0.15 * std::f32::consts::PI, 0.4 * std::f32::consts::PI);
        let steps = ((radius * sweep) / line).ceil().clamp(2.0, 256.0) as u32;
        for i in 0..=steps {
            let a = start + sweep * i as f32 / steps as f32;
            let p = Vec2::new(centre.x + radius * a.sin(), centre.y - radius * a.cos());
            self.disc(frame, p, line * 0.5, s.held)?;
        }
        let end = start + sweep;
        let tip = Vec2::new(centre.x + radius * end.sin(), centre.y - radius * end.cos());
        self.disc(frame, tip, line * 1.5, s.held)?;
        // The words, as large as fit.
        let words = self.prompt_text.clone();
        let wanted = self.text_scale(map.len(22.0 * scale));
        let width = self.font.width(&words).max(1) as f32;
        let fits = ((cw * 0.9) / width).floor().max(1.0) as u32;
        let text = wanted.min(fits).max(1);
        let below = Vec2::new(
            centre.x,
            centre.y + side * 0.5 + (GLYPH * text) as f32 * 0.5,
        );
        self.label(frame, &words, below, text, s.label);
        Ok(())
    }

    /// The whole-number scale of the 8 pixel font nearest `px` canvas pixels.
    fn text_scale(&self, px: f32) -> u32 {
        (px / GLYPH as f32).round().clamp(1.0, 64.0) as u32
    }

    /// `text` centred on `center`, in the built-in font at `scale` canvas pixels a font pixel.
    fn label(&self, frame: &mut CanvasFrame, text: &str, center: Vec2, scale: u32, tint: [f32; 4]) {
        let [w, h] = self.font.size(text);
        let x0 = (center.x - (w * scale) as f32 * 0.5).round() as i32;
        let y0 = (center.y - (h * scale) as f32 * 0.5).round() as i32;
        let k = scale as i32;
        for mut q in self.font.quads(text, 0, 0, tint) {
            q.dst = [x0 + q.dst[0] * k, y0 + q.dst[1] * k];
            q.size = [q.size[0] * scale, q.size[1] * scale];
            frame.push(q);
        }
    }

    /// A solid rectangle, from the font's solid cell.
    fn rect(&self, frame: &mut CanvasFrame, x: f32, y: f32, w: f32, h: f32, tint: [f32; 4]) {
        if let Some(solid) = self.font.solid {
            frame.push(
                CanvasQuad::new(
                    self.font.texture,
                    solid,
                    [x.round() as i32, y.round() as i32],
                )
                .sized([w.round().max(1.0) as u32, h.round().max(1.0) as u32])
                .tinted(tint),
            );
        }
    }

    /// Dots from `from` to `to`, `width` apart: a line.
    fn dots(
        &mut self,
        frame: &mut CanvasFrame,
        from: Vec2,
        to: Vec2,
        width: f32,
        tint: [f32; 4],
    ) -> Result<(), String> {
        let steps = ((to - from).length() / width.max(1.0))
            .ceil()
            .clamp(1.0, 256.0) as u32;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            self.disc(frame, from + (to - from) * t, width * 0.5, tint)?;
        }
        Ok(())
    }

    fn disc(
        &mut self,
        frame: &mut CanvasFrame,
        center: Vec2,
        radius: f32,
        tint: [f32; 4],
    ) -> Result<(), String> {
        self.ring(frame, center, radius, radius, tint)
    }

    /// A ring `width` wide inside `radius` (a disc when `width` reaches the centre).
    fn ring(
        &mut self,
        frame: &mut CanvasFrame,
        center: Vec2,
        radius: f32,
        width: f32,
        tint: [f32; 4],
    ) -> Result<(), String> {
        let r = radius.round().clamp(1.0, 2048.0) as u32;
        let w = (width.round() as u32).clamp(1, r);
        let texture = self.circle(r, w)?;
        let side = 2 * r + 2;
        let half = side as f32 * 0.5;
        frame.push(
            CanvasQuad::new(
                texture,
                [0, 0, side, side],
                [
                    (center.x - half).round() as i32,
                    (center.y - half).round() as i32,
                ],
            )
            .tinted(tint),
        );
        Ok(())
    }

    /// The texture of a ring of radius `r` and width `w`, made the first time it is drawn.
    fn circle(&mut self, r: u32, w: u32) -> Result<CanvasTexture, String> {
        if let Some(t) = self.circles.get(&(r, w)) {
            return Ok(*t);
        }
        let side = 2 * r + 2;
        let t = self.canvas.add_texture(side, side, circle_rgba(r, w))?;
        self.circles.insert((r, w), t);
        Ok(t)
    }
}

/// White, with alpha the coverage of a ring of radius `r` and width `w` centred in a square
/// of side `2r + 2`, one texel of smoothing at each edge.
fn circle_rgba(r: u32, w: u32) -> Vec<u8> {
    let side = 2 * r + 2;
    let c = side as f32 * 0.5;
    let (outer, inner) = (r as f32, r as f32 - w as f32);
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let d = Vec2::new(x as f32 + 0.5 - c, y as f32 + 0.5 - c).length();
            let out = (outer + 0.5 - d).clamp(0.0, 1.0);
            let hole = if inner <= 0.0 {
                1.0
            } else {
                (d - inner + 0.5).clamp(0.0, 1.0)
            };
            rgba.extend_from_slice(&[255, 255, 255, (out * hole * 255.0).round() as u8]);
        }
    }
    rgba
}

/// Window pixels to canvas pixels for a frame shown in a window.
#[derive(Clone, Copy, Debug)]
struct Mapping {
    origin: Vec2,
    /// Canvas pixels a window pixel, across and down.
    per: Vec2,
}

impl Mapping {
    fn new(frame: &CanvasFrame, window: (u32, u32)) -> Self {
        let [vx, vy, vw, vh] = CanvasLayout::of(frame).viewport(window.0, window.1);
        Self {
            origin: Vec2::new(vx, vy),
            per: Vec2::new(
                frame.width.max(1) as f32 / vw.max(1.0),
                frame.height.max(1) as f32 / vh.max(1.0),
            ),
        }
    }

    fn at(self, p: Vec2) -> Vec2 {
        Vec2::new(
            (p.x - self.origin.x) * self.per.x,
            (p.y - self.origin.y) * self.per.y,
        )
    }

    /// A length across, in canvas pixels.
    fn len(self, px: f32) -> f32 {
        px * self.per.x
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_input::{TouchButtonView, TouchStickView};
    use euc_renderer::CanvasScale;

    fn view(shown: bool, pressed: bool, aim: Vec2, hidden: bool) -> TouchView {
        TouchView {
            shown,
            sticks: vec![TouchStickView {
                base: Vec2::new(200.0, 500.0),
                knob: Vec2::new(280.0, 500.0),
                radius_px: 100.0,
                active: true,
                ..TouchStickView::default()
            }],
            buttons: vec![TouchButtonView {
                center: Vec2::new(1000.0, 560.0),
                radius_px: 60.0,
                pressed,
                aim,
                hidden,
            }],
        }
    }

    /// A 640 by 360 canvas filling a 1280 by 720 window: two window pixels a canvas pixel.
    fn frame() -> CanvasFrame {
        let mut frame = CanvasFrame::new(640, 360);
        frame.scale = CanvasScale::Integer;
        frame
    }

    fn painter(looks: Vec<TouchCanvasLook>) -> TouchCanvas {
        TouchCanvas::new(&Canvas2d::default(), looks).unwrap()
    }

    /// The canvas-pixel centres of the frame's circle quads, with their side.
    fn circles(p: &TouchCanvas, frame: &CanvasFrame) -> Vec<([i32; 2], u32)> {
        frame
            .quads
            .iter()
            .filter(|q| q.texture != p.font.texture)
            .map(|q| {
                let h = q.size[0] as i32 / 2;
                ([q.dst[0] + h, q.dst[1] + h], q.size[0])
            })
            .collect()
    }

    #[test]
    fn the_controls_land_under_the_fingers_and_only_while_shown() {
        let mut p = painter(vec![TouchCanvasLook::aiming("A")]);
        let mut f = frame();
        p.paint(
            &mut f,
            &view(false, false, Vec2::ZERO, false),
            (1280, 720),
            1.0,
        )
        .unwrap();
        assert!(
            f.quads.is_empty() && f.hud_from.is_none(),
            "hidden: nothing"
        );

        p.paint(
            &mut f,
            &view(true, false, Vec2::ZERO, false),
            (1280, 720),
            1.0,
        )
        .unwrap();
        assert_eq!(f.hud_from, Some(0), "on the HUD");
        let drawn = circles(&p, &f);
        // The stick's ring at (100, 250) with radius 50: a side of 102.
        assert!(drawn.contains(&([100, 250], 102)), "{drawn:?}");
        // The button at (500, 280), radius 30: its disc and ring.
        assert_eq!(drawn.iter().filter(|c| c.0 == [500, 280]).count(), 2);
        // Its label: one glyph quad, from the font, two canvas pixels a font pixel (16 px).
        let glyphs: Vec<_> = f
            .quads
            .iter()
            .filter(|q| q.texture == p.font.texture)
            .collect();
        assert_eq!(glyphs.len(), 1);
        assert_eq!(glyphs[0].size, [8, 8]);

        // Held and aimed up: the reach ring and the aim's dot above it.
        let mut f = frame();
        p.paint(
            &mut f,
            &view(true, true, Vec2::new(0.0, 1.0), false),
            (1280, 720),
            1.0,
        )
        .unwrap();
        let drawn = circles(&p, &f);
        assert!(drawn.iter().any(|c| c.0 == [500, 280] && c.1 == 2 * 54 + 2));
        assert!(drawn.iter().any(|c| c.0 == [500, 226]), "{drawn:?}");
    }

    #[test]
    fn a_hidden_button_is_not_drawn_and_labels_change_in_place() {
        let mut p = painter(vec![TouchCanvasLook::new("A")]);
        let mut f = frame();
        p.paint(
            &mut f,
            &view(true, false, Vec2::ZERO, true),
            (1280, 720),
            1.0,
        )
        .unwrap();
        assert!(!circles(&p, &f).iter().any(|c| c.0 == [500, 280]));
        assert!(!f.quads.iter().any(|q| q.texture == p.font.texture));

        p.set_buttons(vec![TouchCanvasLook::new("OK")]);
        let mut f = frame();
        p.paint(
            &mut f,
            &view(true, false, Vec2::ZERO, false),
            (1280, 720),
            1.0,
        )
        .unwrap();
        assert_eq!(
            f.quads
                .iter()
                .filter(|q| q.texture == p.font.texture)
                .count(),
            2
        );
    }

    #[test]
    fn the_prompt_asks_only_while_touch_is_in_use() {
        let mut p = painter(Vec::new());
        // A narrow desktop window: no prompt.
        let mut f = frame();
        p.paint(
            &mut f,
            &view(false, false, Vec2::ZERO, false),
            (720, 1280),
            1.0,
        )
        .unwrap();
        assert!(f.quads.is_empty());
        // A phone held upright: the prompt covers the canvas, and no controls draw.
        p.paint(
            &mut f,
            &view(true, false, Vec2::ZERO, false),
            (720, 1280),
            1.0,
        )
        .unwrap();
        assert_eq!(f.quads[0].size, [640, 360], "the background");
        assert!(p.prompt_shown(&view(true, false, Vec2::ZERO, false), 720, 1280));
        let words = p.prompt_text.chars().filter(|c| *c != ' ').count();
        let glyphs = f
            .quads
            .iter()
            .filter(|q| q.texture == p.font.texture && q.size[0] == q.size[1])
            .count();
        assert!(glyphs >= words, "{glyphs} glyphs for {words} letters");
        // Forced, it asks with no touch.
        p.force_prompt = true;
        assert!(p.prompt_shown(&view(false, false, Vec2::ZERO, false), 720, 1280));
        p.landscape = false;
        assert!(!p.prompt_shown(&view(true, false, Vec2::ZERO, false), 720, 1280));
    }

    #[test]
    fn circles_are_made_once_a_size() {
        let mut p = painter(Vec::new());
        for _ in 0..3 {
            let mut f = frame();
            p.paint(
                &mut f,
                &view(true, false, Vec2::ZERO, false),
                (1280, 720),
                1.0,
            )
            .unwrap();
        }
        // The stick's ring and knob, the button's disc and ring.
        assert_eq!(p.circles.len(), 4);
        let rgba = circle_rgba(4, 4);
        let side = 10;
        assert_eq!(
            rgba[((5 * side + 5) * 4 + 3) as usize],
            255,
            "filled centre"
        );
        assert_eq!(rgba[3], 0, "clear corner");
        let ring = circle_rgba(8, 2);
        assert_eq!(ring[((9 * 18 + 9) * 4 + 3) as usize], 0, "a ring's hole");
    }

    #[test]
    fn the_painter_needs_no_ui() {
        // The light path must not reach into euc_ui: a game that paints with it links none.
        let source = include_str!("touch_canvas.rs");
        let code = source.split("#[cfg(test)]").next().unwrap();
        for path in [concat!("euc", "_ui::"), concat!("euc", "_ui_core::")] {
            assert!(!code.contains(path), "{path}");
        }
    }
}
