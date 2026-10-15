//! Mira `Sidebar` (`apps/v4/registry/bases/radix/ui/sidebar.tsx`, style-mira.css).
//!
//! The shell composes these pieces. It does not draw its own drawer.
//! Width is 16rem, the icon rail is 3rem, menu buttons are `h-8`, and the
//! action on a row is `SidebarMenuAction` (`w-5`). Nested rows are `SidebarMenuSub`.

use egui::{pos2, vec2, Align2, Color32, Rect, Sense, Stroke};

use super::theme::{
    paint_focus, paint_rect, BORDER, GROUP_LABEL, RADIUS_MD, SIDEBAR, SIDEBAR_ACCENT, SIDEBAR_FG,
    TEXT_XS,
};
use super::tooltip;

pub const WIDTH: f32 = 256.0;
pub const ICON_WIDTH: f32 = 48.0;
const MENU_H: f32 = 32.0;
const SUB_H: f32 = 28.0;
const ACTION: f32 = 20.0;
const ACTION_RADIUS: f32 = 4.0;

pub struct Ctx {
    pub collapsed: bool,
}

pub struct ButtonHit {
    pub response: egui::Response,
    pub rect: Rect,
}

#[allow(dead_code)]
pub struct Group {
    top: f32,
    right: f32,
}

/// `Sidebar` gap plus the inset rect. The caller fills each rect in turn.
pub fn regions(ui: &mut egui::Ui, collapsed: bool) -> (Rect, Rect) {
    let full = ui.max_rect();
    let width = if collapsed { ICON_WIDTH } else { WIDTH };
    let side = Rect::from_min_max(full.min, pos2(full.left() + width, full.bottom()));
    let main = Rect::from_min_max(pos2(side.right(), full.top()), full.max);
    ui.painter().rect_filled(side, 0.0, SIDEBAR);
    ui.painter()
        .vline(side.right() - 0.5, side.y_range(), Stroke::new(1.0, BORDER));
    (side, main)
}

pub fn context(collapsed: bool) -> Ctx {
    Ctx { collapsed }
}

/// `SidebarHeader`: `flex-col gap-2 p-2`.
///
/// `horizontal()` would cap the row at `interact_size.y` (18). The trigger is
/// an icon-sm button (24), so the row uses the height the caller reserved.
pub fn header(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    band(ui, body);
}

/// `SidebarContent`: the scrollable column between header and footer.
pub fn content(ui: &mut egui::Ui, salt: &str, body: impl FnOnce(&mut egui::Ui)) {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_rect(rect, Sense::hover());
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
        super::scroll_area::vertical(ui, salt, body);
    });
}

/// `SidebarFooter`: `flex-col gap-2 p-2`, pinned by the caller to the bottom band.
pub fn footer(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    band(ui, body);
}

/// `SidebarRail`: a `w-4` hit target on the trailing edge. Hover draws the border.
pub fn rail(ui: &mut egui::Ui, side: Rect) -> egui::Response {
    let rect = Rect::from_min_max(
        pos2(side.right() - 8.0, side.top()),
        pos2(side.right() + 8.0, side.bottom()),
    );
    let response = ui.interact(rect, ui.id().with("sidebar-rail"), Sense::click());
    if response.hovered() || response.has_focus() {
        ui.painter()
            .vline(side.right() - 0.5, side.y_range(), Stroke::new(2.0, BORDER));
    }
    response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
}

/// `SidebarGroup`: `relative flex-col px-2 py-1`.
pub fn group(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui, &Group)) {
    let width = ui.available_width();
    let top = ui.cursor().min.y;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.set_width((width - 16.0).max(16.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            let group = Group {
                top,
                right: ui.max_rect().right() + 8.0,
            };
            body(ui, &group);
        });
    });
    ui.add_space(4.0);
}

/// `SidebarGroupLabel`: `h-8 px-2 text-xs text-sidebar-foreground/70`.
pub fn group_label(ui: &mut egui::Ui, ctx: &Ctx, text: &str) {
    if ctx.collapsed {
        return;
    }
    let width = ui.available_width().max(32.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, MENU_H), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(TEXT_XS),
        GROUP_LABEL,
    );
}

/// `SidebarGroupAction`: `absolute top-3.5 right-3 w-5`, radius `rounded-md`.
#[allow(dead_code)]
pub fn group_action(
    ui: &mut egui::Ui,
    group: &Group,
    id: impl std::hash::Hash + std::fmt::Debug,
    icon: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
) -> egui::Response {
    let rect = Rect::from_min_size(
        pos2(group.right - 12.0 - ACTION, group.top + 14.0),
        vec2(ACTION, ACTION),
    );
    action_button(ui, rect, id, RADIUS_MD, true, icon)
}

/// `SidebarMenu`: `flex-col gap-px`.
pub fn menu(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.set_width(ui.available_width());
        body(ui);
    });
}

/// `SidebarMenuButton`, size default: `h-8 gap-2 rounded-[radius-sm+2] p-2 text-xs`.
pub fn menu_button(
    ui: &mut egui::Ui,
    ctx: &Ctx,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    active: bool,
    reserve_action: bool,
    text_inset: f32,
    leading: impl FnOnce(&egui::Ui, egui::Pos2, Color32, bool),
) -> ButtonHit {
    let width = if ctx.collapsed {
        32.0
    } else {
        ui.available_width().max(32.0)
    };
    let (rect, _) = ui.allocate_exact_size(vec2(width, MENU_H), Sense::hover());
    let action_reserved = reserve_action && !ctx.collapsed;
    let hit = if action_reserved {
        Rect::from_min_max(rect.min, pos2(rect.right() - 28.0, rect.bottom()))
    } else {
        rect
    };
    let response = ui.interact(hit, ui.id().with(("menu-button", id)), Sense::click());
    let hot = active || response.hovered() || response.has_focus();
    if hot {
        paint_rect(ui, rect, RADIUS_MD, SIDEBAR_ACCENT, Stroke::NONE);
    }
    if response.has_focus() {
        paint_focus(ui, rect, RADIUS_MD);
    }
    let color = SIDEBAR_FG;
    let row_hot = contains_pointer(ui, rect);
    if ctx.collapsed {
        leading(ui, rect.center(), color, row_hot);
    } else {
        leading(
            ui,
            pos2(rect.left() + 16.0, rect.center().y),
            color,
            row_hot,
        );
        ui.painter().text(
            pos2(rect.left() + text_inset, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(TEXT_XS),
            color,
        );
    }
    let response = if ctx.collapsed {
        tooltip::tip(response, label)
    } else {
        response
    };
    ButtonHit { response, rect }
}

/// `SidebarMenuAction`: `absolute top-1.5 right-1 w-5`, radius `radius-sm - 2`.
/// Hidden on the icon rail. `show_on_hover` matches Mira's `showOnHover`:
/// the icon is painted only while the pointer is on the row.
pub fn menu_action(
    ui: &mut egui::Ui,
    ctx: &Ctx,
    row: Rect,
    show_on_hover: bool,
    enabled: bool,
    id: impl std::hash::Hash + std::fmt::Debug,
    icon: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
) -> Option<egui::Response> {
    if ctx.collapsed {
        return None;
    }
    if show_on_hover && !contains_pointer(ui, row) {
        return None;
    }
    let rect = Rect::from_min_size(
        pos2(row.right() - 4.0 - ACTION, row.top() + 6.0),
        vec2(ACTION, ACTION),
    );
    Some(action_button(ui, rect, id, ACTION_RADIUS, enabled, icon))
}

pub fn contains_pointer(ui: &egui::Ui, rect: Rect) -> bool {
    ui.input(|input| input.pointer.hover_pos())
        .is_some_and(|pos| rect.contains(pos))
}

/// `SidebarMenuSub`: `mx-3.5 border-l px-2.5 py-0.5 gap-1`. Hidden when collapsed.
pub fn menu_sub(ui: &mut egui::Ui, ctx: &Ctx, body: impl FnOnce(&mut egui::Ui)) {
    if ctx.collapsed {
        return;
    }
    let outer_left = ui.cursor().min.x;
    let start_y = ui.cursor().min.y;
    ui.add_space(2.0);
    let mut end_y = start_y;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(24.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.set_width(ui.available_width());
            body(ui);
            end_y = ui.min_rect().bottom().max(start_y);
        });
    });
    ui.painter()
        .vline(outer_left + 14.0, start_y..=end_y, Stroke::new(1.0, BORDER));
    ui.add_space(2.0);
}

/// `SidebarMenuSubButton`: `h-7 gap-2 rounded-md px-2 text-xs`.
pub fn menu_sub_button(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    active: bool,
    leading: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
) -> egui::Response {
    let width = ui.available_width().max(28.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, SUB_H), Sense::hover());
    let response = ui.interact(rect, ui.id().with(("menu-sub", id)), Sense::click());
    if active || response.hovered() || response.has_focus() {
        paint_rect(ui, rect, RADIUS_MD, SIDEBAR_ACCENT, Stroke::NONE);
    }
    if response.has_focus() {
        paint_focus(ui, rect, RADIUS_MD);
    }
    leading(ui, pos2(rect.left() + 16.0, rect.center().y), SIDEBAR_FG);
    ui.painter().text(
        pos2(rect.left() + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(TEXT_XS),
        SIDEBAR_FG,
    );
    response
}

pub fn separator(ui: &mut egui::Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    let inset = rect.shrink2(vec2(8.0, 0.0));
    ui.painter()
        .hline(inset.x_range(), inset.center().y, Stroke::new(1.0, BORDER));
}

fn action_button(
    ui: &mut egui::Ui,
    rect: Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    radius: f32,
    enabled: bool,
    icon: impl FnOnce(&egui::Ui, egui::Pos2, Color32),
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, ui.id().with(("menu-action", id)), sense);
    if enabled && (response.hovered() || response.has_focus()) {
        paint_rect(ui, rect, radius, SIDEBAR_ACCENT, Stroke::NONE);
    }
    if enabled && response.has_focus() {
        paint_focus(ui, rect, radius);
    }
    let color = if enabled {
        SIDEBAR_FG
    } else {
        super::theme::MUTED_FG
    };
    icon(ui, rect.center(), color);
    response
}

/// A submenu row that cannot be chosen. Used when a tree has no files.
pub fn menu_sub_muted(ui: &mut egui::Ui, label: &str) {
    let width = ui.available_width().max(28.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, SUB_H), Sense::hover());
    ui.painter().text(
        pos2(rect.left() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(TEXT_XS),
        super::theme::MUTED_FG,
    );
}

/// `p-2` around a row. `horizontal_top` keeps the full height the caller reserved.
/// `horizontal` would clamp that height to 18.
fn band(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 8.0).max(16.0));
            body(ui);
        });
    });
    ui.add_space(8.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_sits_above_the_menu() {
        let ctx = egui::Context::default();
        let mut trigger = Rect::NOTHING;
        let mut row = Rect::NOTHING;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(256.0, 800.0),
                )),
                ..Default::default()
            },
            |ui| {
                content(ui, "sidebar-test", |ui| {
                    header(ui, |ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
                        trigger = rect;
                    });
                    menu(ui, |ui| {
                        let hit = menu_button(
                            ui,
                            &context(false),
                            "chat",
                            "Chat",
                            true,
                            true,
                            32.0,
                            |_, _, _, _| {},
                        );
                        row = hit.rect;
                    });
                });
            },
        );
        output.textures_delta.clear();
        assert!(
            trigger.height() >= 24.0 && row.top() >= trigger.bottom(),
            "trigger {trigger:?} row {row:?}"
        );
    }
}
