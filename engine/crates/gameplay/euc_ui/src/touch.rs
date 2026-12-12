//! Drawn touch controls (UI-23): the floating sticks and buttons of `euc_input`'s touch layout
//! (INPUT-19) and a "turn your phone" prompt, as widgets.
//!
//! - [`TouchOverlay`] paints a [`TouchView`] (`euc_input::ActionMap::touch_view`, or
//!   `euc_client`'s `Input::touch_view`): each stick's base ring and knob, each button's disc
//!   with its label, pressed in the accent colour, and, for a button the game aims with, the
//!   aim's reach and where it points. It draws nothing while the view is not `shown`, so a mouse
//!   player never sees it (`input.touch_controls`), and no button the game hid (INPUT-20). Its
//!   `buttons` property relabels the buttons in place (UI-24).
//! - [`TurnPhoneIcon`] draws an upright phone and the quarter turn that lays it down.
//! - [`TouchUi`] puts both on a HUD screen of their own and updates them each frame: the
//!   controls from the view, and the prompt while the game wants landscape,
//!   `euc_input::turn_to_landscape` says the window is upright and touch is in use (the view is
//!   `shown`), or the game forces it ([`TouchUi::force_prompt`], UI-25).
//!   [`TouchUi::set_buttons`] relabels the buttons, for a mode that changes what they do.
//! - [`thumb_layout`] lays out a [`TouchLayout`] for two thumbs from a [`ThumbLayout`]: a
//!   stick over the left half and buttons in an arc in the bottom right corner.
//!
//! Positions are the view's, in window pixels; the tree's viewport is the window's size in
//! pixels, as `euc_client` keeps it. Sizes in a [`ThumbLayout`] are multiplied by its `scale`.
//!
//! Style (the default theme): `TouchOverlay` uses `border-color` for rings and `stroke-width`
//! for their width (UI-26; unset or 0 is 2, times the scale), `background` for a button at
//! rest, `accent-color` for a held knob or button and its aim, `color` and `font-size` for
//! labels; the prompt is the `.touch-turn` panel.
//!
//! A game that draws nothing else with the UI can paint the same controls straight into its 2D
//! canvas instead, with no UI linked: `euc_client`'s `TouchCanvas` (KERN-48).

use std::any::Any;

use euc_input::{turn_to_landscape, TouchButton, TouchLayout, TouchRect, TouchStick, TouchView};
use euc_math::Vec2;

use crate::hud_data::HudData;
use crate::{
    A11yRole, DrawCmd, PaintCx, Panel, PropValue, Rect, ScreenId, ScreenLayer, StringTable, Text,
    TextAlign, TextSource, UiError, UiNodeId, UiTree, Widget,
};

macro_rules! any_impl {
    () => {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
    };
}

/// The string ids the touch widgets use, with their English text.
pub const TOUCH_STRINGS: [(&str, &str); 1] = [("touch.turn_phone", "Turn your phone sideways")];

/// Adds [`TOUCH_STRINGS`] to a string table, a game's own or a new one, before it is added to
/// a tree. A game that words them its own way inserts its text after.
pub fn add_touch_strings(table: &mut StringTable) -> Result<(), UiError> {
    for (id, text) in TOUCH_STRINGS {
        table.insert(id, text)?;
    }
    Ok(())
}

pub use crate::hud_data::TouchButtonLook;

/// The share of a stick's radius its knob covers.
const KNOB: f32 = 0.42;
/// How far past its radius an aiming button's reach ring is drawn.
const AIM_REACH: f32 = 1.8;

/// The ring width, before the scale, when the style sets no `stroke-width`.
const RING: f32 = 2.0;

/// Paints a [`TouchView`] over the whole screen. Properties: `view` ([`HudData::Touch`]) and
/// `buttons` ([`HudData::TouchButtons`], UI-24).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TouchOverlay {
    pub view: TouchView,
    /// One look a button of the layout, in its order; a button with none has no label.
    pub buttons: Vec<TouchButtonLook>,
}

impl TouchOverlay {
    pub fn new(buttons: Vec<TouchButtonLook>) -> Self {
        Self {
            view: TouchView::default(),
            buttons,
        }
    }
}

/// The screen position of `v` (up and right positive) `reach` pixels from `center`.
fn toward(center: Vec2, v: Vec2, reach: f32) -> (f32, f32) {
    (center.x + v.x * reach, center.y - v.y * reach)
}

impl Widget for TouchOverlay {
    fn type_name(&self) -> &'static str {
        "TouchOverlay"
    }
    fn paint(&self, cx: &mut PaintCx) {
        if !self.view.shown {
            return;
        }
        let s = cx.style;
        let fade = |c: crate::Color| c.with_alpha(c.a * s.opacity);
        let (ring, rest, held, label) = (
            fade(s.border_color),
            fade(s.background),
            fade(s.accent),
            fade(s.color),
        );
        let width = if s.stroke_width > 0.0 {
            s.stroke_width
        } else {
            RING
        };
        let line = (width * cx.scale).max(1.0);
        for stick in &self.view.sticks {
            let r = stick.radius_px.max(1.0);
            cx.list.push(DrawCmd::Circle {
                center: (stick.base.x, stick.base.y),
                radius: r,
                color: ring,
                stroke: line,
            });
            cx.list.push(DrawCmd::Circle {
                center: (stick.knob.x, stick.knob.y),
                radius: r * KNOB,
                color: if stick.active { held } else { ring },
                stroke: 0.0,
            });
        }
        let size = s.font_size * cx.scale;
        for (i, button) in self.view.buttons.iter().enumerate() {
            if button.hidden {
                continue;
            }
            let r = button.radius_px.max(1.0);
            let center = (button.center.x, button.center.y);
            let look = self.buttons.get(i);
            let aims = look.is_some_and(|l| l.aims);
            if aims && button.pressed {
                cx.list.push(DrawCmd::Circle {
                    center,
                    radius: r * AIM_REACH,
                    color: ring,
                    stroke: line,
                });
                if button.aim != Vec2::ZERO {
                    let to = toward(button.center, button.aim, r * AIM_REACH);
                    cx.list.push(DrawCmd::Line {
                        from: center,
                        to,
                        width: line * 2.0,
                        color: held,
                    });
                    cx.list.push(DrawCmd::Circle {
                        center: to,
                        radius: r * 0.3,
                        color: held,
                        stroke: 0.0,
                    });
                }
            }
            cx.list.push(DrawCmd::Circle {
                center,
                radius: r,
                color: if button.pressed { held } else { rest },
                stroke: 0.0,
            });
            cx.list.push(DrawCmd::Circle {
                center,
                radius: r,
                color: ring,
                stroke: line,
            });
            if let Some(look) = look {
                let text = look.label.resolve(cx.strings);
                if !text.is_empty() {
                    let area = Rect::new(center.0 - r, center.1 - r, r * 2.0, r * 2.0);
                    cx.text_px(&text, area, TextAlign::Center, false, label, size);
                }
            }
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("view", PropValue::Hud(HudData::Touch(view))) => self.view = view,
            ("buttons", PropValue::Hud(HudData::TouchButtons(buttons))) => self.buttons = buttons,
            _ => {}
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    any_impl!();
}

/// An upright phone and the quarter turn that lays it down, in `color`, with the turn's arrow
/// in `accent-color`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnPhoneIcon;

impl Widget for TurnPhoneIcon {
    fn type_name(&self) -> &'static str {
        "TurnPhoneIcon"
    }
    fn paint(&self, cx: &mut PaintCx) {
        let area = cx.content;
        let s = cx.style;
        let (x0, y0) = area.center();
        let side = area.w.min(area.h);
        let line = (3.0 * cx.scale).max(1.0);
        let (w, h) = (side * 0.34, side * 0.6);
        let phone = Rect::new(x0 - w * 0.5, y0 - h * 0.5, w, h);
        cx.list.push(DrawCmd::RoundedRect {
            rect: phone,
            radius: w * 0.16,
            color: crate::Color::TRANSPARENT,
            border_width: line,
            border_color: s.color.with_alpha(s.color.a * s.opacity),
        });
        let accent = s.accent.with_alpha(s.accent.a * s.opacity);
        let radius = side * 0.44;
        let start = 0.15 * std::f32::consts::PI;
        let sweep = 0.4 * std::f32::consts::PI;
        cx.list.push(DrawCmd::Arc {
            center: (x0, y0),
            radius,
            width: line,
            start,
            sweep,
            color: accent,
        });
        // The arrow's head at the end of the turn, clockwise from 12 o'clock.
        let end = start + sweep;
        let tip = (x0 + radius * end.sin(), y0 - radius * end.cos());
        let back = end - 0.12 * std::f32::consts::PI;
        let head = side * 0.08;
        for spread in [-1.0f32, 1.0] {
            let r = radius + spread * head;
            cx.list.push(DrawCmd::Line {
                from: tip,
                to: (x0 + r * back.sin(), y0 - r * back.cos()),
                width: line,
                color: accent,
            });
        }
    }
    fn role(&self) -> A11yRole {
        A11yRole::Image
    }
    any_impl!();
}

/// The class of the prompt's panel.
pub const TURN_PROMPT_CLASS: &str = "touch-turn";

/// The touch controls and the "turn your phone" prompt on a HUD screen of their own.
pub struct TouchUi {
    screen: ScreenId,
    overlay: UiNodeId,
    prompt: UiNodeId,
    /// The game plays in landscape: the prompt shows while the window is upright and touch is
    /// in use.
    pub landscape: bool,
    /// Asks to turn while the window is upright even when touch is not in use (the view is not
    /// `shown`), for a game that cannot be played upright at all. Off by default, so a narrow
    /// desktop window is never asked to turn (UI-25).
    pub force_prompt: bool,
    prompt_shown: Option<bool>,
}

impl TouchUi {
    /// Pushes the screen with the overlay (labelled by `buttons`) and the prompt (hidden). A
    /// tree with no string tables yet gets one in English with [`TOUCH_STRINGS`]; a game with
    /// its own tables puts them in with [`add_touch_strings`].
    pub fn new(ui: &mut UiTree, buttons: Vec<TouchButtonLook>) -> Result<Self, UiError> {
        if ui.strings().locales().next().is_none() {
            let mut table = StringTable::new("en");
            add_touch_strings(&mut table)?;
            ui.strings_mut().add(table);
        }
        let (screen, root) = ui.push_screen(ScreenLayer::Hud);
        let overlay = ui.insert(root, TouchOverlay::new(buttons))?;
        let prompt = ui.insert(root, Panel)?;
        ui.add_class(prompt, TURN_PROMPT_CLASS);
        ui.insert(prompt, TurnPhoneIcon)?;
        ui.insert(prompt, Text::new(TextSource::key("touch.turn_phone")))?;
        let mut touch = Self {
            screen,
            overlay,
            prompt,
            landscape: true,
            force_prompt: false,
            prompt_shown: None,
        };
        touch.show_prompt(ui, false);
        Ok(touch)
    }

    /// The screen the controls are on.
    pub fn screen(&self) -> ScreenId {
        self.screen
    }

    /// The overlay's node.
    pub fn overlay(&self) -> UiNodeId {
        self.overlay
    }

    /// The prompt's panel.
    pub fn prompt(&self) -> UiNodeId {
        self.prompt
    }

    /// Whether the prompt shows: the game wants landscape, the window is upright, and touch
    /// is in use or the game forces the prompt.
    pub fn prompt_shown(&self) -> bool {
        self.prompt_shown == Some(true)
    }

    /// Relabels the buttons in place (UI-24), for a mode that changes what they do: one look
    /// a button of the layout, in its order. The screen stays; hide a button with
    /// `ActionMap::set_touch_button_hidden` (`Input::set_touch_button_hidden` in a client).
    pub fn set_buttons(&mut self, ui: &mut UiTree, buttons: Vec<TouchButtonLook>) {
        ui.set_prop(
            self.overlay,
            "buttons",
            PropValue::Hud(HudData::TouchButtons(buttons)),
        );
    }

    /// One frame: the controls as `view` has them, and the prompt for a `width` by `height`
    /// window. While the prompt shows the controls are not drawn.
    pub fn update(&mut self, ui: &mut UiTree, view: &TouchView, width: u32, height: u32) {
        let upright =
            self.landscape && (view.shown || self.force_prompt) && turn_to_landscape(width, height);
        self.show_prompt(ui, upright);
        let mut view = view.clone();
        view.shown &= !upright;
        ui.set_prop(self.overlay, "view", PropValue::Hud(HudData::Touch(view)));
    }

    fn show_prompt(&mut self, ui: &mut UiTree, shown: bool) {
        if self.prompt_shown != Some(shown) {
            ui.set_style(self.prompt, "display", if shown { "flex" } else { "none" });
            self.prompt_shown = Some(shown);
        }
    }

    /// Takes the screen away.
    pub fn remove(self, ui: &mut UiTree) {
        ui.pop_screen(self.screen);
    }
}

/// A two-thumb layout's sizes, in UI pixels before `scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbLayout {
    /// How many buttons, at most 8. The first sits in the corner, up to three on an arc around
    /// it and the rest on a second arc outside that.
    pub buttons: u8,
    /// The stick's full push.
    pub stick_radius: f32,
    pub stick_dead_zone: f32,
    /// The corner button's radius; the others are three quarters of it.
    pub button_radius: f32,
    /// The share of a button's radius a drag passes before it aims.
    pub button_dead_zone: f32,
    /// From the window's edges to the controls.
    pub margin: f32,
    /// The UI scale (`ui.scale` times the display's scale).
    pub scale: f32,
}

impl Default for ThumbLayout {
    fn default() -> Self {
        Self {
            buttons: 3,
            stick_radius: 64.0,
            stick_dead_zone: 0.15,
            button_radius: 40.0,
            button_dead_zone: 0.3,
            margin: 24.0,
            scale: 1.0,
        }
    }
}

/// Lays out one stick and `desc.buttons` buttons for a `width` by `height` window, in window
/// pixels: the stick's region is the left half below the top third, the first button sits in
/// the bottom right corner and the others on quarter arcs around it, from its left to above
/// it. Call it again when the window resizes. A window too small for the controls gets them
/// overlapping; the game picks fewer buttons or a smaller scale there.
pub fn thumb_layout(desc: &ThumbLayout, width: u32, height: u32) -> TouchLayout {
    let (w, h) = (width as f32, height as f32);
    let k = if desc.scale.is_finite() && desc.scale > 0.0 {
        desc.scale
    } else {
        1.0
    };
    let margin = desc.margin * k;
    let stick = TouchStick {
        region: TouchRect::new(Vec2::new(0.0, h / 3.0), Vec2::new(w * 0.5, h)),
        radius_px: desc.stick_radius * k,
        dead_zone: desc.stick_dead_zone,
    };
    let big = desc.button_radius * k;
    let small = big * 0.75;
    let corner = Vec2::new(w - margin - big, h - margin - big);
    let count = usize::from(desc.buttons.min(8));
    let mut buttons = Vec::with_capacity(count);
    if count > 0 {
        buttons.push(TouchButton {
            center: corner,
            radius_px: big,
            dead_zone: desc.button_dead_zone,
        });
    }
    // The others on quarter arcs around the corner button: up to three on the inner arc, the
    // rest on an outer one, each arc far enough out that its neighbours do not touch.
    let others = count.saturating_sub(1);
    let gap = margin * 0.5;
    let mut reach = big + small + gap;
    let mut placed = 0;
    for ring_size in [3usize, 4] {
        let n = (others - placed).min(ring_size);
        if n == 0 {
            break;
        }
        let step = std::f32::consts::FRAC_PI_2 / (ring_size - 1) as f32;
        let chord = (small * 2.0 + gap) / (2.0 * (step * 0.5).sin());
        reach = reach.max(chord);
        for i in 0..n {
            // From the left (pi) to straight up (pi / 2); one button alone sits between.
            let angle = if n == 1 {
                std::f32::consts::PI * 0.75
            } else {
                std::f32::consts::PI - std::f32::consts::FRAC_PI_2 * i as f32 / (n - 1) as f32
            };
            buttons.push(TouchButton {
                center: Vec2::new(
                    corner.x + reach * angle.cos(),
                    corner.y - reach * angle.sin(),
                ),
                radius_px: small,
                dead_zone: desc.button_dead_zone,
            });
        }
        placed += n;
        reach += small * 2.0 + gap;
    }
    TouchLayout {
        sticks: vec![stick],
        buttons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Canvas, ReactiveCx, UiFrameInput, UiRootDesc};
    use euc_input::{TouchButtonView, TouchStickView};

    fn tree(w: f32, h: f32) -> UiTree {
        UiTree::new(UiRootDesc {
            width: w,
            height: h,
            scale: 1.0,
        })
    }

    fn view(shown: bool, pressed: bool, aim: Vec2) -> TouchView {
        TouchView {
            shown,
            sticks: vec![TouchStickView {
                base: Vec2::new(100.0, 250.0),
                knob: Vec2::new(140.0, 250.0),
                radius_px: 50.0,
                active: true,
                value: Vec2::new(0.8, 0.0),
                facing: Vec2::new(1.0, 0.0),
                tap: None,
            }],
            buttons: vec![TouchButtonView {
                center: Vec2::new(520.0, 280.0),
                radius_px: 30.0,
                pressed,
                aim,
                hidden: false,
            }],
        }
    }

    fn circles(ui: &UiTree) -> Vec<((f32, f32), f32, f32)> {
        ui.draw_list()
            .cmds
            .iter()
            .filter_map(|c| match c {
                DrawCmd::Circle {
                    center,
                    radius,
                    stroke,
                    ..
                } => Some((*center, *radius, *stroke)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_overlay_draws_the_view_only_while_shown() {
        let mut ui = tree(640.0, 360.0);
        let mut cx = ReactiveCx::new();
        let mut touch = TouchUi::new(
            &mut ui,
            vec![TouchButtonLook::aiming(TextSource::Raw("A".into()))],
        )
        .unwrap();
        touch.update(&mut ui, &view(false, false, Vec2::ZERO), 640, 360);
        ui.update(&mut cx, &UiFrameInput::default());
        assert!(circles(&ui).is_empty(), "hidden: nothing drawn");

        touch.update(&mut ui, &view(true, false, Vec2::ZERO), 640, 360);
        ui.update(&mut cx, &UiFrameInput::default());
        let drawn = circles(&ui);
        assert!(drawn.contains(&((100.0, 250.0), 50.0, 2.0)), "{drawn:?}");
        assert!(
            drawn.contains(&((140.0, 250.0), 50.0 * KNOB, 0.0)),
            "the knob"
        );
        assert!(drawn.contains(&((520.0, 280.0), 30.0, 0.0)), "the button");
        assert!(
            !drawn.iter().any(|c| c.1 == 30.0 * AIM_REACH),
            "no reach before a press"
        );

        // Held and dragged up: the reach ring and the aim's dot above the button.
        touch.update(&mut ui, &view(true, true, Vec2::new(0.0, 1.0)), 640, 360);
        ui.update(&mut cx, &UiFrameInput::default());
        let drawn = circles(&ui);
        assert!(drawn.iter().any(|c| c.1 == 30.0 * AIM_REACH));
        assert!(drawn.contains(&((520.0, 280.0 - 30.0 * AIM_REACH), 9.0, 0.0)));
        assert!(!touch.prompt_shown());
    }

    #[test]
    fn a_button_that_does_not_aim_draws_no_aim() {
        let mut ui = tree(640.0, 360.0);
        let mut cx = ReactiveCx::new();
        let mut touch = TouchUi::new(
            &mut ui,
            vec![TouchButtonLook::new(TextSource::Raw("B".into()))],
        )
        .unwrap();
        touch.update(&mut ui, &view(true, true, Vec2::new(1.0, 0.0)), 640, 360);
        ui.update(&mut cx, &UiFrameInput::default());
        assert!(!circles(&ui).iter().any(|c| c.1 == 30.0 * AIM_REACH));
        assert!(!ui
            .draw_list()
            .cmds
            .iter()
            .any(|c| matches!(c, DrawCmd::Line { .. })));
    }

    #[test]
    fn the_prompt_shows_while_upright_and_hides_the_controls() {
        let mut ui = tree(360.0, 640.0);
        let mut cx = ReactiveCx::new();
        let mut touch = TouchUi::new(&mut ui, Vec::new()).unwrap();
        touch.update(&mut ui, &view(true, false, Vec2::ZERO), 360, 640);
        ui.update(&mut cx, &UiFrameInput::default());
        assert!(touch.prompt_shown());
        let prompt = ui.layout_rect(touch.prompt()).unwrap();
        assert_eq!((prompt.w, prompt.h), (360.0, 640.0), "it covers the screen");
        assert!(circles(&ui).is_empty(), "no controls under the prompt");
        assert_eq!(
            ui.label(ui.children(touch.prompt())[1]).as_deref(),
            Some("Turn your phone sideways")
        );
        let mut canvas = Canvas::new(360, 640, crate::Color::TRANSPARENT);
        canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
        assert!(canvas.pixel(180, 320)[3] > 0, "the panel is drawn");

        // Turned: the prompt goes and the controls draw.
        ui.set_viewport(640.0, 360.0, 1.0);
        touch.update(&mut ui, &view(true, false, Vec2::ZERO), 640, 360);
        ui.update(&mut cx, &UiFrameInput::default());
        assert!(!touch.prompt_shown());
        assert!(!circles(&ui).is_empty());

        // A game that plays upright never asks.
        touch.landscape = false;
        touch.update(&mut ui, &view(true, false, Vec2::ZERO), 360, 640);
        assert!(!touch.prompt_shown());
    }

    #[test]
    fn the_prompt_asks_only_while_touch_is_in_use_unless_forced() {
        let mut ui = tree(360.0, 640.0);
        let mut touch = TouchUi::new(&mut ui, Vec::new()).unwrap();
        // A narrow desktop window: no fingers, no prompt.
        touch.update(&mut ui, &view(false, false, Vec2::ZERO), 360, 640);
        assert!(!touch.prompt_shown());
        touch.force_prompt = true;
        touch.update(&mut ui, &view(false, false, Vec2::ZERO), 360, 640);
        assert!(touch.prompt_shown(), "forced");
        touch.force_prompt = false;
        touch.update(&mut ui, &view(true, false, Vec2::ZERO), 360, 640);
        assert!(touch.prompt_shown(), "touch in use");
    }

    fn looks(ui: &UiTree, touch: &TouchUi) -> Vec<TouchButtonLook> {
        ui.widget(touch.overlay())
            .and_then(|w| w.as_any().downcast_ref::<TouchOverlay>())
            .map(|o| o.buttons.clone())
            .unwrap()
    }

    #[test]
    fn buttons_relabel_in_place_and_hidden_ones_are_not_drawn() {
        let mut ui = tree(640.0, 360.0);
        let mut cx = ReactiveCx::new();
        let mut touch = TouchUi::new(
            &mut ui,
            vec![TouchButtonLook::new(TextSource::Raw("A".into()))],
        )
        .unwrap();
        let screen = touch.screen();
        touch.update(&mut ui, &view(true, false, Vec2::ZERO), 640, 360);
        ui.update(&mut cx, &UiFrameInput::default());
        // A build mode: the same screen and overlay, a new label.
        let overlay = touch.overlay();
        let build = vec![TouchButtonLook::aiming(TextSource::Raw("Place".into()))];
        touch.set_buttons(&mut ui, build.clone());
        ui.update(&mut cx, &UiFrameInput::default());
        assert_eq!((touch.screen(), touch.overlay()), (screen, overlay));
        assert_eq!(looks(&ui, &touch), build, "relabelled in place");

        // Hidden: no disc or ring at the button.
        let mut hidden = view(true, false, Vec2::ZERO);
        hidden.buttons[0].hidden = true;
        touch.update(&mut ui, &hidden, 640, 360);
        ui.update(&mut cx, &UiFrameInput::default());
        assert!(!circles(&ui).iter().any(|c| c.0 == (520.0, 280.0)));
        assert!(
            circles(&ui).iter().any(|c| c.0 == (100.0, 250.0)),
            "the stick"
        );
    }

    #[test]
    fn the_ring_width_comes_from_the_style() {
        let mut ui = tree(640.0, 360.0);
        let mut cx = ReactiveCx::new();
        ui.add_style_sheet("TouchOverlay { stroke-width: 5; }")
            .unwrap();
        let mut touch = TouchUi::new(&mut ui, Vec::new()).unwrap();
        touch.update(&mut ui, &view(true, false, Vec2::ZERO), 640, 360);
        ui.update(&mut cx, &UiFrameInput::default());
        assert!(circles(&ui).contains(&((100.0, 250.0), 50.0, 5.0)));
    }

    #[test]
    fn a_thumb_layout_fits_the_window_and_its_buttons_do_not_touch() {
        for (w, h, scale) in [(640, 360, 1.0), (1920, 1080, 2.0), (2532, 1170, 3.0)] {
            for buttons in 0..=8u8 {
                let desc = ThumbLayout {
                    buttons,
                    scale,
                    ..ThumbLayout::default()
                };
                let layout = thumb_layout(&desc, w, h);
                assert_eq!(layout.buttons.len(), usize::from(buttons));
                assert_eq!(layout.sticks.len(), 1);
                let stick = layout.sticks[0];
                assert_eq!(stick.radius_px, 64.0 * scale);
                for b in &layout.buttons {
                    let r = b.radius_px;
                    assert!(
                        b.center.x - r >= 0.0
                            && b.center.y - r >= 0.0
                            && b.center.x + r <= w as f32
                            && b.center.y + r <= h as f32,
                        "{w}x{h} {buttons}: {b:?} is inside"
                    );
                    assert!(!stick.region.contains(b.center), "{b:?} is off the stick");
                }
                for (i, a) in layout.buttons.iter().enumerate() {
                    for b in &layout.buttons[i + 1..] {
                        let d = (a.center - b.center).length();
                        assert!(d > a.radius_px + b.radius_px, "{a:?} and {b:?} touch");
                    }
                }
            }
        }
    }
}
