use egui::{
    pos2, vec2, Align, Align2, Color32, Frame, Layout, Pos2, Rect, RichText, ScrollArea, Sense, Stroke,
    Vec2,
};

use mer_agents::IntentKind;

use crate::module_map::{depended_on_by, depends_on, modules, Layer, Module, Progress};
use crate::studio::{LogLine, SidebarSection, Studio};

const NIGHT: Color32 = Color32::from_rgb(12, 14, 18);
const PANEL: Color32 = Color32::from_rgb(18, 22, 28);
const BAND: Color32 = Color32::from_rgb(16, 20, 26);
const BAND_ALT: Color32 = Color32::from_rgb(20, 24, 31);
const LINE: Color32 = Color32::from_rgb(46, 54, 66);
const TEXT: Color32 = Color32::from_rgb(214, 218, 224);
const MUTED: Color32 = Color32::from_rgb(132, 140, 152);
const CYAN: Color32 = Color32::from_rgb(78, 214, 196);
const AMBER: Color32 = Color32::from_rgb(214, 168, 92);
const DIM: Color32 = Color32::from_rgb(86, 94, 108);

pub fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    let ctx = ui.ctx().clone();
    apply_theme(&ctx);
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) && studio.map_open {
        studio.close_map();
    }
    if ctx.input(|input| input.modifiers.command && input.key_pressed(egui::Key::B)) {
        studio.toggle_sidebar();
    }

    egui::Panel::top("toolbar").exact_size(36.0).show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new("Meridian").color(CYAN).strong());
            ui.label(RichText::new("Studio").color(TEXT));
            ui.add_space(16.0);
            ui.label(RichText::new("Workspace  Level design").color(MUTED));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kind_button(ui, "Task", studio.kind == IntentKind::Task).clicked() {
                    studio.kind = IntentKind::Task;
                }
                if kind_button(ui, "Ask", studio.kind == IntentKind::Ask).clicked() {
                    studio.kind = IntentKind::Ask;
                }
            });
        });
    });

    egui::Panel::top("tabs").exact_size(32.0).show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            let mark = if studio.latest.is_some() { "●" } else { "○" };
            let title = match studio.kind {
                IntentKind::Ask => "Ask",
                IntentKind::Task => "Task",
            };
            ui.label(RichText::new(format!("{mark}  {title} · studio")).color(TEXT));
            ui.label(RichText::new(tab_status(studio)).color(MUTED));
        });
    });

    egui::Panel::bottom("status").exact_size(26.0).show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            let side = if studio.sidebar_tucked { "tucked" } else { "open" };
            ui.label(
                RichText::new(format!(
                    "Ready    kernel {} tick    sidebar {side}    agent stub, no network",
                    studio.kernel_ticks
                ))
                .color(MUTED)
                .size(12.0),
            );
        });
    });

    let side_w = if studio.sidebar_tucked { 48.0 } else { 280.0 };
    egui::Panel::left("sidebar").exact_size(side_w).resizable(false).show(ui, |ui| {
        sidebar(ui, studio);
    });

    if studio.map_open {
        egui::Panel::right("map-detail").exact_size(340.0).resizable(false).show(ui, |ui| {
            detail(ui, studio);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            map_view(ui, studio);
        });
    } else {
        egui::Panel::left("intent").exact_size(400.0).resizable(false).show(ui, |ui| {
            intent(ui, studio);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            results(ui, studio);
        });
    }
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = PANEL;
    visuals.panel_fill = PANEL;
    visuals.extreme_bg_color = NIGHT;
    visuals.faint_bg_color = NIGHT;
    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.fg_stroke.color = TEXT;
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(28, 34, 42);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(32, 48, 50);
    visuals.widgets.active.bg_fill = Color32::from_rgb(28, 58, 54);
    visuals.selection.bg_fill = Color32::from_rgb(28, 64, 60);
    visuals.hyperlink_color = CYAN;
    visuals.override_text_color = Some(TEXT);
    ctx.set_visuals(visuals);
}

fn kind_button(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let text = if on { RichText::new(label).color(CYAN) } else { RichText::new(label).color(MUTED) };
    ui.add(egui::Button::new(text).fill(if on { Color32::from_rgb(24, 40, 40) } else { PANEL }))
}

fn tab_status(studio: &Studio) -> &'static str {
    if studio.latest.is_some() { "done" } else { "idle" }
}

fn sidebar(ui: &mut egui::Ui, studio: &mut Studio) {
    let full = ui.available_rect_before_wrap();
    let footer_h = if studio.sidebar_tucked { 44.0 } else { 78.0 };
    let split = (full.bottom() - footer_h).max(full.top());
    let body = Rect::from_min_max(full.left_top(), pos2(full.right(), split));
    let footer = Rect::from_min_max(pos2(full.left(), split), full.right_bottom());
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        ui.add_space(8.0);
        if studio.sidebar_tucked {
            icon(ui, studio, "P", SidebarSection::Project);
            icon(ui, studio, "L", SidebarSection::Log);
            icon(ui, studio, "!", SidebarSection::Problems);
        } else {
            ui.label(RichText::new("PROJECT").color(MUTED).size(11.0));
            section_button(ui, studio, "Project", SidebarSection::Project);
            section_button(ui, studio, "Log", SidebarSection::Log);
            section_button(ui, studio, "Problems", SidebarSection::Problems);
            ui.add_space(12.0);
            match studio.section {
                SidebarSection::Project => {
                    ui.label(RichText::new("Meridian").color(TEXT));
                    ui.label(RichText::new("Milestone 1 shell. No game is loaded.").color(MUTED).size(12.0));
                }
                SidebarSection::Log => {
                    ui.label(RichText::new("The transcript is in the results pane.").color(MUTED).size(12.0));
                }
                SidebarSection::Problems => {
                    ui.label(RichText::new("No problems.").color(MUTED).size(12.0));
                }
            }
        }
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(footer), |ui| {
        ui.separator();
        if !studio.sidebar_tucked {
            ui.label(RichText::new("Meridian").color(MUTED).size(12.0));
        }
        info_button(ui, studio);
    });
}

fn section_button(ui: &mut egui::Ui, studio: &mut Studio, label: &str, section: SidebarSection) {
    let on = studio.section == section;
    let text = if on { RichText::new(label).color(CYAN) } else { RichText::new(label).color(TEXT) };
    if ui.add(egui::Button::new(text).fill(PANEL).frame(false)).clicked() {
        studio.section = section;
    }
}

fn icon(ui: &mut egui::Ui, studio: &mut Studio, label: &str, section: SidebarSection) {
    let on = studio.section == section;
    let text = RichText::new(label).color(if on { CYAN } else { MUTED });
    if ui.add(egui::Button::new(text).frame(false)).clicked() {
        studio.section = section;
    }
}

fn info_button(ui: &mut egui::Ui, studio: &mut Studio) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 32.0), Sense::click());
    let center = if studio.sidebar_tucked {
        rect.center()
    } else {
        pos2(rect.left() + 18.0, rect.center().y)
    };
    let painter = ui.painter();
    let stroke = if studio.map_open || response.hovered() { CYAN } else { MUTED };
    if studio.map_open {
        painter.circle_filled(center, 11.0, Color32::from_rgb(24, 48, 46));
    }
    painter.circle_stroke(center, 11.0, Stroke::new(1.0, stroke));
    painter.text(center, Align2::CENTER_CENTER, "i", egui::FontId::proportional(14.0), stroke);
    if !studio.sidebar_tucked {
        painter.text(
            pos2(center.x + 22.0, center.y),
            Align2::LEFT_CENTER,
            "Module map",
            egui::FontId::proportional(13.0),
            if studio.map_open { CYAN } else { TEXT },
        );
    }
    if response.clicked() {
        studio.toggle_map();
    }
    response.on_hover_text("Open the module map");
}

fn intent(ui: &mut egui::Ui, studio: &mut Studio) {
    ui.add_space(8.0);
    let title = match studio.kind {
        IntentKind::Ask => "Ask",
        IntentKind::Task => "Task",
    };
    ui.label(RichText::new(title).strong().size(18.0));
    ui.label(RichText::new("One thread. Nothing here calls a model.").color(MUTED).size(12.0));
    ui.separator();
    let composer_h = 72.0;
    let body_h = (ui.available_height() - composer_h).max(40.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), body_h), Layout::top_down(Align::Min), |ui| {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if studio.latest.is_none() {
                ui.label(RichText::new("Type a request below. The stub records intake, a plan, a sandbox note, and an approval line.").color(MUTED));
            }
            if let Some(turn) = &studio.latest {
                ui.label(RichText::new("You").color(MUTED).size(11.0));
                ui.label(turn.intake.prompt.as_str());
                ui.add_space(8.0);
                ui.label(RichText::new("Agent").color(CYAN).size(11.0));
                for line in turn.reply.lines() {
                    ui.label(line);
                }
                ui.add_space(8.0);
                Frame::new().fill(NIGHT).stroke(Stroke::new(1.0, LINE)).inner_margin(10.0).show(ui, |ui| {
                    ui.label(RichText::new("Plan").color(AMBER).size(12.0));
                    ui.label(turn.plan.rationale.as_str());
                    ui.add_space(6.0);
                    ui.label(turn.sandbox.note.as_str());
                    ui.add_space(6.0);
                    ui.label(turn.approval.line.as_str());
                });
            }
        });
    });
    ui.separator();
    let hint = match studio.kind {
        IntentKind::Ask => "Ask about the selection",
        IntentKind::Task => "Describe the change",
    };
    let response = ui.add(
        egui::TextEdit::singleline(&mut studio.draft).hint_text(hint).desired_width(f32::INFINITY),
    );
    let send = ui.button("Send").clicked()
        || (response.lost_focus() && ui.ctx().input(|input| input.key_pressed(egui::Key::Enter)));
    if send {
        studio.submit();
    }
}

fn results(ui: &mut egui::Ui, studio: &Studio) {
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Log").color(CYAN));
        ui.label(RichText::new("Inspector").color(DIM));
    });
    ui.separator();
    if studio.log.is_empty() {
        ui.label(RichText::new("Nothing selected.").color(MUTED));
        ui.label(RichText::new("Prompts and stub replies land here.").color(MUTED).size(12.0));
        return;
    }
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for line in &studio.log {
            match line {
                LogLine::Person(text) => {
                    ui.label(RichText::new("you").color(MUTED).size(11.0));
                    ui.label(text.as_str());
                }
                LogLine::Agent(text) => {
                    ui.label(RichText::new("agent").color(CYAN).size(11.0));
                    ui.label(text.as_str());
                }
            }
            ui.add_space(8.0);
        }
    });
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
    ui.add_space(6.0);
    ui.label(RichText::new("Module map").strong().size(18.0));
    ui.label(
        RichText::new("Seven layers, foundation at the bottom. Edges point at what a module depends on. Phase 1 progress is the ring.")
            .color(MUTED)
            .size(12.0),
    );
    ui.add_space(4.0);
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
            let fill = if band.layer.rank() % 2 == 0 { BAND } else { BAND_ALT };
            painter.rect_filled(shift(band.rect, origin), 0.0, fill);
            painter.text(
                origin + band.rect.min.to_vec2() + vec2(12.0, 4.0),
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
            let alpha = if focus.is_none() { 36 } else if hot { 210 } else { 10 };
            let color = Color32::from_rgba_unmultiplied(120, 190, 180, alpha);
            let start = origin + a.rect.center_bottom().to_vec2();
            let end = origin + b.rect.center_top().to_vec2();
            stroke_curve(&painter, start, end, color);
        }
        for node in &placed {
            let module = crate::module_map::module(node.id).expect("node");
            let screen = shift(node.rect, origin);
            let hot = focus.is_some_and(|id| id == node.id);
            let linked = focus.is_some_and(|id| {
                id == node.id
                    || edge_list.iter().any(|(from, to)| {
                        (*from == id && *to == node.id) || (*to == id && *from == node.id)
                    })
            });
            let faded = focus.is_some() && !linked && !hot;
            let fill = if faded { Color32::from_rgb(18, 22, 28) } else { Color32::from_rgb(24, 30, 38) };
            let stroke_color = if hot || selected == Some(node.id) { CYAN } else { LINE };
            painter.rect_filled(screen, 6.0, fill);
            painter.rect_stroke(screen, 6.0, Stroke::new(1.0, stroke_color), egui::StrokeKind::Inside);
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
}

fn layout(width: f32) -> (Vec<Placed>, Vec<Band>, f32) {
    let node_w = 138.0;
    let node_h = 36.0;
    let gap_x = 8.0;
    let gap_y = 8.0;
    let pad = 12.0;
    let label_h = 22.0;
    let usable = (width - pad * 2.0).max(node_w);
    let cols = ((usable + gap_x) / (node_w + gap_x)).floor().max(1.0) as usize;
    let mut y = 4.0;
    let mut placed = Vec::new();
    let mut bands = Vec::new();
    for layer in Layer::top_to_bottom() {
        let band_top = y;
        y += label_h;
        let nodes: Vec<_> = modules().iter().filter(|module| module.layer == layer).collect();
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
    let c1 = if end.y >= start.y { pos2(start.x, start.y + dy) } else { pos2(start.x, start.y - dy) };
    let c2 = if end.y >= start.y { pos2(end.x, end.y - dy) } else { pos2(end.x, end.y + dy) };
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
    let track = if faded { Color32::from_rgb(40, 46, 54) } else { DIM };
    painter.circle_stroke(center, 7.0, Stroke::new(1.5, track));
    let color = match progress {
        Progress::NotStarted => return,
        Progress::Stub => {
            if faded { Color32::from_rgb(90, 74, 48) } else { AMBER }
        }
        Progress::V1 => {
            if faded { Color32::from_rgb(40, 80, 76) } else { CYAN }
        }
    };
    let sweep = match progress {
        Progress::Stub => 3.4,
        Progress::V1 => std::f32::consts::TAU,
        Progress::NotStarted => 0.0,
    };
    stroke_arc(painter, center, 7.0, -std::f32::consts::FRAC_PI_2, sweep, Stroke::new(2.0, color));
}

fn stroke_arc(painter: &egui::Painter, center: Pos2, radius: f32, start: f32, sweep: f32, stroke: Stroke) {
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
    painter.text(origin, Align2::LEFT_CENTER, "Not started", egui::FontId::proportional(12.0), MUTED);
    paint_ring(painter, origin + vec2(92.0, 0.0), Progress::NotStarted, false);
    painter.text(origin + vec2(112.0, 0.0), Align2::LEFT_CENTER, "Stub", egui::FontId::proportional(12.0), MUTED);
    paint_ring(painter, origin + vec2(156.0, 0.0), Progress::Stub, false);
    painter.text(origin + vec2(176.0, 0.0), Align2::LEFT_CENTER, "v1", egui::FontId::proportional(12.0), MUTED);
    paint_ring(painter, origin + vec2(204.0, 0.0), Progress::V1, false);
}

fn detail(ui: &mut egui::Ui, studio: &Studio) {
    ui.add_space(8.0);
    ui.label(RichText::new("Detail").color(MUTED).size(12.0));
    let Some(id) = studio.selected_module.as_deref() else {
        ui.add_space(8.0);
        ui.label("Click a module.");
        ui.label(RichText::new("The ring is the work in this tree, not the maturity the phase still plans to reach.").color(MUTED).size(12.0));
        return;
    };
    let Some(module) = crate::module_map::module(id) else {
        return;
    };
    ui.label(RichText::new(module.name).strong().size(20.0));
    ui.label(RichText::new(module.crate_name).color(CYAN).size(13.0));
    ui.add_space(6.0);
    ui.label(module.summary);
    ui.add_space(8.0);
    row(ui, "Layer", module.layer.label());
    row(ui, "Phase 1 progress", module.status.label());
    let plan = module.phase1_plan.map(Progress::label).unwrap_or("Not in this phase");
    row(ui, "Phase 1 plan", plan);
    if let Some(note) = module.depends_note {
        ui.add_space(6.0);
        ui.label(RichText::new(note).color(MUTED).size(12.0));
    }
    ui.add_space(10.0);
    ui.label(RichText::new("Depends on").color(MUTED).size(12.0));
    let deps = depends_on(id);
    if deps.is_empty() {
        ui.label(RichText::new("Nothing. This sits on the bottom of the graph.").color(TEXT));
    } else {
        for dep in deps {
            dep_line(ui, dep);
        }
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Depended on by").color(MUTED).size(12.0));
    let users = depended_on_by(id);
    if users.is_empty() {
        ui.label(RichText::new("Nothing in the map uses this yet.").color(TEXT));
    } else {
        ScrollArea::vertical().id_salt("depended").show(ui, |ui| {
            for dep in users {
                dep_line(ui, dep);
            }
        });
    }
}

fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(MUTED).size(12.0));
        ui.label(value);
    });
}

fn dep_line(ui: &mut egui::Ui, module: &Module) {
    ui.horizontal(|ui| {
        let color = match module.status {
            Progress::NotStarted => DIM,
            Progress::Stub => AMBER,
            Progress::V1 => CYAN,
        };
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.5, color);
        ui.label(module.name);
        ui.label(RichText::new(module.status.label()).color(MUTED).size(11.0));
    });
}
