//! Dark tokens from shadcn/ui Mira (`apps/v4/app/globals.css`, `.dark`).
//! Sizes match `style-mira.css` at 1rem = 16px.

use egui::{Color32, CornerRadius, FontId, Margin, RichText, Stroke};

pub const BACKGROUND: Color32 = Color32::from_rgb(10, 10, 10);
pub const FOREGROUND: Color32 = Color32::from_rgb(250, 250, 250);
pub const CARD: Color32 = Color32::from_rgb(23, 23, 23);
pub const POPOVER: Color32 = Color32::from_rgb(23, 23, 23);
pub const PRIMARY: Color32 = Color32::from_rgb(229, 229, 229);
pub const PRIMARY_FG: Color32 = Color32::from_rgb(23, 23, 23);
pub const SECONDARY: Color32 = Color32::from_rgb(38, 38, 38);
pub const MUTED: Color32 = Color32::from_rgb(38, 38, 38);
pub const MUTED_FG: Color32 = Color32::from_rgb(161, 161, 161);
pub const ACCENT: Color32 = Color32::from_rgb(64, 64, 64);
pub const DESTRUCTIVE: Color32 = Color32::from_rgb(255, 100, 103);
pub const RING: Color32 = Color32::from_rgb(115, 115, 115);
pub const SIDEBAR: Color32 = Color32::from_rgb(23, 23, 23);
/// App canvas. One step lighter than the sidebar, still the same black.
pub const MAIN: Color32 = Color32::from_rgb(32, 32, 32);
pub const SIDEBAR_FG: Color32 = Color32::from_rgb(250, 250, 250);
pub const SIDEBAR_ACCENT: Color32 = Color32::from_rgb(38, 38, 38);
pub const SIDEBAR_RING: Color32 = Color32::from_rgb(83, 83, 83);
pub const WHITE: Color32 = Color32::WHITE;

/// `primary` at 80% over the background (`hover:bg-primary/80`).
pub const PRIMARY_HOVER: Color32 = Color32::from_rgb(185, 185, 185);
/// `bg-input/30` in dark mode: the input token is white at 15%, mixed to 30%.
pub const INPUT_FILL: Color32 = Color32::from_rgb(21, 21, 21);
/// `hover:bg-input/50`.
pub const INPUT_HOVER: Color32 = Color32::from_rgb(28, 28, 28);
/// `dark:hover:bg-muted/50`.
pub const GHOST_HOVER: Color32 = Color32::from_rgb(24, 24, 24);
/// `color-mix` of secondary with 5% foreground.
pub const SECONDARY_HOVER: Color32 = Color32::from_rgb(47, 47, 47);
/// `--border` white at 10% over the background.
pub const BORDER: Color32 = Color32::from_rgb(35, 35, 35);
/// `--input` white at 15% over the background.
pub const INPUT_BORDER: Color32 = Color32::from_rgb(47, 47, 47);
/// Unchecked switch track: input at 80% of its own alpha.
pub const SWITCH_OFF: Color32 = Color32::from_rgb(39, 39, 39);
pub const DESTRUCTIVE_20: Color32 = Color32::from_rgb(59, 28, 29);
pub const DESTRUCTIVE_30: Color32 = Color32::from_rgb(84, 37, 38);
/// Sidebar foreground at 70% over the sidebar.
pub const GROUP_LABEL: Color32 = Color32::from_rgb(182, 182, 182);
/// `ring-foreground/10` over the card.
pub const CARD_RING: Color32 = Color32::from_rgb(46, 46, 46);
pub fn ring_30() -> Color32 {
    Color32::from_rgba_unmultiplied(115, 115, 115, 77)
}

pub fn overlay() -> Color32 {
    Color32::from_rgba_unmultiplied(0, 0, 0, 204)
}
pub const BORDER_HALF: Color32 = Color32::from_rgb(22, 22, 22);

pub const RADIUS_XS: f32 = 2.0;
pub const RADIUS_SM: f32 = 6.0;
pub const RADIUS_MD: f32 = 8.0;
pub const RADIUS_LG: f32 = 10.0;
pub const RADIUS_XL: f32 = 14.0;

pub const TEXT_2XS: f32 = 10.0;
pub const TEXT_XS: f32 = 12.0;
pub const TEXT_SM: f32 = 14.0;

pub const SIDEBAR_W: f32 = 256.0;
pub const RAIL_W: f32 = 48.0;
pub const ROW_H: f32 = 32.0;
pub const PAD: f32 = 8.0;
pub const CONTENT: f32 = 16.0;

pub fn text_width(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(size), FOREGROUND)
        .size()
        .x
}

pub fn medium(text: &str, size: f32, color: Color32) -> RichText {
    RichText::new(text).size(size).strong().color(color)
}

pub fn paint_rect(ui: &egui::Ui, rect: egui::Rect, radius: f32, fill: Color32, stroke: Stroke) {
    if fill != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, radius, fill);
    }
    if stroke != Stroke::NONE {
        ui.painter()
            .rect_stroke(rect, radius, stroke, egui::StrokeKind::Inside);
    }
}

pub fn paint_focus(ui: &egui::Ui, rect: egui::Rect, radius: f32) {
    ui.painter().rect_stroke(
        rect.expand(1.0),
        radius + 1.0,
        Stroke::new(2.0, ring_30()),
        egui::StrokeKind::Outside,
    );
}

pub fn half_alpha(color: Color32) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), color.a() / 2)
}

pub fn apply(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        *visuals = egui::Visuals::dark();
        visuals.window_fill = CARD;
        visuals.panel_fill = MAIN;
        visuals.extreme_bg_color = Color32::TRANSPARENT;
        visuals.faint_bg_color = BACKGROUND;
        visuals.code_bg_color = INPUT_FILL;
        visuals.window_stroke = Stroke::new(1.0, CARD_RING);
        visuals.window_corner_radius = CornerRadius::same(10);
        visuals.menu_corner_radius = CornerRadius::same(10);
        visuals.weak_text_color = Some(MUTED_FG);
        visuals.override_text_color = Some(FOREGROUND);
        visuals.selection.bg_fill = SIDEBAR_ACCENT;
        visuals.selection.stroke = Stroke::new(1.0, RING);
        visuals.hyperlink_color = FOREGROUND;
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = CornerRadius::same(5);
            widget.bg_stroke = Stroke::NONE;
            widget.fg_stroke.color = MUTED_FG;
        }
        visuals.widgets.inactive.bg_fill = BORDER;
        visuals.widgets.hovered.bg_fill = MUTED;
        visuals.widgets.active.bg_fill = ACCENT;
        let mut scroll = egui::style::ScrollStyle::thin();
        scroll.bar_width = 10.0;
        scroll.foreground_color = false;
        scroll.dormant_background_opacity = 0.0;
        scroll.active_background_opacity = 0.0;
        scroll.interact_background_opacity = 0.0;
        scroll.dormant_handle_opacity = 1.0;
        scroll.active_handle_opacity = 1.0;
        style.spacing.scroll = scroll;
        style.spacing.item_spacing = egui::vec2(PAD, PAD);
        style.spacing.button_padding = egui::vec2(PAD, 2.0);
        style
            .text_styles
            .insert(egui::TextStyle::Body, FontId::proportional(TEXT_XS));
        style
            .text_styles
            .insert(egui::TextStyle::Button, FontId::proportional(TEXT_XS));
        style
            .text_styles
            .insert(egui::TextStyle::Small, FontId::proportional(TEXT_2XS));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, FontId::proportional(TEXT_SM));
    });
}

pub fn popup_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(POPOVER)
        .stroke(Stroke::new(1.0, CARD_RING))
        .corner_radius(CornerRadius::same(RADIUS_LG as u8))
        .inner_margin(Margin::same(4))
        .shadow(egui::epaint::Shadow {
            offset: [0, 4],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(48),
        })
}

pub fn tooltip_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(FOREGROUND)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(RADIUS_MD as u8))
        .inner_margin(Margin::symmetric(12, 6))
        .shadow(egui::epaint::Shadow::NONE)
}
