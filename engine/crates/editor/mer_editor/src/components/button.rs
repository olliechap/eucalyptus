//! Mira `Button` (`cn-button`): default, outline, secondary, ghost, destructive, link.
//! Sizes: xs, sm, default, lg, and the icon squares.

use egui::{pos2, vec2, Align2, Color32, Rect, Sense, Stroke};

use super::theme::{
    half_alpha, paint_focus, paint_rect, text_width, DESTRUCTIVE, DESTRUCTIVE_20, DESTRUCTIVE_30,
    FOREGROUND, GHOST_HOVER, INPUT_BORDER, INPUT_FILL, INPUT_HOVER, PRIMARY, PRIMARY_FG,
    PRIMARY_HOVER, RADIUS_MD, RADIUS_SM, RING, SECONDARY, SECONDARY_HOVER, TEXT_2XS, TEXT_XS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Default,
    Outline,
    Secondary,
    Ghost,
    Destructive,
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Xs,
    Sm,
    Default,
    Lg,
    IconXs,
    IconSm,
    Icon,
    IconLg,
}

pub struct Button<'a> {
    label: &'a str,
    variant: Variant,
    size: Size,
    enabled: bool,
    /// Reserve the close slot, and paint it only while the pointer is on the button.
    trail_on_hot: bool,
}

pub struct ButtonHit {
    pub response: egui::Response,
    pub trailing: bool,
}

impl<'a> Button<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            variant: Variant::Default,
            size: Size::Default,
            enabled: true,
            trail_on_hot: false,
        }
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn trail_on_hot(mut self, yes: bool) -> Self {
        self.trail_on_hot = yes;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        self.render(ui, false, false, |_, _, _| {}, |_, _, _| {})
            .response
    }

    pub fn show_leading(
        self,
        ui: &mut egui::Ui,
        icon: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
    ) -> egui::Response {
        self.render(ui, true, false, icon, |_, _, _| {}).response
    }

    /// Extra-small tabs use this: the close mark is the inline-end icon (`pr-1.5`).
    pub fn show_trailing(
        self,
        ui: &mut egui::Ui,
        icon: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
    ) -> ButtonHit {
        self.render(ui, false, true, |_, _, _| {}, icon)
    }

    /// A tab: leading icon, label, and a trailing close mark.
    pub fn show_both(
        self,
        ui: &mut egui::Ui,
        leading: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
        trailing: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
    ) -> ButtonHit {
        self.render(ui, true, true, leading, trailing)
    }

    fn render(
        self,
        ui: &mut egui::Ui,
        leading: bool,
        trailing: bool,
        paint_leading: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
        paint_trailing: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
    ) -> ButtonHit {
        let (height, pad_x, radius, font, icon, gap) = metrics(self.size);
        let icon_only = matches!(
            self.size,
            Size::IconXs | Size::IconSm | Size::Icon | Size::IconLg
        );
        let text_w = if self.label.is_empty() || icon_only {
            0.0
        } else {
            text_width(ui, self.label, font)
        };
        let right_pad = if trailing && !icon_only { 6.0 } else { pad_x };
        let left_pad = if icon_only { 0.0 } else { pad_x };
        let lead_w = if leading && !icon_only { icon } else { 0.0 };
        let trail_w = if trailing && !icon_only { icon } else { 0.0 };
        let lead_gap = if lead_w > 0.0 && text_w > 0.0 {
            gap
        } else {
            0.0
        };
        let trail_gap = if trail_w > 0.0 && text_w > 0.0 {
            gap
        } else {
            0.0
        };
        let width = if icon_only {
            height
        } else {
            (left_pad + lead_w + lead_gap + text_w + trail_gap + trail_w + right_pad).max(height)
        };
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
        let hovered = self.enabled && (response.hovered() || response.has_focus());
        let pressed = self.enabled && response.is_pointer_button_down_on();
        let (fill, text, border) = colors(self.variant, hovered);
        let (fill, text, border) = if self.enabled {
            (fill, text, border)
        } else {
            (half_alpha(fill), half_alpha(text), half_alpha(border))
        };
        let border = if response.has_focus() && self.enabled {
            RING
        } else {
            border
        };
        paint_rect(ui, rect, radius, fill, Stroke::new(1.0, border));
        if response.has_focus() && self.enabled && self.variant != Variant::Link {
            paint_focus(ui, rect, radius);
        }
        let shift = if pressed { 1.0 } else { 0.0 };
        let center_y = rect.center().y + shift;
        if icon_only {
            let paint_at = pos2(rect.center().x, center_y);
            if leading {
                paint_leading(ui, paint_at, text);
            } else if trailing {
                paint_trailing(ui, paint_at, text);
            }
        } else {
            let mut x = rect.left() + left_pad;
            if leading {
                paint_leading(ui, pos2(x + icon * 0.5, center_y), text);
                x += icon + lead_gap;
            }
            if !self.label.is_empty() {
                let galley_color = text;
                ui.painter().text(
                    pos2(x, center_y),
                    Align2::LEFT_CENTER,
                    self.label,
                    egui::FontId::proportional(font),
                    galley_color,
                );
                if self.variant == Variant::Link && hovered {
                    let y = center_y + font * 0.45;
                    ui.painter()
                        .hline(x..=(x + text_w), y, Stroke::new(1.0, galley_color));
                }
                x += text_w + trail_gap;
            }
            if trailing && (!self.trail_on_hot || hovered) {
                paint_trailing(ui, pos2(x + icon * 0.5, center_y), text);
            }
        }
        let trail_rect = Rect::from_min_max(
            pos2(rect.right() - right_pad - trail_w - 2.0, rect.top()),
            rect.right_bottom(),
        );
        let trailing_hit = trailing
            && (!self.trail_on_hot || hovered)
            && response.clicked()
            && response
                .interact_pointer_pos()
                .is_some_and(|pos| trail_rect.contains(pos));
        ButtonHit {
            response,
            trailing: trailing_hit,
        }
    }
}

fn metrics(size: Size) -> (f32, f32, f32, f32, f32, f32) {
    match size {
        Size::Xs => (20.0, 8.0, RADIUS_SM, TEXT_2XS, 10.0, 4.0),
        Size::Sm => (24.0, 8.0, RADIUS_MD, TEXT_XS, 12.0, 4.0),
        Size::Default => (28.0, 8.0, RADIUS_MD, TEXT_XS, 14.0, 4.0),
        Size::Lg => (32.0, 10.0, RADIUS_MD, TEXT_XS, 16.0, 4.0),
        Size::IconXs => (20.0, 0.0, RADIUS_SM, TEXT_2XS, 10.0, 0.0),
        Size::IconSm => (24.0, 0.0, RADIUS_MD, TEXT_XS, 12.0, 0.0),
        Size::Icon => (28.0, 0.0, RADIUS_MD, TEXT_XS, 14.0, 0.0),
        Size::IconLg => (32.0, 0.0, RADIUS_MD, TEXT_XS, 16.0, 0.0),
    }
}

fn colors(variant: Variant, hovered: bool) -> (Color32, Color32, Color32) {
    match variant {
        Variant::Default => (
            if hovered { PRIMARY_HOVER } else { PRIMARY },
            PRIMARY_FG,
            Color32::TRANSPARENT,
        ),
        Variant::Outline => (
            if hovered { INPUT_HOVER } else { INPUT_FILL },
            FOREGROUND,
            INPUT_BORDER,
        ),
        Variant::Secondary => (
            if hovered { SECONDARY_HOVER } else { SECONDARY },
            FOREGROUND,
            Color32::TRANSPARENT,
        ),
        Variant::Ghost => (
            if hovered {
                GHOST_HOVER
            } else {
                Color32::TRANSPARENT
            },
            FOREGROUND,
            Color32::TRANSPARENT,
        ),
        Variant::Destructive => (
            if hovered {
                DESTRUCTIVE_30
            } else {
                DESTRUCTIVE_20
            },
            DESTRUCTIVE,
            Color32::TRANSPARENT,
        ),
        Variant::Link => (Color32::TRANSPARENT, PRIMARY, Color32::TRANSPARENT),
    }
}

/// Outline button at a fixed rect. Selected uses the secondary fill.
pub fn tile(
    ui: &mut egui::Ui,
    rect: Rect,
    selected: bool,
    id: impl std::hash::Hash + std::fmt::Debug,
) -> egui::Response {
    let response = ui.interact(rect, ui.id().with(("tile", id)), Sense::click());
    let hovered = response.hovered() || response.has_focus();
    let (fill, _, border) = if selected {
        colors(Variant::Secondary, hovered)
    } else {
        colors(Variant::Outline, hovered)
    };
    paint_rect(ui, rect, RADIUS_MD, fill, Stroke::new(1.0, border));
    if response.has_focus() {
        paint_focus(ui, rect, RADIUS_MD);
    }
    response
}

pub fn paint_close(ui: &egui::Ui, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.25, color);
    let d = 3.5;
    ui.painter().line_segment(
        [
            pos2(center.x - d, center.y - d),
            pos2(center.x + d, center.y + d),
        ],
        stroke,
    );
    ui.painter().line_segment(
        [
            pos2(center.x + d, center.y - d),
            pos2(center.x - d, center.y + d),
        ],
        stroke,
    );
}
