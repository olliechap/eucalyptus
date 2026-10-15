use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, Frame, Layout, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, Vec2,
};

use mer_agents::{IntentKind, StubTurn};

use crate::module_map::{depended_on_by, depends_on, modules, Layer, Module, Progress};
use crate::studio::{LogLine, SidebarSection, Studio};

/// Calm dark surfaces. One near-white primary, 1px borders, a single radius.
const CANVAS: Color32 = Color32::from_rgb(14, 15, 17);
const SURFACE: Color32 = Color32::from_rgb(20, 21, 24);
const RAISED: Color32 = Color32::from_rgb(30, 32, 36);
const BORDER: Color32 = Color32::from_rgb(42, 44, 49);
const BORDER_STRONG: Color32 = Color32::from_rgb(78, 82, 90);
const TEXT: Color32 = Color32::from_rgb(232, 233, 236);
const MUTED: Color32 = Color32::from_rgb(138, 142, 150);
const DIM: Color32 = Color32::from_rgb(98, 102, 110);
const PRIMARY: Color32 = Color32::from_rgb(236, 236, 238);
const PRIMARY_HOVER: Color32 = Color32::from_rgb(255, 255, 255);
const ON_PRIMARY: Color32 = Color32::from_rgb(17, 17, 19);
const STUB: Color32 = Color32::from_rgb(186, 152, 96);
const RING_V1: Color32 = Color32::from_rgb(198, 202, 208);

const RADIUS: f32 = 6.0;
/// shadcn sidebar: 16rem expanded, 3rem icon rail, h-8 rows, p-2, p-4 content.
const SIDEBAR_W: f32 = 256.0;
const RAIL_W: f32 = 48.0;
const ROW_H: f32 = 32.0;
const PAD: f32 = 8.0;
const CONTENT: f32 = 16.0;
const ACCENT: Color32 = Color32::from_rgb(38, 40, 46);
const FOCUS: Color32 = Color32::from_rgb(168, 172, 180);

pub fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    let ctx = ui.ctx().clone();
    apply_theme(&ctx);
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) && studio.map_open {
        studio.close_map();
    }
    // Consume the chords so a focused prompt does not insert the letter.
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::B)) {
        studio.toggle_sidebar();
    }
    if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::J)) {
        studio.toggle_right();
    }

    egui::Panel::top("toolbar")
        .exact_size(48.0)
        .frame(bar_frame())
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = PAD;
                ui.add_space(PAD);
                if panel_button(ui, "Toggle sidebar (Ctrl+B)", false).clicked() {
                    studio.toggle_sidebar();
                }
                ui.label(RichText::new("Eucalyptus").size(16.0).strong().color(TEXT));
                ui.add_space(PAD);
                ui.label(RichText::new("Workspace").size(12.0).color(DIM));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(PAD);
                    mode_switch(ui, studio);
                });
            });
        });

    egui::Panel::bottom("status")
        .exact_size(32.0)
        .frame(bar_frame())
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(CONTENT);
                let side = if studio.sidebar_tucked { "tucked" } else { "open" };
                let right_name = if studio.map_open { "detail" } else { "output" };
                let right = if studio.right_open { "open" } else { "hidden" };
                ui.label(
                    RichText::new(format!(
                        "Ready  ·  kernel {} tick  ·  sidebar {side}  ·  {right_name} {right}  ·  stub, no network",
                        studio.kernel_ticks
                    ))
                    .color(MUTED)
                    .size(12.0),
                );
            });
        });

    let side_w = if studio.sidebar_tucked {
        RAIL_W
    } else {
        SIDEBAR_W
    };
    egui::Panel::left("sidebar")
        .exact_size(side_w)
        .resizable(false)
        .frame(pane_frame())
        .show(ui, |ui| {
            sidebar(ui, studio);
        });

    if studio.map_open {
        right_panel(ui, studio);
        egui::CentralPanel::default()
            .frame(pane_frame())
            .show(ui, |ui| {
                map_view(ui, studio);
            });
    } else if studio.right_open {
        egui::Panel::left("intent")
            .exact_size(448.0)
            .resizable(false)
            .frame(pane_frame())
            .show(ui, |ui| {
                intent(ui, studio);
            });
        egui::CentralPanel::default()
            .frame(pane_frame())
            .show(ui, |ui| {
                results(ui, studio);
            });
    } else {
        right_panel(ui, studio);
        egui::CentralPanel::default()
            .frame(pane_frame())
            .show(ui, |ui| {
                intent(ui, studio);
            });
    }
}

fn right_panel(ui: &mut egui::Ui, studio: &mut Studio) {
    if studio.right_open {
        egui::Panel::right("map-detail")
            .exact_size(320.0)
            .resizable(false)
            .frame(pane_frame())
            .show(ui, |ui| {
                detail(ui, studio);
            });
    } else {
        egui::Panel::right("right-rail")
            .exact_size(RAIL_W)
            .resizable(false)
            .frame(pane_frame())
            .show(ui, |ui| {
                right_rail(ui, studio);
            });
    }
}

fn bar_frame() -> Frame {
    Frame::new().fill(SURFACE).inner_margin(0)
}

fn pane_frame() -> Frame {
    Frame::new().fill(SURFACE).inner_margin(0)
}

fn apply_theme(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        *visuals = egui::Visuals::dark();
        visuals.window_fill = SURFACE;
        visuals.panel_fill = SURFACE;
        visuals.extreme_bg_color = CANVAS;
        visuals.faint_bg_color = CANVAS;
        visuals.code_bg_color = CANVAS;
        visuals.window_stroke = Stroke::new(1.0, BORDER);
        visuals.window_corner_radius = CornerRadius::same(8);
        visuals.menu_corner_radius = CornerRadius::same(6);
        let widget_radius = CornerRadius::same(6);
        for widget in [
            &mut visuals.widgets.noninteractive,
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.corner_radius = widget_radius;
            widget.bg_stroke = Stroke::new(1.0, BORDER);
            widget.fg_stroke.color = TEXT;
        }
        visuals.widgets.noninteractive.bg_fill = SURFACE;
        visuals.widgets.noninteractive.fg_stroke.color = MUTED;
        visuals.widgets.inactive.bg_fill = CANVAS;
        visuals.widgets.inactive.fg_stroke.color = TEXT;
        visuals.widgets.hovered.bg_fill = RAISED;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        visuals.widgets.active.bg_fill = RAISED;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        visuals.widgets.open.bg_fill = RAISED;
        visuals.selection.bg_fill = RAISED;
        visuals.selection.stroke = Stroke::new(1.0, BORDER_STRONG);
        visuals.hyperlink_color = TEXT;
        visuals.override_text_color = Some(TEXT);
        style.spacing.item_spacing = vec2(PAD, PAD);
        style.spacing.button_padding = vec2(12.0, PAD);
        style.spacing.interact_size = vec2(ROW_H, ROW_H);
        style.spacing.indent = CONTENT;
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(16.0));
    });
}

fn mode_switch(ui: &mut egui::Ui, studio: &mut Studio) {
    let previous = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 4.0;
    // Parent layout is right-to-left, so Task is placed first and Ask sits to its left.
    if mode_button(ui, "Task", studio.kind == IntentKind::Task).clicked() {
        studio.kind = IntentKind::Task;
    }
    if mode_button(ui, "Ask", studio.kind == IntentKind::Ask).clicked() {
        studio.kind = IntentKind::Ask;
    }
    ui.spacing_mut().item_spacing.x = previous;
}

fn mode_button(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let text = RichText::new(label)
        .size(14.0)
        .color(if on { TEXT } else { MUTED });
    let fill = if on { RAISED } else { SURFACE };
    let stroke = Stroke::new(1.0, if on { BORDER_STRONG } else { BORDER });
    ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(stroke)
            .min_size(vec2(64.0, ROW_H))
            .corner_radius(RADIUS as u8),
    )
}

fn hairline(ui: &mut egui::Ui) {
    let y = ui.cursor().top();
    let clip = ui.clip_rect();
    ui.painter()
        .hline(clip.x_range(), y, Stroke::new(1.0, BORDER));
    ui.add_space(1.0);
}

fn pane_header(ui: &mut egui::Ui, title: &str, meta: &str) {
    let _ = pane_header_bar(ui, title, meta, None);
}

fn pane_header_bar(ui: &mut egui::Ui, title: &str, meta: &str, hide_tip: Option<&str>) -> bool {
    let mut hide = false;
    // item_spacing sits after a row, which made the gap under the title larger than the gap above it.
    let saved_y = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let header_h = PAD + ROW_H + PAD;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), header_h), Sense::hover());
    let row = Rect::from_min_max(
        pos2(rect.left(), rect.top() + PAD),
        pos2(rect.right(), rect.bottom() - PAD),
    );
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(row)
            .layout(Layout::left_to_right(Align::Center)),
    );
    row_ui.spacing_mut().item_spacing.x = PAD;
    row_ui.add_space(CONTENT);
    row_ui.label(RichText::new(title).size(14.0).strong().color(TEXT));
    row_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = PAD;
        ui.add_space(PAD);
        if let Some(tip) = hide_tip {
            if panel_button(ui, tip, true).clicked() {
                hide = true;
            }
        }
        if !meta.is_empty() {
            ui.label(RichText::new(meta).size(12.0).color(MUTED));
        }
    });
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, BORDER));
    ui.add_space(CONTENT);
    ui.spacing_mut().item_spacing.y = saved_y;
    hide
}

fn panel_button(ui: &mut egui::Ui, tip: &str, bar_on_right: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ROW_H, ROW_H), Sense::click());
    paint_menu_state(ui, rect, &response, false);
    let color = if response.hovered() || response.has_focus() {
        TEXT
    } else {
        MUTED
    };
    paint_panel_glyph(ui, rect, color, bar_on_right);
    response.on_hover_text(tip)
}

fn paint_panel_glyph(ui: &egui::Ui, rect: Rect, color: Color32, bar_on_right: bool) {
    let icon = Rect::from_center_size(rect.center(), vec2(14.0, 14.0));
    ui.painter()
        .rect_stroke(icon, 2.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
    let x = if bar_on_right {
        icon.right() - 4.0
    } else {
        icon.left() + 4.0
    };
    ui.painter()
        .vline(x, icon.y_range().shrink(3.0), Stroke::new(1.0, color));
}

fn paint_menu_state(ui: &egui::Ui, rect: Rect, response: &egui::Response, active: bool) {
    let fill = if active || response.hovered() {
        ACCENT
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if response.has_focus() {
        Stroke::new(2.0, FOCUS)
    } else {
        Stroke::NONE
    };
    if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
        paint_round(ui, rect, fill, stroke);
    }
}

fn right_rail(ui: &mut egui::Ui, studio: &mut Studio) {
    let name = if studio.map_open { "Detail" } else { "Output" };
    let tip = format!("Show {name} (Ctrl+J)");
    ui.add_space(PAD);
    let inset = ((ui.available_width() - ROW_H) * 0.5).max(0.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(inset);
        if panel_button(ui, &tip, true).clicked() {
            studio.toggle_right();
        }
    });
}

fn sidebar(ui: &mut egui::Ui, studio: &mut Studio) {
    let full = ui.available_rect_before_wrap();
    let footer_h = PAD + ROW_H + PAD;
    let split = (full.bottom() - footer_h).max(full.top());
    let body = Rect::from_min_max(full.left_top(), pos2(full.right(), split));
    let footer = Rect::from_min_max(pos2(full.left(), split), full.right_bottom());
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        ui.set_clip_rect(ui.max_rect());
        let inner = inset_rect(ui.available_rect_before_wrap(), PAD);
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            if !studio.sidebar_tucked {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                ui.painter().text(
                    pos2(rect.left() + PAD, rect.center().y),
                    Align2::LEFT_CENTER,
                    "Studio",
                    egui::FontId::proportional(12.0),
                    MUTED,
                );
            }
            if studio.sidebar_tucked {
                nav_row(ui, studio, "P", "Project", SidebarSection::Project);
                nav_row(ui, studio, "L", "Log", SidebarSection::Log);
                nav_row(ui, studio, "!", "Problems", SidebarSection::Problems);
            } else {
                nav_row(ui, studio, "Project", "Project", SidebarSection::Project);
                nav_row(ui, studio, "Log", "Log", SidebarSection::Log);
                nav_row(ui, studio, "Problems", "Problems", SidebarSection::Problems);
                ui.add_space(PAD);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(PAD);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - PAD).max(40.0));
                        sidebar_section(ui, studio);
                    });
                });
            }
        });
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(footer), |ui| {
        let rect = ui.max_rect();
        ui.painter().hline(
            (rect.left() + PAD)..=(rect.right() - PAD),
            rect.top(),
            Stroke::new(1.0, BORDER),
        );
        let row = Rect::from_min_max(
            pos2(rect.left() + PAD, rect.top() + PAD),
            pos2(rect.right() - PAD, rect.top() + PAD + ROW_H),
        );
        let mut row_ui = ui.new_child(egui::UiBuilder::new().max_rect(row));
        info_button(&mut row_ui, studio);
    });
}

fn sidebar_section(ui: &mut egui::Ui, studio: &mut Studio) {
    match studio.section {
        SidebarSection::Project => project_shell(ui, studio),
        SidebarSection::Log => {
            if studio.log.is_empty() {
                empty_state(
                    ui,
                    "Transcript is on the right",
                    "Send a prompt. Each prompt and stub reply is listed in the results pane.",
                );
            } else {
                empty_state(
                    ui,
                    "Transcript is on the right",
                    "Each prompt and stub reply is listed in the results pane.",
                );
            }
        }
        SidebarSection::Problems => empty_state(
            ui,
            "No problems",
            "When a check fails, it will be listed here. Nothing is failing.",
        ),
    }
}

fn nav_row(
    ui: &mut egui::Ui,
    studio: &mut Studio,
    label: &str,
    tip: &str,
    section: SidebarSection,
) {
    let on = studio.section == section;
    let tucked = studio.sidebar_tucked;
    let width = if tucked {
        ROW_H
    } else {
        ui.available_width().max(ROW_H)
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    paint_menu_state(ui, rect, &response, on);
    let text_color = if on || response.hovered() || response.has_focus() {
        TEXT
    } else {
        MUTED
    };
    let (pos, align) = if tucked {
        (rect.center(), Align2::CENTER_CENTER)
    } else {
        (
            pos2(rect.left() + PAD, rect.center().y),
            Align2::LEFT_CENTER,
        )
    };
    ui.painter().text(
        pos,
        align,
        label,
        egui::FontId::proportional(14.0),
        text_color,
    );
    if response.clicked() {
        studio.section = section;
    }
    response.on_hover_text(tip);
}

fn info_button(ui: &mut egui::Ui, studio: &mut Studio) {
    let tucked = studio.sidebar_tucked;
    let width = ui.available_width().max(ROW_H);
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    paint_menu_state(ui, rect, &response, studio.map_open);
    let color = if studio.map_open || response.hovered() || response.has_focus() {
        TEXT
    } else {
        MUTED
    };
    let mark = if tucked {
        rect.center()
    } else {
        pos2(rect.left() + PAD + 7.0, rect.center().y)
    };
    ui.painter()
        .circle_stroke(mark, 6.0, Stroke::new(1.0, color));
    ui.painter().text(
        mark,
        Align2::CENTER_CENTER,
        "i",
        egui::FontId::proportional(12.0),
        color,
    );
    if !tucked {
        ui.painter().text(
            pos2(rect.left() + PAD + 20.0, rect.center().y),
            Align2::LEFT_CENTER,
            "Module map",
            egui::FontId::proportional(14.0),
            if studio.map_open { TEXT } else { MUTED },
        );
    }
    if response.clicked() {
        studio.toggle_map();
    }
    response.on_hover_text(if studio.map_open {
        "Close the module map"
    } else {
        "Open the module map"
    });
}

fn project_shell(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.label(RichText::new("Launcher").size(12.0).color(MUTED));
    for index in 0..studio.launcher.projects.len() {
        let name = studio.launcher.projects[index].clone();
        let on = studio.launcher.selected == Some(index);
        if ui.selectable_label(on, name).clicked() {
            studio.launcher.select(index);
        }
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Inspector").size(12.0).color(MUTED));
    let selected = studio
        .inspector
        .entity_bits
        .and_then(mer_ecs::Entity::from_bits)
        .is_some();
    ui.label(
        RichText::new(studio.inspector.selection_label())
            .size(13.0)
            .color(if selected { TEXT } else { MUTED }),
    );
    if selected {
        for component in &studio.inspector.components {
            ui.label(RichText::new(component).size(13.0).color(TEXT));
        }
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Cvars").size(12.0).color(MUTED));
    for (name, value) in &studio.cvars.rows {
        ui.label(
            RichText::new(format!("{name}  {value}"))
                .size(13.0)
                .color(TEXT),
        );
    }
    ui.add_space(8.0);
    ui.label(RichText::new("PIE").size(12.0).color(MUTED));
    let pie = if studio.pie.running {
        format!("running · {} ticks", studio.pie.ticks)
    } else {
        format!("stopped · {} ticks", studio.pie.ticks)
    };
    ui.label(RichText::new(pie).size(13.0).color(TEXT));
    let play = if studio.pie.running { "Stop" } else { "Play" };
    if ui.selectable_label(studio.pie.running, play).clicked() {
        if studio.pie.running {
            studio.pie.stop();
        } else {
            studio.pie.start();
        }
    }
    if ui.selectable_label(false, "Step").clicked() {
        studio.step_pie();
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Systems").size(12.0).color(MUTED));
    for name in &studio.system_names {
        ui.label(RichText::new(name).size(13.0).color(TEXT));
    }
    for conflict in &studio.system_conflicts {
        ui.label(RichText::new(conflict).size(12.0).color(MUTED));
    }
}

fn empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    ui.label(RichText::new(title).size(14.0).color(TEXT));
    ui.add_space(4.0);
    ui.label(RichText::new(body).size(12.0).color(MUTED));
}

struct MeshDrags {
    camera: Vec2,
    light: Vec2,
}

fn mesh_view_image(ui: &mut egui::Ui, studio: &Studio) -> MeshDrags {
    let Some(handle) = &studio.mesh_texture else {
        return MeshDrags {
            camera: Vec2::ZERO,
            light: Vec2::ZERO,
        };
    };
    let (frame_w, frame_h) = studio
        .mesh_view
        .as_ref()
        .map(|frame| (frame.width as f32, frame.height as f32))
        .unwrap_or((1.0, 1.0));
    ui.label(RichText::new("View").size(12.0).color(MUTED));
    ui.add_space(4.0);
    let width = ui.available_width();
    let height = (width * frame_h / frame_w).min(ui.available_height() * 0.62);
    let response = ui.add(
        egui::Image::new(handle)
            .fit_to_exact_size(vec2(width, height.max(32.0)))
            .corner_radius(RADIUS as u8)
            .sense(Sense::drag()),
    );
    let response = response.on_hover_cursor(egui::CursorIcon::Grab);
    ui.add_space(8.0);
    let light = light_row(ui);
    ui.add_space(12.0);
    MeshDrags {
        camera: view_drag_delta(ui, &response),
        light: view_drag_delta(ui, &light),
    }
}

fn light_row(ui: &mut egui::Ui) -> egui::Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::drag());
    let swatch = Rect::from_center_size(pos2(rect.left() + 6.0, rect.center().y), vec2(8.0, 8.0));
    ui.painter()
        .rect_filled(swatch, 2.0, Color32::from_rgb(236, 186, 96));
    ui.painter().text(
        pos2(rect.left() + 18.0, rect.center().y),
        Align2::LEFT_CENTER,
        "Light",
        egui::FontId::proportional(12.0),
        MUTED,
    );
    response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
}

/// Motion since the last frame while this view is orbiting.
///
/// A release can land in the same frame as the last motion. `drag_delta`
/// is empty on that frame, so the release still counts the pointer motion.
fn view_drag_delta(ui: &egui::Ui, response: &egui::Response) -> Vec2 {
    if response.dragged() {
        return response.drag_delta();
    }
    if response.drag_stopped() {
        return ui.input(|input| input.pointer.delta());
    }
    Vec2::ZERO
}

fn ensure_mesh_texture(ctx: &egui::Context, studio: &mut Studio) {
    if studio.mesh_texture.is_some() {
        return;
    }
    let Some(frame) = &studio.mesh_view else {
        return;
    };
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [frame.width as usize, frame.height as usize],
        &frame.rgba,
    );
    studio.mesh_texture = Some(ctx.load_texture("mesh-view", image, egui::TextureOptions::NEAREST));
}

fn intent(ui: &mut egui::Ui, studio: &mut Studio) {
    let title = match studio.kind {
        IntentKind::Ask => "Ask",
        IntentKind::Task => "Task",
    };
    let meta = "Assistant";
    pane_header(ui, title, meta);

    let full = ui.available_rect_before_wrap();
    let dock_h = 148.0;
    let split = (full.bottom() - dock_h).max(full.top() + 72.0);
    // A horizontal row starts only one control tall, which clips the scroll area.
    let body = Rect::from_min_max(
        pos2(full.left() + 16.0, full.top()),
        pos2(full.right() - 16.0, split),
    );
    let dock = Rect::from_min_max(pos2(full.left(), split), full.right_bottom());

    ensure_mesh_texture(ui.ctx(), studio);
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        let drag = mesh_view_image(ui, studio);
        if drag.camera.x != 0.0 || drag.camera.y != 0.0 {
            studio.orbit_view(drag.camera.x, drag.camera.y);
        }
        if drag.light.x != 0.0 {
            studio.move_view_light(drag.light.x);
        }
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(turn) = &studio.latest {
                    turn_card(ui, turn);
                } else {
                    empty_state(
                        ui,
                        "Start with a prompt",
                        "Ask a question, or switch to Task and describe a change. Send records a local stub: intake, a plan, a sandbox note, and an approval line.",
                    );
                }
            });
    });

    ui.scope_builder(egui::UiBuilder::new().max_rect(dock), |ui| {
        hairline(ui);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.vertical(|ui| {
                let inner = (ui.available_width() - 16.0).max(40.0);
                ui.set_width(inner);
                Frame::new()
                    .fill(CANVAS)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(RADIUS as u8)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        let hint = match studio.kind {
                            IntentKind::Ask => "Ask about the studio",
                            IntentKind::Task => "Describe the change",
                        };
                        let response = ui.add(
                            egui::TextEdit::multiline(&mut studio.draft)
                                .hint_text(hint)
                                .desired_width(f32::INFINITY)
                                .desired_rows(3)
                                .frame(Frame::NONE)
                                .margin(egui::Margin::same(0)),
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Local only. No model, no network.")
                                    .size(12.0)
                                    .color(MUTED),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let ready = !studio.draft.trim().is_empty();
                                let clicked = primary_button(ui, "Send", ready).clicked();
                                let enter = response.has_focus()
                                    && ui.input(|input| {
                                        input.key_pressed(egui::Key::Enter)
                                            && !input.modifiers.shift
                                    });
                                if clicked || enter {
                                    while studio.draft.ends_with('\n') {
                                        studio.draft.pop();
                                    }
                                    studio.submit();
                                }
                            });
                        });
                    });
            });
        });
    });
}

fn turn_card(ui: &mut egui::Ui, turn: &StubTurn) {
    caption(ui, "You");
    ui.label(
        RichText::new(turn.intake.prompt.as_str())
            .size(14.0)
            .color(TEXT),
    );
    ui.add_space(12.0);
    caption(ui, "Agent");
    ui.label(
        RichText::new("Recorded locally. Nothing was sent to a model.")
            .size(14.0)
            .color(TEXT),
    );
    ui.add_space(10.0);
    Frame::new()
        .fill(CANVAS)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(RADIUS as u8)
        .inner_margin(12.0)
        .show(ui, |ui| {
            scan_row(ui, "Plan", turn.plan.rationale.as_str());
            ui.add_space(8.0);
            scan_row(ui, "Sandbox", turn.sandbox.note.as_str());
            ui.add_space(8.0);
            scan_row(ui, "Approval", turn.approval.line.as_str());
        });
}

fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(MUTED));
    ui.add_space(2.0);
}

fn scan_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(RichText::new(label).size(12.0).color(MUTED));
    ui.label(RichText::new(value).size(14.0).color(TEXT));
}

fn primary_button(ui: &mut egui::Ui, label: &str, ready: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(84.0, 32.0), Sense::click());
    let fill = if !ready {
        RAISED
    } else if response.hovered() || response.has_focus() {
        PRIMARY_HOVER
    } else {
        PRIMARY
    };
    let fg = if ready { ON_PRIMARY } else { MUTED };
    let stroke = if response.has_focus() {
        Stroke::new(2.0, FOCUS)
    } else {
        Stroke::NONE
    };
    paint_round(ui, rect, fill, stroke);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(14.0),
        fg,
    );
    response.on_hover_text("Record a local stub reply")
}

fn results(ui: &mut egui::Ui, studio: &mut Studio) {
    let meta = if studio.log.is_empty() { "Empty" } else { "" };
    if pane_header_bar(ui, "Output", meta, Some("Hide output (Ctrl+J)")) {
        studio.toggle_right();
    }
    let area = content_rect(ui);
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        content_browser(ui, studio);
        if studio.log.is_empty() {
            empty_state(
                ui,
                "Output log",
                "Write a prompt in the middle pane and press Send. The prompt and the stub reply will show up here.",
            );
            return;
        }
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for line in &studio.log {
                    match line {
                        LogLine::Person(text) => log_block(ui, "You", text),
                        LogLine::Agent(text) => log_block(ui, "Agent", text),
                    }
                    ui.add_space(12.0);
                }
            });
    });
}

fn content_browser(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.label(
        RichText::new(format!("Template  {}", studio.content.template))
            .size(12.0)
            .color(MUTED),
    );
    for index in 0..studio.content.paths.len() {
        let path = studio.content.paths[index].clone();
        if ui.selectable_label(false, path).clicked() {
            studio.open_content(index);
        }
    }
    if let Some(mesh) = &studio.content_mesh {
        ui.label(
            RichText::new(format!(
                "{}  {} vertices  {} triangles",
                mesh.name,
                mesh.positions.len(),
                mesh.triangle_count()
            ))
            .size(12.0)
            .color(TEXT),
        );
    }
    if ui.selectable_label(false, "Undo").clicked() {
        studio.undo.undo();
    }
    for placed in &studio.viewport.placed {
        let (x, z) = mer_editor_world::project_top(placed.position);
        let lights = mer_editor_world::lights_at(&studio.viewport.lights, placed.position);
        ui.label(
            RichText::new(format!(
                "{}  {:.0}, {:.0}  lights {}",
                placed.name,
                x,
                z,
                lights.len()
            ))
            .size(12.0)
            .color(TEXT),
        );
    }
    ui.add_space(8.0);
}

fn log_block(ui: &mut egui::Ui, who: &str, text: &str) {
    ui.label(RichText::new(who).size(12.0).color(MUTED));
    ui.add_space(2.0);
    for line in text.lines() {
        if line.is_empty() {
            ui.add_space(6.0);
        } else {
            ui.label(RichText::new(line).size(14.0).color(TEXT));
        }
    }
}

fn content_rect(ui: &egui::Ui) -> Rect {
    let area = ui.available_rect_before_wrap();
    Rect::from_min_max(
        pos2(area.left() + CONTENT, area.top()),
        pos2(area.right() - CONTENT, area.bottom() - PAD),
    )
}

fn inset_rect(rect: Rect, pad: f32) -> Rect {
    Rect::from_min_max(
        pos2(rect.left() + pad, rect.top() + pad),
        pos2(rect.right() - pad, rect.bottom() - pad),
    )
}

fn paint_round(ui: &egui::Ui, rect: Rect, fill: Color32, stroke: Stroke) {
    ui.painter().rect_filled(rect, RADIUS, fill);
    if stroke != Stroke::NONE {
        ui.painter()
            .rect_stroke(rect, RADIUS, stroke, egui::StrokeKind::Inside);
    }
}

struct Placed {
    id: &'static str,
    rect: Rect,
}

struct Band {
    layer: Layer,
    rect: Rect,
}

fn map_view(ui: &mut egui::Ui, studio: &mut Studio) {
    pane_header(ui, "Module map", "Foundation at the bottom");
    let area = ui.available_rect_before_wrap();
    let area = Rect::from_min_max(
        pos2(area.left() + 16.0, area.top()),
        pos2(area.right() - 16.0, area.bottom() - 8.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            ui.label(
                RichText::new("Seven layers. A line is a dependency. Hover brightens those lines. The ring is what this tree has built.")
                    .color(MUTED)
                    .size(12.0),
            );
            ui.add_space(8.0);
            ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                let width = ui.available_width().max(720.0);
                let (placed, bands, height) = layout(width);
                let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
                let origin = rect.min;
                let mut hover: Option<&'static str> = None;
                for node in &placed {
                    let screen = shift(node.rect, origin);
                    let response = ui.interact(screen, ui.id().with(node.id), Sense::click());
                    if response.hovered() {
                        hover = Some(node.id);
                    }
                    if response.clicked() {
                        studio.select_module(node.id);
                    }
                }
                let painter = ui.painter_at(rect);
                for band in &bands {
                    let fill = if band.layer.rank() % 2 == 0 { CANVAS } else { SURFACE };
                    painter.rect_filled(shift(band.rect, origin), 0.0, fill);
                    painter.text(
                        origin + band.rect.min.to_vec2() + vec2(12.0, 6.0),
                        Align2::LEFT_TOP,
                        band.layer.label(),
                        egui::FontId::proportional(12.0),
                        MUTED,
                    );
                }
                let selected = studio.selected_module.as_deref();
                let focus = hover.or(selected);
                let edge_list = crate::edges();
                for &(from, to) in &edge_list {
                    let Some(a) = placed.iter().find(|node| node.id == from) else { continue };
                    let Some(b) = placed.iter().find(|node| node.id == to) else { continue };
                    let hot = focus.is_some_and(|id| id == from || id == to);
                    let alpha = if focus.is_none() { 42 } else if hot { 200 } else { 14 };
                    let color = Color32::from_rgba_unmultiplied(186, 190, 196, alpha);
                    let start = origin + a.rect.center_bottom().to_vec2();
                    let end = origin + b.rect.center_top().to_vec2();
                    stroke_curve(&painter, start, end, color);
                }
                for node in &placed {
                    let module = crate::module_map::module(node.id).expect("node");
                    let screen = shift(node.rect, origin);
                    let hot = focus.is_some_and(|id| id == node.id);
                    let selected_node = selected == Some(node.id);
                    let linked = focus.is_some_and(|id| {
                        id == node.id
                            || edge_list.iter().any(|(from, to)| {
                                (*from == id && *to == node.id) || (*to == id && *from == node.id)
                            })
                    });
                    let faded = focus.is_some() && !linked && !hot;
                    let fill = if faded { CANVAS } else { RAISED };
                    let stroke_color = if selected_node || hot { BORDER_STRONG } else { BORDER };
                    painter.rect_filled(screen, RADIUS, fill);
                    painter.rect_stroke(screen, RADIUS, Stroke::new(1.0, stroke_color), egui::StrokeKind::Inside);
                    let ring_center = pos2(screen.left() + 16.0, screen.center().y);
                    paint_ring(&painter, ring_center, module.status, faded);
                    let name_color = if faded { DIM } else { TEXT };
                    painter.text(
                        pos2(screen.left() + 30.0, screen.center().y),
                        Align2::LEFT_CENTER,
                        module.name,
                        egui::FontId::proportional(13.0),
                        name_color,
                    );
                }
                legend(&painter, origin + vec2(12.0, height - 28.0));
            });
    });
}

fn layout(width: f32) -> (Vec<Placed>, Vec<Band>, f32) {
    let node_w = 150.0;
    let node_h = 40.0;
    let gap_x = 8.0;
    let gap_y = 8.0;
    let pad = 12.0;
    let label_h = 24.0;
    let usable = (width - pad * 2.0).max(node_w);
    let cols = ((usable + gap_x) / (node_w + gap_x)).floor().max(1.0) as usize;
    let mut y = 4.0;
    let mut placed = Vec::new();
    let mut bands = Vec::new();
    for layer in Layer::top_to_bottom() {
        let band_top = y;
        y += label_h;
        let nodes: Vec<_> = modules()
            .iter()
            .filter(|module| module.layer == layer)
            .collect();
        for (index, module) in nodes.iter().enumerate() {
            let col = index % cols;
            let row = index / cols;
            let x = pad + col as f32 * (node_w + gap_x);
            let ny = y + row as f32 * (node_h + gap_y);
            placed.push(Placed {
                id: module.id,
                rect: Rect::from_min_size(pos2(x, ny), vec2(node_w, node_h)),
            });
        }
        let rows = nodes.len().div_ceil(cols).max(1);
        y += rows as f32 * (node_h + gap_y) + 8.0;
        bands.push(Band {
            layer,
            rect: Rect::from_min_max(pos2(0.0, band_top), pos2(width, y)),
        });
    }
    let height = y + 36.0;
    (placed, bands, height)
}

fn shift(rect: Rect, origin: Pos2) -> Rect {
    rect.translate(origin.to_vec2())
}

fn stroke_curve(painter: &egui::Painter, start: Pos2, end: Pos2, color: Color32) {
    let dy = (end.y - start.y).abs().max(24.0) * 0.45;
    let c1 = if end.y >= start.y {
        pos2(start.x, start.y + dy)
    } else {
        pos2(start.x, start.y - dy)
    };
    let c2 = if end.y >= start.y {
        pos2(end.x, end.y - dy)
    } else {
        pos2(end.x, end.y + dy)
    };
    let steps = 16;
    let mut prev = start;
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        let next = cubic(start, c1, c2, end, t);
        painter.line_segment([prev, next], Stroke::new(1.0, color));
        prev = next;
    }
}

fn cubic(p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2, t: f32) -> Pos2 {
    let u = 1.0 - t;
    let b0 = u * u * u;
    let b1 = 3.0 * u * u * t;
    let b2 = 3.0 * u * t * t;
    let b3 = t * t * t;
    pos2(
        b0 * p0.x + b1 * p1.x + b2 * p2.x + b3 * p3.x,
        b0 * p0.y + b1 * p1.y + b2 * p2.y + b3 * p3.y,
    )
}

fn paint_ring(painter: &egui::Painter, center: Pos2, progress: Progress, faded: bool) {
    let track = if faded {
        Color32::from_rgb(42, 44, 48)
    } else {
        Color32::from_rgb(72, 76, 82)
    };
    painter.circle_stroke(center, 7.0, Stroke::new(1.5, track));
    let color = match progress {
        Progress::NotStarted => return,
        Progress::Stub => {
            if faded {
                Color32::from_rgb(92, 78, 56)
            } else {
                STUB
            }
        }
        Progress::V1 => {
            if faded {
                Color32::from_rgb(70, 74, 78)
            } else {
                RING_V1
            }
        }
    };
    let sweep = match progress {
        Progress::Stub => 3.4,
        Progress::V1 => std::f32::consts::TAU,
        Progress::NotStarted => 0.0,
    };
    stroke_arc(
        painter,
        center,
        7.0,
        -std::f32::consts::FRAC_PI_2,
        sweep,
        Stroke::new(1.5, color),
    );
}

fn stroke_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start: f32,
    sweep: f32,
    stroke: Stroke,
) {
    let steps = 20;
    let mut prev = center + Vec2::new(radius * start.cos(), radius * start.sin());
    for step in 1..=steps {
        let t = start + sweep * (step as f32 / steps as f32);
        let next = center + Vec2::new(radius * t.cos(), radius * t.sin());
        painter.line_segment([prev, next], stroke);
        prev = next;
    }
}

fn legend(painter: &egui::Painter, origin: Pos2) {
    painter.text(
        origin,
        Align2::LEFT_CENTER,
        "Not started",
        egui::FontId::proportional(12.0),
        MUTED,
    );
    paint_ring(
        painter,
        origin + vec2(92.0, 0.0),
        Progress::NotStarted,
        false,
    );
    painter.text(
        origin + vec2(112.0, 0.0),
        Align2::LEFT_CENTER,
        "Stub",
        egui::FontId::proportional(12.0),
        MUTED,
    );
    paint_ring(painter, origin + vec2(156.0, 0.0), Progress::Stub, false);
    painter.text(
        origin + vec2(176.0, 0.0),
        Align2::LEFT_CENTER,
        "v1",
        egui::FontId::proportional(12.0),
        MUTED,
    );
    paint_ring(painter, origin + vec2(204.0, 0.0), Progress::V1, false);
}

fn detail(ui: &mut egui::Ui, studio: &mut Studio) {
    if pane_header_bar(ui, "Detail", "", Some("Hide detail (Ctrl+J)")) {
        studio.toggle_right();
    }
    let area = content_rect(ui);
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let Some(id) = studio.selected_module.as_deref() else {
                    empty_state(
                        ui,
                        "No module selected",
                        "Click a module. Esc closes the map. The ring is the work in this tree, not the maturity a later phase still plans.",
                    );
                    return;
                };
                let Some(module) = crate::module_map::module(id) else {
                    return;
                };
                ui.label(RichText::new(module.name).strong().size(16.0).color(TEXT));
                ui.label(
                    RichText::new(module.crate_name)
                        .size(12.0)
                        .color(MUTED)
                        .monospace(),
                );
                ui.add_space(PAD);
                ui.label(RichText::new(module.summary).size(14.0).color(TEXT));
                ui.add_space(12.0);
                row(ui, "Layer", module.layer.label());
                row(ui, "Progress", module.status.label());
                let plan = module
                    .phase1_plan
                    .map(Progress::label)
                    .unwrap_or("Not in this phase");
                row(ui, "Phase 1 plan", plan);
                if let Some(note) = module.depends_note {
                    ui.add_space(PAD);
                    ui.label(RichText::new(note).size(12.0).color(MUTED));
                }
                ui.add_space(12.0);
                caption(ui, "Depends on");
                let deps = depends_on(id);
                if deps.is_empty() {
                    ui.label(
                        RichText::new("Nothing. This sits on the bottom of the graph.")
                            .size(14.0)
                            .color(TEXT),
                    );
                } else {
                    for dep in deps {
                        dep_line(ui, dep);
                    }
                }
                ui.add_space(PAD);
                caption(ui, "Depended on by");
                let users = depended_on_by(id);
                if users.is_empty() {
                    ui.label(
                        RichText::new("Nothing in the map uses this yet.")
                            .size(14.0)
                            .color(TEXT),
                    );
                } else {
                    for dep in users {
                        dep_line(ui, dep);
                    }
                }
            });
    });
}

fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(MUTED));
        ui.label(RichText::new(value).size(14.0).color(TEXT));
    });
}

fn dep_line(ui: &mut egui::Ui, module: &Module) {
    ui.horizontal(|ui| {
        let color = match module.status {
            Progress::NotStarted => DIM,
            Progress::Stub => STUB,
            Progress::V1 => RING_V1,
        };
        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 22.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.5, color);
        ui.label(RichText::new(module.name).size(14.0).color(TEXT));
        ui.label(RichText::new(module.status.label()).size(12.0).color(MUTED));
    });
}
