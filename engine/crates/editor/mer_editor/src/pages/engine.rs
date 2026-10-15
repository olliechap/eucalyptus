//! Engine: every module from its spec, in layer bands from tooling down to foundation.

use egui::{pos2, vec2, Align2, Frame, Margin, Sense, Stroke, StrokeKind, Ui};
use mer_knowledge::ModuleSpec;

use crate::icons::Icon;
use crate::shell::{self, matches};
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    pub selected: Option<String>,
    filter: String,
    only: Option<bool>,
}

/// `L6 Tooling` gives 6. Specs without a layer sort last.
fn layer_of(spec: &ModuleSpec) -> u8 {
    spec.layer
        .trim_start_matches('L')
        .chars()
        .next()
        .and_then(|digit| digit.to_digit(10))
        .map_or(99, |digit| digit as u8)
}

fn layer_name(spec: &ModuleSpec) -> String {
    let name = spec.layer.split_once(' ').map_or("", |(_, name)| name);
    name.split(['(', ';', ','])
        .next()
        .unwrap_or(name)
        .trim()
        .to_string()
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let started = studio.project.modules_started();
    let total = studio.project.modules.len();
    shell::header(
        ui,
        "Engine",
        &format!("{started} of {total} modules started, read from the specs in docs/game-engine/modules."),
        |ui| {
            widgets::search_field(ui, &mut studio.engine.filter, "Filter modules", 220.0);
            for (label, value) in [("Not started", Some(false)), ("Started", Some(true)), ("All", None)] {
                if widgets::chip(ui, label, studio.engine.only == value).clicked() {
                    studio.engine.only = value;
                }
            }
        },
    );

    let mut layers: Vec<u8> = studio.project.modules.iter().map(layer_of).collect();
    layers.sort_unstable();
    layers.dedup();
    let mut open = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: 28,
                    right: 28,
                    top: 0,
                    bottom: 32,
                })
                .show(ui, |ui| {
                    for layer in layers.into_iter().rev() {
                        let specs: Vec<&ModuleSpec> = studio
                            .project
                            .modules
                            .iter()
                            .filter(|spec| layer_of(spec) == layer)
                            .collect();
                        let shown: Vec<&ModuleSpec> = specs
                            .iter()
                            .copied()
                            .filter(|spec| {
                                studio.engine.only.is_none_or(|only| spec.started() == only)
                            })
                            .filter(|spec| {
                                matches(
                                    &format!(
                                        "{} {} {} {}",
                                        spec.title,
                                        spec.name,
                                        spec.group,
                                        spec.crates.join(" ")
                                    ),
                                    &studio.engine.filter,
                                )
                            })
                            .collect();
                        if shown.is_empty() {
                            continue;
                        }
                        let done = specs.iter().filter(|spec| spec.started()).count();
                        widgets::card(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let label = if layer == 99 {
                                    "Other".to_string()
                                } else {
                                    format!("L{layer} {}", layer_name(specs[0]))
                                };
                                widgets::strong(ui, &label, size::HEADING);
                                widgets::text(
                                    ui,
                                    &format!("{done} of {} started", specs.len()),
                                    size::SMALL,
                                    p.text3,
                                );
                                ui.add_space(8.0);
                                widgets::progress_bar(
                                    ui,
                                    done as f32 / specs.len().max(1) as f32,
                                    p.accent,
                                    90.0,
                                );
                            });
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                                for spec in shown {
                                    if chip(ui, studio, spec) {
                                        open = Some(spec.name.clone());
                                    }
                                }
                            });
                        });
                        ui.add_space(12.0);
                    }
                });
        });
    if let Some(name) = open {
        let again = studio.engine.selected.as_deref() == Some(&name);
        studio.engine.selected = if again { None } else { Some(name) };
    }
}

fn chip(ui: &mut Ui, studio: &Studio, spec: &ModuleSpec) -> bool {
    let p = studio.palette;
    let selected = studio.engine.selected.as_deref() == Some(&spec.name);
    let font = theme::body(size::SMALL + 0.5);
    let galley = ui
        .painter()
        .layout_no_wrap(spec.title.clone(), font, p.text);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 40.0, 32.0), Sense::click());
    let fill = if selected {
        p.selected
    } else if response.hovered() {
        p.hover
    } else {
        p.raised
    };
    let stroke = if selected {
        Stroke::new(1.0, p.accent)
    } else {
        Stroke::new(1.0, p.border)
    };
    ui.painter()
        .rect(rect, radius::CONTROL, fill, stroke, StrokeKind::Inside);
    let dot = pos2(rect.left() + 15.0, rect.center().y);
    if spec.started() {
        ui.painter().circle_filled(dot, 5.0, p.accent);
    } else {
        ui.painter()
            .circle_stroke(dot, 4.5, Stroke::new(1.5, p.text3));
    }
    ui.painter().galley(
        pos2(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0),
        galley,
        p.text,
    );
    let next = spec
        .todo
        .split(". ")
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('.');
    let hint = if !spec.started() {
        "Not started yet".to_string()
    } else if next.is_empty() {
        "Started".to_string()
    } else {
        format!("Next: {next}.")
    };
    response
        .on_hover_text(hint)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(spec) = studio
        .engine
        .selected
        .as_ref()
        .and_then(|name| {
            studio
                .project
                .modules
                .iter()
                .find(|spec| &spec.name == name)
        })
        .cloned()
    else {
        return;
    };
    if crate::pages::detail_header(ui, &spec.title, &format!("{} · {}", spec.group, spec.layer)) {
        studio.engine.selected = None;
        return;
    }
    if spec.started() {
        widgets::pill(ui, "Started", p.accent);
    } else {
        widgets::pill(ui, "Not started", p.text3);
    }
    if !spec.phase.is_empty() {
        ui.add_space(4.0);
        widgets::text(
            ui,
            &format!("Needed from {}", spec.phase),
            size::SMALL,
            p.text3,
        );
    }
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        if widgets::button(ui, Tone::Secondary, Some(Icon::Plus), "File a task").clicked() {
            let next = spec
                .todo
                .split(". ")
                .next()
                .unwrap_or("")
                .trim()
                .trim_end_matches('.');
            studio.home.draft = format!("{}: {next}.", spec.title);
            studio.home.focus = true;
            studio.run(Command::Go(Page::Home));
        }
        let path = spec.path.to_string_lossy().replace('\\', "/");
        if widgets::button(ui, Tone::Ghost, Some(Icon::Copy), "Copy spec path")
            .on_hover_text(&path)
            .clicked()
        {
            studio.run(Command::Copy(path, "the spec path"));
        }
    });
    ui.add_space(12.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !spec.crates.is_empty() {
                widgets::section(ui, "CRATES");
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for name in &spec.crates {
                        let galley =
                            ui.painter()
                                .layout_no_wrap(name.clone(), theme::mono(12.0), p.text);
                        let (rect, _) =
                            ui.allocate_exact_size(galley.size() + vec2(14.0, 8.0), Sense::hover());
                        ui.painter().rect_filled(rect, 6, p.raised);
                        ui.painter()
                            .galley(rect.min + vec2(7.0, 4.0), galley, p.text);
                    }
                });
                ui.add_space(12.0);
            }
            widgets::section(ui, "DONE");
            ui.add_space(2.0);
            widgets::paragraph(
                ui,
                if spec.done.is_empty() {
                    "Nothing yet."
                } else {
                    &spec.done
                },
                p.text,
            );
            ui.add_space(12.0);
            widgets::section(ui, "STILL TO DO");
            ui.add_space(2.0);
            widgets::paragraph(
                ui,
                if spec.todo.is_empty() {
                    "Nothing listed."
                } else {
                    &spec.todo
                },
                p.text,
            );
            ui.add_space(12.0);
            widgets::section(ui, "SECTIONS IN THE SPEC");
            ui.add_space(2.0);
            for section in &spec.sections {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                ui.painter().text(
                    rect.left_center() + vec2(4.0, 0.0),
                    Align2::LEFT_CENTER,
                    section,
                    theme::body(size::SMALL + 0.5),
                    p.text2,
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_parse_from_the_spec_field() {
        let spec = |layer: &str| ModuleSpec {
            layer: layer.into(),
            ..ModuleSpec::default()
        };
        assert_eq!(layer_of(&spec("L6 Tooling")), 6);
        assert_eq!(layer_of(&spec("L0 Foundation (exempt)")), 0);
        assert_eq!(layer_of(&spec("")), 99);
        assert_eq!(layer_name(&spec("L0 Foundation (exempt)")), "Foundation");
    }
}
