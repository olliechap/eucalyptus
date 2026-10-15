use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Vec2};

use crate::module_map::{depended_on_by, depends_on, modules, Layer, Module, Progress};
use crate::studio::Studio;
use crate::theme::{
    caption, content_rect, empty_state, row, BORDER, BORDER_STRONG, CANVAS, DIM, MUTED, PAD,
    RADIUS, RAISED, RING_V1, STUB, SURFACE, TEXT,
};

struct Placed {
    id: &'static str,
    rect: Rect,
}

struct Band {
    layer: Layer,
    rect: Rect,
}

pub(crate) fn map_view(ui: &mut egui::Ui, studio: &mut Studio) {
    let area = ui.available_rect_before_wrap();
    let area = Rect::from_min_max(
        pos2(area.left() + 16.0, area.top()),
        pos2(area.right() - 16.0, area.bottom() - 8.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        ui.add_space(4.0);
        ScrollArea::both()
            .id_salt("module-map")
            .auto_shrink([false, false])
            .show(ui, |ui| {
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
                    let fill = if band.layer.rank() % 2 == 0 {
                        CANVAS
                    } else {
                        SURFACE
                    };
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
                    let Some(a) = placed.iter().find(|node| node.id == from) else {
                        continue;
                    };
                    let Some(b) = placed.iter().find(|node| node.id == to) else {
                        continue;
                    };
                    let hot = focus.is_some_and(|id| id == from || id == to);
                    let alpha = if focus.is_none() {
                        42
                    } else if hot {
                        200
                    } else {
                        14
                    };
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
                    let stroke_color = if selected_node || hot {
                        BORDER_STRONG
                    } else {
                        BORDER
                    };
                    painter.rect_filled(screen, RADIUS, fill);
                    painter.rect_stroke(
                        screen,
                        RADIUS,
                        Stroke::new(1.0, stroke_color),
                        egui::StrokeKind::Inside,
                    );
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

pub(crate) fn detail(ui: &mut egui::Ui, studio: &mut Studio) {
    let area = content_rect(ui);
    ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
        ScrollArea::vertical()
            .id_salt("module-detail")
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
