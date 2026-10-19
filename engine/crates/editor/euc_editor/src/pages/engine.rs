//! Engine: every module from its spec, in layer bands from tooling down to foundation, with how
//! far each one is against the phase the project is in.

use std::path::Path;

use egui::{pos2, vec2, Align2, Frame, Margin, Sense, Stroke, StrokeKind, Ui};
use euc_agents::{TaskKind, TaskMeta};
use euc_knowledge::ModuleSpec;

use crate::icons::Icon;
use crate::project::Project;
use crate::shell::{self, matches};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

/// Where the phase plans live, relative to the project root.
pub const ROADMAP_DIR: &str = "docs/game-engine/roadmap";

#[derive(Default)]
pub struct State {
    pub selected: Option<String>,
    filter: String,
    only: Only,
    /// The roadmap, read once.
    roadmap: Option<Vec<Phase>>,
    /// Tasks linked to the selected module, and what they were worked out from.
    linked: Option<(String, u64, Vec<u64>)>,
}

/// Which modules the page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Only {
    #[default]
    All,
    Started,
    NotStarted,
    /// Needed by the current phase and not started.
    Behind,
}

/// One phase plan from `docs/game-engine/roadmap/phase-<n>-<game>.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phase {
    pub number: u8,
    /// The game folder name the plan is for: `night-shift`.
    pub slug: String,
    /// From the first heading, without markup: `Phase 3: Night Shift`.
    pub title: String,
    /// Relative to the project root.
    pub path: String,
}

/// Reads the phase plans, in phase order.
pub fn roadmap(root: &Path) -> Vec<Phase> {
    let Ok(entries) = std::fs::read_dir(root.join(ROADMAP_DIR)) else {
        return Vec::new();
    };
    let mut phases: Vec<Phase> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".md")?.strip_prefix("phase-")?;
            let (number, slug) = stem.split_once('-')?;
            let number = number.parse().ok()?;
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            let title = text
                .lines()
                .find_map(|line| line.strip_prefix("# "))
                .map(|title| title.split(" (").next().unwrap_or(title).replace('*', ""))
                .unwrap_or_else(|| format!("Phase {number}"));
            Some(Phase {
                number,
                slug: slug.to_string(),
                title: title.trim().to_string(),
                path: format!("{ROADMAP_DIR}/{name}"),
            })
        })
        .collect();
    phases.sort_by_key(|phase| phase.number);
    phases
}

/// The phase whose game is `game`: the plan named after it, else the longest plan name the
/// game folder starts with (`sky-pool-drop` is the `sky-pool` plan).
pub fn phase_of<'a>(phases: &'a [Phase], game: &str) -> Option<&'a Phase> {
    phases.iter().find(|phase| phase.slug == game).or_else(|| {
        phases
            .iter()
            .filter(|phase| game.starts_with(&format!("{}-", phase.slug)))
            .max_by_key(|phase| phase.slug.len())
    })
}

/// The phase the project is in: the latest phase whose game is under `engine/games/`, with
/// that game.
pub fn current_phase<'a>(phases: &'a [Phase], games: &[String]) -> Option<(&'a Phase, String)> {
    games
        .iter()
        .filter_map(|game| phase_of(phases, game).map(|phase| (phase, game.clone())))
        .max_by_key(|(phase, _)| phase.number)
}

/// A version a module reaches and the phase it is due in: `v2 by P4`. Level 0 is a stub or a
/// spike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub level: u8,
    pub phase: u8,
}

impl Step {
    pub fn label(self) -> String {
        if self.level == 0 {
            "stub".into()
        } else {
            format!("v{}", self.level)
        }
    }
}

/// The steps in a spec's "Phase first needed" field, lowest level first. `P1 (stub: loose
/// files), P2 (v1), v2 by P4` gives stub at P1, v1 at P2, v2 at P4. Parts that name no
/// version, such as `GPU spans by P2`, are increments inside a version and are left out.
pub fn steps(field: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for part in field.split([',', ';']).flat_map(|part| part.split(". ")) {
        let words: Vec<String> = part
            .split(|c: char| c.is_whitespace() || "():".contains(c))
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        let number = |prefix: char| {
            words.iter().find_map(|word| {
                let rest = word.strip_prefix(prefix)?;
                (rest.len() == 1).then(|| rest.parse::<u8>().ok()).flatten()
            })
        };
        let Some(phase) = number('p') else {
            continue;
        };
        let level = if words.iter().any(|word| word == "stub" || word == "spike") {
            Some(0)
        } else {
            number('v')
        };
        if let Some(level) = level {
            match steps.iter_mut().find(|step| step.level == level) {
                Some(step) => step.phase = step.phase.min(phase),
                None => steps.push(Step { level, phase }),
            }
        }
    }
    steps.sort_by_key(|step| step.level);
    steps
}

/// How far a module is against the phase the project is in. The specs do not record which
/// version a module has reached, only whether it is started, so that is all this claims.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maturity {
    /// Started; `target` is the version due by now, when one is.
    Started { target: Option<Step> },
    /// Due by now and not started.
    Behind { target: Step },
    /// Not started and not needed until a later phase.
    Later { from: u8 },
    /// Not started; no phase to measure against.
    NotStarted,
}

pub fn maturity(spec: &ModuleSpec, now: Option<u8>) -> Maturity {
    let steps = steps(&spec.phase);
    let target = now.and_then(|now| {
        steps
            .iter()
            .filter(|step| step.phase <= now)
            .max_by_key(|step| step.level)
            .copied()
    });
    match (spec.started(), target, now, steps.first()) {
        (true, target, _, _) => Maturity::Started { target },
        (false, Some(target), _, _) => Maturity::Behind { target },
        (false, None, Some(_), Some(first)) => Maturity::Later { from: first.phase },
        (false, None, _, _) => Maturity::NotStarted,
    }
}

/// True when `text` has `word` with no letter or digit on either side, ignoring case.
fn mentions(text: &str, word: &str) -> bool {
    let text = text.to_lowercase();
    let word = word.to_lowercase();
    if word.len() < 3 {
        return false;
    }
    text.match_indices(&word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// Tasks that name the module: a spec ref to its spec, or its name, title or crate in the task
/// title. Newest first.
pub fn linked_tasks(project: &Project, spec: &ModuleSpec) -> Vec<u64> {
    let path = spec.path.to_string_lossy().replace('\\', "/");
    let mut ids: Vec<u64> = project
        .tasks
        .iter()
        .filter(|task| {
            task.meta
                .spec_refs
                .iter()
                .any(|reference| reference.split('#').next() == Some(path.as_str()))
                || mentions(&task.title, &spec.name)
                || mentions(&task.title, &spec.title)
                || spec.crates.iter().any(|name| mentions(&task.title, name))
        })
        .map(|task| task.id)
        .collect();
    ids.reverse();
    ids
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

/// The roadmap, read on first use.
fn phases(studio: &mut Studio) -> Vec<Phase> {
    if studio.engine.roadmap.is_none() {
        studio.engine.roadmap = Some(roadmap(&studio.project.root));
    }
    studio.engine.roadmap.clone().unwrap_or_default()
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let phases = phases(studio);
    let now =
        current_phase(&phases, &studio.project.games).map(|(phase, game)| (phase.clone(), game));
    let number = now.as_ref().map(|(phase, _)| phase.number);
    let started = studio.project.modules_started();
    let total = studio.project.modules.len();
    let behind: Vec<String> = studio
        .project
        .modules
        .iter()
        .filter(|spec| matches!(maturity(spec, number), Maturity::Behind { .. }))
        .map(|spec| spec.name.clone())
        .collect();
    let subtitle = match &now {
        Some((phase, _)) => format!(
            "{started} of {total} modules started · {} needed by P{} not started yet.",
            behind.len(),
            phase.number
        ),
        None => format!(
            "{started} of {total} modules started, read from the specs in docs/game-engine/modules."
        ),
    };
    shell::header(ui, "Engine", &subtitle, |ui| {
        if total == 0 {
            return;
        }
        widgets::search_field(ui, &mut studio.engine.filter, "Filter modules", 200.0);
        let mut options = vec![
            ("All", Only::All),
            ("Started", Only::Started),
            ("Not started", Only::NotStarted),
        ];
        if number.is_some() {
            options.push(("Behind", Only::Behind));
        }
        for (label, value) in options.into_iter().rev() {
            if widgets::chip(ui, label, studio.engine.only == value).clicked() {
                studio.engine.only = value;
            }
        }
    });

    if total == 0 {
        egui::ScrollArea::vertical()
            .id_salt("engine-page")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                widgets::empty_state(
                    ui,
                    Icon::Engine,
                    "No module specs here",
                    "This page reads each module's spec from docs/game-engine/modules. This project has none, so there is nothing to show yet. Specs come with the Eucalyptus engine.",
                );
            });
        return;
    }

    let mut layers: Vec<u8> = studio.project.modules.iter().map(layer_of).collect();
    layers.sort_unstable();
    layers.dedup();
    let mut open = None;
    egui::ScrollArea::vertical()
        .id_salt("engine-page")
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
                    if let Some((phase, game)) = &now {
                        if let Some(name) = phase_card(ui, studio, phase, game, &behind) {
                            open = Some(name);
                        }
                        ui.add_space(12.0);
                    }
                    let mut any = false;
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
                            .filter(|spec| match studio.engine.only {
                                Only::All => true,
                                Only::Started => spec.started(),
                                Only::NotStarted => !spec.started(),
                                Only::Behind => behind.contains(&spec.name),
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
                        any = true;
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
                                    if chip(ui, studio, spec, number) {
                                        open = Some(spec.name.clone());
                                    }
                                }
                            });
                        });
                        ui.add_space(12.0);
                    }
                    if !any {
                        widgets::paragraph(ui, "No module matches these filters.", p.text3);
                    }
                });
        });
    if let Some(name) = open {
        let again = studio.engine.selected.as_deref() == Some(&name);
        studio.engine.selected = if again { None } else { Some(name) };
    }
}

/// The phase the project is in and the modules it needs that are not started. Returns a
/// module to open.
fn phase_card(
    ui: &mut Ui,
    studio: &Studio,
    phase: &Phase,
    game: &str,
    behind: &[String],
) -> Option<String> {
    let p = studio.palette;
    let mut open = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            widgets::strong(ui, &phase.title, size::HEADING);
            widgets::pill(ui, &format!("P{}", phase.number), p.accent);
        });
        widgets::text(
            ui,
            &format!(
                "The latest game here is {game}, so modules are measured against phase {}. Each spec's \"Phase first needed\" says which version is due when; the specs say whether a module is started, not which version it has reached.",
                phase.number
            ),
            size::SMALL,
            p.text3,
        );
        ui.add_space(8.0);
        if behind.is_empty() {
            widgets::text(
                ui,
                &format!("Every module needed by P{} is started.", phase.number),
                size::SMALL + 0.5,
                p.text2,
            );
            return;
        }
        widgets::text(
            ui,
            &format!(
                "{} needed by P{} and not started:",
                if behind.len() == 1 {
                    "One module is".to_string()
                } else {
                    format!("{} modules are", behind.len())
                },
                phase.number
            ),
            size::SMALL + 0.5,
            p.text2,
        );
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for name in behind {
                if let Some(spec) = studio
                    .project
                    .modules
                    .iter()
                    .find(|spec| &spec.name == name)
                {
                    if chip(ui, studio, spec, Some(phase.number)) {
                        open = Some(spec.name.clone());
                    }
                }
            }
        });
    });
    open
}

fn chip(ui: &mut Ui, studio: &Studio, spec: &ModuleSpec, now: Option<u8>) -> bool {
    let p = studio.palette;
    let selected = studio.engine.selected.as_deref() == Some(&spec.name);
    let state = maturity(spec, now);
    let font = theme::body(size::SMALL + 0.5);
    let galley = ui
        .painter()
        .layout_no_wrap(spec.title.clone(), font, p.text);
    let tag = match state {
        Maturity::Started {
            target: Some(target),
        } => Some((format!("{} due", target.label()), p.text3)),
        Maturity::Behind { target } => Some((format!("{} due", target.label()), p.danger)),
        _ => None,
    };
    let tag_galley = tag.as_ref().map(|(text, color)| {
        ui.painter()
            .layout_no_wrap(text.clone(), theme::body(size::TINY), *color)
    });
    let tag_w = tag_galley
        .as_ref()
        .map_or(0.0, |galley| galley.size().x + 10.0);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 40.0 + tag_w, 32.0), Sense::click());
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
    match state {
        Maturity::Started { .. } => ui.painter().circle_filled(dot, 5.0, p.accent),
        Maturity::Behind { .. } => ui
            .painter()
            .circle_stroke(dot, 4.5, Stroke::new(1.5, p.danger)),
        _ => ui
            .painter()
            .circle_stroke(dot, 4.5, Stroke::new(1.5, p.text3)),
    };
    ui.painter().galley(
        pos2(rect.left() + 28.0, rect.center().y - galley.size().y / 2.0),
        galley,
        p.text,
    );
    if let (Some(galley), Some((_, color))) = (tag_galley, tag) {
        ui.painter().galley(
            pos2(
                rect.right() - galley.size().x - 12.0,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            color,
        );
    }
    let next = next_step(spec);
    let mut hint = match state {
        Maturity::Started {
            target: Some(target),
        } => {
            format!("Started. {} is due by P{}.", target.label(), target.phase)
        }
        Maturity::Started { target: None } => "Started.".to_string(),
        Maturity::Behind { target } => format!(
            "Not started, and {} was due by P{}.",
            target.label(),
            target.phase
        ),
        Maturity::Later { from } => format!("Not started. Needed from P{from}."),
        Maturity::NotStarted => "Not started yet.".to_string(),
    };
    if spec.started() && !next.is_empty() {
        hint.push_str(&format!("\nNext: {next}."));
    }
    response
        .on_hover_text(hint)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// The first sentence of the spec's "Still to do".
fn next_step(spec: &ModuleSpec) -> String {
    spec.todo
        .split(". ")
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches('.')
        .to_string()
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
    let phases = phases(studio);
    let now = current_phase(&phases, &studio.project.games).map(|(phase, _)| phase.number);
    let state = maturity(&spec, now);
    ui.horizontal_wrapped(|ui| {
        match state {
            Maturity::Started { .. } => widgets::pill(ui, "Started", p.accent),
            Maturity::Behind { target } => widgets::pill(
                ui,
                &format!("Behind: {} due by P{}", target.label(), target.phase),
                p.danger,
            ),
            _ => widgets::pill(ui, "Not started", p.text3),
        };
    });
    let path = spec.path.to_string_lossy().replace('\\', "/");
    ui.add_space(10.0);
    let mut file = false;
    ui.horizontal_wrapped(|ui| {
        if widgets::button(ui, Tone::Secondary, Some(Icon::Plus), "File a task")
            .on_hover_text(format!("Files a task with {path} as its spec ref"))
            .clicked()
        {
            file = true;
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Copy), "Copy spec path")
            .on_hover_text(&path)
            .clicked()
        {
            studio.run(Command::Copy(path.clone(), "the spec path"));
        }
    });
    if file {
        let next = next_step(&spec);
        let title = if next.is_empty() {
            format!("{}: next step from the spec", spec.title)
        } else {
            format!("{}: {next}", spec.title)
        };
        let meta = TaskMeta {
            game: studio.game().unwrap_or_default().to_string(),
            origin: "Engine page".into(),
            spec_refs: vec![path.clone()],
            ..TaskMeta::default()
        };
        crate::pages::reports::file_with(
            studio,
            &title,
            &format!(
                "Do the next step in the {} spec's \"Still to do\".",
                spec.title
            ),
            TaskKind::Feature,
            meta,
        );
    }
    ui.add_space(12.0);

    // Tasks that name this module, worked out again only when tasks change.
    let generation = studio.project.generation;
    let fresh = studio
        .engine
        .linked
        .as_ref()
        .is_some_and(|(name, at, _)| *name == spec.name && *at == generation);
    if !fresh {
        let ids = linked_tasks(&studio.project, &spec);
        studio.engine.linked = Some((spec.name.clone(), generation, ids));
    }
    let linked = studio
        .engine
        .linked
        .as_ref()
        .map(|(_, _, ids)| ids.clone())
        .unwrap_or_default();

    let mut go = None;
    egui::ScrollArea::vertical()
        .id_salt("engine-detail")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::section(ui, "MATURITY");
            ui.add_space(4.0);
            maturity_ladder(ui, &spec, now);
            ui.add_space(4.0);
            widgets::text(
                ui,
                "From the spec's \"Phase first needed\". The spec says whether the module is started, not which version it has reached.",
                size::TINY,
                p.text3,
            );
            ui.add_space(12.0);

            widgets::section(ui, &format!("TASKS ({})", linked.len()));
            ui.add_space(2.0);
            if linked.is_empty() {
                widgets::text(
                    ui,
                    "No task names this module or its spec yet.",
                    size::SMALL + 0.5,
                    p.text3,
                );
            }
            for id in linked.iter().take(12) {
                let Some(task) = studio.project.task(*id) else {
                    continue;
                };
                let (rect, response) = widgets::row(ui, 28.0, false);
                ui.painter().circle_filled(
                    pos2(rect.left() + 10.0, rect.center().y),
                    3.5,
                    p.state(task.state),
                );
                widgets::paint_truncated_centered(
                    ui.painter(),
                    pos2(rect.left() + 22.0, rect.center().y),
                    &format!("#{} {}", task.id, task.title),
                    theme::body(size::SMALL + 0.5),
                    p.text,
                    rect.width() - 30.0,
                );
                if response.on_hover_text(task.state.label()).clicked() {
                    go = Some(task.id);
                }
            }
            if linked.len() > 12 {
                widgets::text(
                    ui,
                    &format!("and {} more on the board", linked.len() - 12),
                    size::SMALL,
                    p.text3,
                );
            }
            ui.add_space(12.0);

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
    if let Some(id) = go {
        studio.run(Command::OpenTask(id));
    }
}

/// The module's versions in a row, each with its phase, the due ones solid and the rest
/// outlined. The raw field shows when it names no version.
fn maturity_ladder(ui: &mut Ui, spec: &ModuleSpec, now: Option<u8>) {
    let p = theme::palette(ui.ctx());
    let steps = steps(&spec.phase);
    if steps.is_empty() {
        let text = if spec.phase.is_empty() {
            "The spec gives no phase.".to_string()
        } else {
            format!("Needed from {}", spec.phase)
        };
        widgets::text(ui, &text, size::SMALL, p.text2);
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for step in &steps {
            let due = now.is_some_and(|now| step.phase <= now);
            let behind = due && !spec.started();
            let color = if behind {
                p.danger
            } else if due {
                p.accent
            } else {
                p.text3
            };
            let text = format!("{} · P{}", step.label(), step.phase);
            let galley = ui
                .painter()
                .layout_no_wrap(text, theme::strong(size::TINY), color);
            let (rect, response) =
                ui.allocate_exact_size(galley.size() + vec2(18.0, 10.0), Sense::hover());
            if due {
                ui.painter()
                    .rect_filled(rect, radius::PILL, color.gamma_multiply(0.14));
            } else {
                ui.painter().rect_stroke(
                    rect,
                    radius::PILL,
                    Stroke::new(1.0, p.border_strong),
                    StrokeKind::Inside,
                );
            }
            ui.painter()
                .galley(rect.center() - galley.size() / 2.0, galley, color);
            let note = match (due, now) {
                (true, Some(now)) => format!("Due by P{}; the project is in P{now}.", step.phase),
                (false, Some(now)) => format!("Due in P{}; the project is in P{now}.", step.phase),
                _ => format!("Due in P{}.", step.phase),
            };
            response.on_hover_text(note);
        }
    });
    ui.add_space(2.0);
    widgets::text(
        ui,
        &format!("Needed from {}", spec.phase),
        size::TINY,
        p.text3,
    );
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

    fn step(level: u8, phase: u8) -> Step {
        Step { level, phase }
    }

    #[test]
    fn steps_read_every_way_the_specs_write_them() {
        assert_eq!(
            steps("P1 (v1), v2 by P4, v3 by P7"),
            [step(1, 1), step(2, 4), step(3, 7)]
        );
        assert_eq!(
            steps("P1 (stub: loose files), P2 (v1), v2 by P4, v3 by P7"),
            [step(0, 1), step(1, 2), step(2, 4), step(3, 7)]
        );
        assert_eq!(
            steps("P3 (v1); co-op sessions at P4; v2 at P6; v3 at P7"),
            [step(1, 3), step(2, 6), step(3, 7)]
        );
        assert_eq!(
            steps("P1 (desktop archive spike), v1 by P2, v2 by P6, v3 by P7"),
            [step(0, 1), step(1, 2), step(2, 6), step(3, 7)]
        );
        assert_eq!(
            steps("P1 (v1 mixer, events, 2D), competitive-cue bar by P3, v2 acoustics and adaptive music by P5, v3 by P7"),
            [step(1, 1), step(2, 5), step(3, 7)]
        );
        assert_eq!(
            steps("P2 (v1). P1 saves volume and bindings without this crate. Hardened at each phase through P6, v3 by P7"),
            [step(1, 2), step(3, 7)]
        );
        assert_eq!(
            steps("P4 (v1), v2 by P5 (dense city)"),
            [step(1, 4), step(2, 5)]
        );
        assert_eq!(steps(""), []);
    }

    #[test]
    fn maturity_measures_against_the_phase() {
        let spec = |phase: &str, done: &str| ModuleSpec {
            phase: phase.into(),
            done: done.into(),
            ..ModuleSpec::default()
        };
        let networking = spec("P3 (v1), v2 by P6", "Not started.");
        assert_eq!(maturity(&networking, Some(1)), Maturity::Later { from: 3 });
        assert_eq!(
            maturity(&networking, Some(6)),
            Maturity::Behind { target: step(2, 6) }
        );
        assert_eq!(maturity(&networking, None), Maturity::NotStarted);
        let kernel = spec("P1 (v1), v2 by P4", "A job pool.");
        assert_eq!(
            maturity(&kernel, Some(3)),
            Maturity::Started {
                target: Some(step(1, 1))
            }
        );
    }

    #[test]
    fn games_find_their_phase() {
        let phase = |number: u8, slug: &str| Phase {
            number,
            slug: slug.into(),
            title: String::new(),
            path: String::new(),
        };
        let phases = [
            phase(1, "two-up"),
            phase(2, "sky-pool"),
            phase(5, "aus-vegas"),
            phase(7, "aus-vegas-online"),
        ];
        assert_eq!(phase_of(&phases, "sky-pool-drop").unwrap().number, 2);
        assert_eq!(phase_of(&phases, "aus-vegas-online").unwrap().number, 7);
        assert_eq!(phase_of(&phases, "aus-vegas").unwrap().number, 5);
        assert!(phase_of(&phases, "demo").is_none());
        let games = ["two-up".to_string(), "aus-vegas".into(), "demo".into()];
        let (now, game) = current_phase(&phases, &games).unwrap();
        assert_eq!((now.number, game.as_str()), (5, "aus-vegas"));
    }

    #[test]
    fn the_repository_roadmap_reads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let phases = roadmap(&root);
        assert_eq!(phases.len(), 7);
        assert_eq!(phases[0].slug, "two-up");
        assert!(
            phases[2].title.starts_with("Phase 3: Night Shift"),
            "{}",
            phases[2].title
        );
    }

    #[test]
    fn module_names_match_whole_words() {
        assert!(mentions("Engine MCP: tokens", "Engine MCP"));
        assert!(mentions("fix euc_rhi init", "euc_rhi"));
        assert!(!mentions("Improve inputs", "input"));
        assert!(!mentions("Add ecs", "ec"), "too short to trust");
    }
}
