//! Agents: connect a harness, watch every tool call, and try the tools yourself.

use egui::{vec2, Align, Frame, Layout, Margin, Sense, Stroke, TextureOptions, Ui};
use mer_agent_surface::Outcome;
use mer_agents::{SERVER_ARGS, SERVER_PROGRAM};

use crate::icons::{self, Icon};
use crate::shell::{self, harness_name};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    /// The tool open in the detail panel.
    pub tool: Option<&'static str>,
    args: String,
    result: Option<Result<(String, Vec<egui::TextureHandle>), String>>,
    show_all: bool,
}

const DRIVE_LATER: &str = "Agents cannot drive the open studio yet. That needs the editor.drive permission, which is reserved.";

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    shell::header(
        ui,
        "Agents",
        "Agents reach the engine through its MCP server. The engine itself never runs a model.",
        |ui| {
            if widgets::icon_button(ui, Icon::Refresh, "Look again").clicked() {
                studio.project.reload_harnesses();
            }
        },
    );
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
                    connect(ui, studio);
                    ui.add_space(28.0);
                    activity(ui, studio);
                    ui.add_space(28.0);
                    tools(ui, studio);
                });
        });
}

fn connect(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::section(ui, "CONNECT A HARNESS");
    ui.add_space(6.0);
    if !studio.project.server_built {
        Frame::new()
            .fill(p.review.gamma_multiply(0.12))
            .corner_radius(radius::CONTROL)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), Sense::hover());
                    icons::paint(ui.painter(), rect, Icon::Info, p.review);
                    widgets::text(
                        ui,
                        "The engine server is not built yet, so the first start compiles it and takes a few minutes.",
                        size::SMALL + 0.5,
                        p.text,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let build = "cargo build --manifest-path engine/Cargo.toml -p mer_engine_mcp";
                        if widgets::button(ui, Tone::Secondary, Some(Icon::Copy), "Copy build command")
                            .on_hover_text(build)
                            .clicked()
                        {
                            studio.run(Command::Copy(build.into(), "the build command"));
                        }
                    });
                });
            });
        ui.add_space(10.0);
    }
    let root = studio.root().clone();
    let statuses = studio.project.harnesses.clone();
    let columns = if ui.available_width() > 900.0 { 3 } else { 2 };
    for chunk in statuses.chunks(columns) {
        ui.columns(columns, |cols| {
            for (col, status) in cols.iter_mut().zip(chunk) {
                widgets::card(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(132.0);
                    let harness = status.harness;
                    ui.horizontal(|ui| {
                        widgets::strong(ui, harness.name, size::HEADING);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (text, color) =
                                match (status.configured, &status.installed, harness.program) {
                                    (true, Some(_), _) | (true, None, None) => ("Ready", p.accent),
                                    (true, None, Some(_)) => ("Not installed", p.text3),
                                    (false, Some(_), _) => ("Needs setup", p.review),
                                    (false, None, _) => ("Not set up", p.text3),
                                };
                            widgets::pill(ui, text, color);
                        });
                    });
                    let config = if harness.ships_config {
                        format!("{} ships with this project", harness.config_file)
                    } else if status.configured {
                        format!("Set up in {}", harness.config_file)
                    } else {
                        format!("Add the server to {}", harness.config_file)
                    };
                    widgets::text(ui, &config, size::SMALL, p.text2);
                    if let Some(path) = &status.installed {
                        widgets::text(ui, &path.display().to_string(), size::TINY, p.text3);
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let snippet = harness.config_snippet(&root);
                        if widgets::button(ui, Tone::Secondary, Some(Icon::Copy), "Copy setup")
                            .on_hover_text(&snippet)
                            .clicked()
                        {
                            studio.run(Command::Copy(snippet, "the setup"));
                        }
                        if let Some(program) = harness.program {
                            if status.ready_to_launch() {
                                if widgets::button(ui, Tone::Ghost, Some(Icon::Play), "Launch")
                                    .on_hover_text(format!(
                                        "Opens a terminal at the project with {} in it.",
                                        harness.name
                                    ))
                                    .clicked()
                                {
                                    studio.run(Command::Launch(harness, None));
                                }
                            } else {
                                let reason = if status.installed.is_none() {
                                    format!(
                                        "{} is not installed: `{program}` is not on PATH.",
                                        harness.name
                                    )
                                } else {
                                    format!(
                                        "Set up {} first: Copy setup gives the text for {}.",
                                        harness.name, harness.config_file
                                    )
                                };
                                shell::soon(ui, Tone::Ghost, Some(Icon::Play), "Launch", &reason);
                            }
                        }
                    });
                });
            }
        });
        ui.add_space(8.0);
    }
    ui.add_space(4.0);
    let server = format!("{SERVER_PROGRAM} {}", SERVER_ARGS.join(" "));
    widgets::text(
        ui,
        "Any other MCP client starts the server from the project folder with:",
        size::SMALL,
        p.text2,
    );
    ui.add_space(4.0);
    if widgets::code_line(ui, &server) {
        studio.run(Command::Copy(server.clone(), "the server command"));
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            widgets::strong(ui, "Let agents drive this studio", size::BODY);
            widgets::text(
                ui,
                "Agents could open pages and select things here while you watch.",
                size::SMALL,
                p.text3,
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::pill(ui, "Coming later", p.text3).on_hover_text(DRIVE_LATER);
        });
    });
}

fn activity(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let total = studio.project.activity.len();
    ui.horizontal(|ui| {
        widgets::section(ui, "ACTIVITY");
        widgets::text(ui, "from .eucalyptus/audit.jsonl", size::TINY, p.text3);
    });
    ui.add_space(6.0);
    if total == 0 {
        widgets::paragraph(
            ui,
            "No tool calls yet. Every call an agent makes, allowed or not, is listed here with its outcome.",
            p.text3,
        );
        return;
    }
    let shown = if studio.agents.show_all {
        total
    } else {
        total.min(10)
    };
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for entry in studio.project.activity.iter().rev().take(shown) {
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            row.horizontal_centered(|ui| {
                let (label, color) = match entry.outcome {
                    Outcome::Ok => ("ok", p.accent),
                    Outcome::Error => ("error", p.danger),
                    Outcome::Denied => ("denied", p.review),
                };
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.0, color);
                ui.add_sized(
                    vec2(110.0, 18.0),
                    egui::Label::new(
                        egui::RichText::new(harness_name(&entry.client))
                            .font(theme::body(size::SMALL + 0.5))
                            .color(p.text2),
                    )
                    .truncate(),
                );
                ui.label(
                    egui::RichText::new(&entry.tool)
                        .font(theme::mono(size::SMALL))
                        .color(p.text),
                );
                widgets::text(ui, label, size::SMALL, color);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::text(ui, &widgets::ago(entry.at_ms), size::SMALL, p.text3);
                    widgets::text(
                        ui,
                        &format!("{:.1} ms", entry.duration_us as f64 / 1000.0),
                        size::SMALL,
                        p.text3,
                    );
                });
            });
            let mut hover = serde_json::to_string_pretty(&entry.args).unwrap_or_default();
            if let Some(error) = &entry.error {
                hover.push_str(&format!("\n\n{error}"));
            }
            response.on_hover_text(egui::RichText::new(hover).font(theme::mono(size::TINY)));
        }
    });
    if total > 10 {
        ui.add_space(4.0);
        let label = if studio.agents.show_all {
            "Show fewer".to_string()
        } else {
            format!("Show all {total}")
        };
        if widgets::button(ui, Tone::Ghost, None, &label).clicked() {
            studio.agents.show_all = !studio.agents.show_all;
        }
    }
}

fn tools(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    ui.horizontal(|ui| {
        widgets::section(ui, "TOOLS");
        widgets::text(
            ui,
            &format!(
                "{} tools, the same ones every agent gets. Open one to try it.",
                studio.project.tools.len()
            ),
            size::TINY,
            p.text3,
        );
    });
    ui.add_space(6.0);
    let mut namespaces: Vec<&'static str> = studio
        .project
        .tools
        .iter()
        .map(|tool| tool.namespace())
        .collect();
    namespaces.dedup();
    let mut open = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 1.0;
        for namespace in namespaces {
            ui.add_space(6.0);
            widgets::text(ui, namespace, size::TINY, p.text3);
            for tool in studio
                .project
                .tools
                .iter()
                .filter(|tool| tool.namespace() == namespace)
            {
                let selected = studio.agents.tool == Some(tool.name);
                let (rect, response) = widgets::row(ui, 30.0, selected);
                let mut row =
                    ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 0.0))));
                row.horizontal_centered(|ui| {
                    ui.add_sized(
                        vec2(170.0, 18.0),
                        egui::Label::new(
                            egui::RichText::new(tool.name)
                                .font(theme::mono(size::SMALL))
                                .color(p.text),
                        )
                        .truncate(),
                    );
                    widgets::text(ui, tool.title, size::SMALL + 0.5, p.text2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::text(ui, tool.permission.as_str(), size::TINY, p.text3);
                    });
                });
                if response.clicked() {
                    open = Some(tool.name);
                }
            }
        }
    });
    if let Some(name) = open {
        if studio.agents.tool != Some(name) {
            studio.agents.tool = Some(name);
            studio.agents.args = example_args(studio, name);
            studio.agents.result = None;
        }
    }
}

/// `{}` with each required field from the schema, so the form starts close to valid.
fn example_args(studio: &Studio, name: &str) -> String {
    let Some(tool) = studio.project.tools.iter().find(|tool| tool.name == name) else {
        return "{}".into();
    };
    let mut args = serde_json::Map::new();
    for field in tool.input["required"].as_array().into_iter().flatten() {
        let Some(field) = field.as_str() else {
            continue;
        };
        let schema = &tool.input["properties"][field];
        let example = match schema["type"].as_str() {
            Some("integer") | Some("number") => serde_json::json!(1),
            Some("boolean") => serde_json::json!(false),
            Some("object") => serde_json::json!({}),
            Some("array") => serde_json::json!([]),
            _ if field == "path" => serde_json::json!("engine/content/meshes/box.gltf"),
            _ => serde_json::json!(""),
        };
        args.insert(field.to_string(), example);
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(args)).unwrap_or_else(|_| "{}".into())
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(tool) = studio
        .agents
        .tool
        .and_then(|name| studio.project.tools.iter().find(|tool| tool.name == name))
        .cloned()
    else {
        return;
    };
    if crate::pages::detail_header(ui, tool.title, tool.name) {
        studio.agents.tool = None;
        return;
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::pill(ui, tool.permission.as_str(), p.text2);
            ui.add_space(8.0);
            widgets::paragraph(ui, tool.summary, p.text);
            ui.add_space(14.0);
            widgets::section(ui, "ARGUMENTS");
            ui.add_space(4.0);
            Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(radius::CONTROL)
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut studio.agents.args)
                            .code_editor()
                            .frame(Frame::NONE)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY)
                            .font(theme::mono(12.5)),
                    );
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if widgets::button(ui, Tone::Primary, Some(Icon::Play), "Run").clicked() {
                    studio.agents.result = Some(run(ui.ctx(), studio, tool.name));
                }
                widgets::text(
                    ui,
                    "Runs as studio and is audited like any call.",
                    size::TINY,
                    p.text3,
                );
            });
            ui.add_space(12.0);
            match &studio.agents.result {
                Some(Ok((json, images))) => {
                    widgets::section(ui, "RESULT");
                    ui.add_space(4.0);
                    for texture in images {
                        let size = texture.size_vec2();
                        let scale = (ui.available_width() / size.x).min(1.0);
                        ui.image((texture.id(), size * scale));
                    }
                    code_block(ui, json);
                }
                Some(Err(error)) => {
                    widgets::section(ui, "ERROR");
                    ui.add_space(4.0);
                    widgets::paragraph(ui, error, p.danger);
                }
                None => {}
            }
            ui.add_space(14.0);
            widgets::section(ui, "INPUT SCHEMA");
            ui.add_space(4.0);
            code_block(
                ui,
                &serde_json::to_string_pretty(&tool.input).unwrap_or_default(),
            );
        });
}

fn run(
    ctx: &egui::Context,
    studio: &mut Studio,
    name: &str,
) -> Result<(String, Vec<egui::TextureHandle>), String> {
    let args: serde_json::Value = serde_json::from_str(&studio.agents.args)
        .map_err(|err| format!("The arguments are not JSON: {err}"))?;
    let output = studio.project.call_tool(name, &args)?;
    let images = output
        .images
        .iter()
        .enumerate()
        .filter_map(|(index, image)| {
            let decoded = mer_asset_pipeline::decode_png(&image.bytes).ok()?;
            Some(ctx.load_texture(
                format!("tool-result-{index}"),
                egui::ColorImage::from_rgba_unmultiplied(
                    [decoded.width as usize, decoded.height as usize],
                    &decoded.rgba,
                ),
                TextureOptions::LINEAR,
            ))
        })
        .collect();
    let json = serde_json::to_string_pretty(&output.value).unwrap_or_default();
    Ok((json, images))
}

fn code_block(ui: &mut Ui, text: &str) {
    let p = theme::palette(ui.ctx());
    Frame::new()
        .fill(p.raised)
        .corner_radius(radius::CONTROL)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .font(theme::mono(12.0))
                        .color(p.text2),
                )
                .wrap(),
            );
        });
}
