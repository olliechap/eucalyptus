//! New game: a few short questions, one step at a time, then a summary of what Create makes.
//!
//! The questions and what each answer does are data in `docs/game-engine/new-game.ron`.
//! [`mer_knowledge::new_game`] plans the game, and [`mer_engine_mcp::create_game`] makes it and
//! files its starter tasks, the same as the `games_*` agent tools. The studio calls no model:
//! the description goes into the design notes, and a starter task asks an agent to write the
//! promise from it.

use std::collections::BTreeMap;
use std::path::Path;

use egui::{vec2, Align, Frame, Key, Layout, Margin, Rect, Sense, Stroke, StrokeKind, Ui};
use mer_knowledge::new_game::{
    slug, AnswerOption, Answers, NewGame, Plan, Question, QuestionKind, DATA_FILE,
};

use crate::icons::{self, Icon};
use crate::shell;
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

/// The flow's state. It stays while the person looks at other pages, so they can come back.
#[derive(Default)]
pub struct State {
    /// The questions, read when the flow starts.
    flow: Option<Result<NewGame, String>>,
    /// The step on screen: one per group of questions, then the summary.
    pub step: usize,
    pub name: String,
    pub description: String,
    /// Option ids by question id. Every choice question has one: the recommended answer until
    /// the person picks another.
    pub choices: BTreeMap<String, Vec<String>>,
    /// Where Cancel goes back to.
    back_to: Option<Page>,
    /// The summary's plan, and the answers it was made from.
    plan: Option<(Answers, Result<Plan, String>)>,
    /// The game Create made.
    pub made: Option<Made>,
    /// Why Create did not make the game.
    error: Option<String>,
    /// Put the cursor in the step's field on the next frame.
    focus: bool,
}

/// What Create made, for the last screen.
pub struct Made {
    pub name: String,
    pub slug: String,
    pub folder: String,
    pub files: usize,
    pub tasks: Vec<(u64, String)>,
    pub saved: usize,
    pub waiting: usize,
    /// Why some starter tasks were not filed.
    pub problem: Option<String>,
}

impl State {
    /// Opens the flow from `from`. A flow in progress carries on; a finished one starts over.
    pub fn start(&mut self, root: &Path, from: Page) {
        let fresh = self.made.is_some() || !matches!(self.flow, Some(Ok(_)));
        if fresh {
            let back_to = self.back_to;
            *self = Self {
                back_to,
                ..Self::default()
            };
            self.flow = Some(NewGame::load(root).map_err(|err| err.to_string()));
            if let Some(Ok(flow)) = &self.flow {
                self.choices = flow.data.settle(&BTreeMap::new());
            }
        }
        if from != Page::NewGame {
            self.back_to = Some(from);
        }
        self.focus = true;
    }

    fn answers(&self) -> Answers {
        Answers {
            name: self.name.clone(),
            description: self.description.clone(),
            choices: self.choices.clone(),
        }
    }

    /// The summary's plan for the current answers, made again only when they change.
    fn plan(&mut self) -> Option<&Result<Plan, String>> {
        let answers = self.answers();
        let Some(Ok(flow)) = &self.flow else {
            return None;
        };
        let stale = self
            .plan
            .as_ref()
            .is_none_or(|(made_from, _)| *made_from != answers);
        if stale {
            let plan = flow.plan(&answers).map_err(|err| err.to_string());
            self.plan = Some((answers, plan));
        }
        self.plan.as_ref().map(|(_, plan)| plan)
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    if studio.new_game.flow.is_none() {
        let root = studio.project.root.clone();
        studio.new_game.start(&root, Page::Home);
    }
    let steps = match &studio.new_game.flow {
        Some(Ok(flow)) => flow.data.steps().len() + 1,
        _ => 0,
    };
    let state = &studio.new_game;
    let subtitle = if state.made.is_some() || steps == 0 {
        "Its settings and modules follow from a few answers.".to_string()
    } else {
        format!(
            "Step {} of {steps}. Its settings and modules follow from your answers.",
            state.step + 1
        )
    };
    let mut cancel = false;
    let finished = state.made.is_some();
    shell::header(ui, "New game", &subtitle, |ui| {
        if !finished
            && widgets::button(ui, Tone::Ghost, Some(Icon::Close), "Cancel")
                .on_hover_text("Leave the questions. Nothing is written until you press Create.")
                .clicked()
        {
            cancel = true;
        }
    });
    if cancel {
        let back = studio.new_game.back_to.unwrap_or(Page::Home);
        studio.new_game = State::default();
        studio.run(Command::Go(back));
        return;
    }

    // One scroll position per step, so each step starts at its top.
    let step = studio.new_game.step;
    egui::ScrollArea::vertical()
        .id_salt(("new-game", step))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = (ui.available_width() - 64.0).clamp(320.0, 720.0);
            let left = (ui.available_width() - width) / 2.0;
            ui.horizontal(|ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(12.0);
                    body(ui, studio, steps);
                    ui.add_space(40.0);
                });
            });
        });
}

fn body(ui: &mut Ui, studio: &mut Studio, steps: usize) {
    match &studio.new_game.flow {
        Some(Err(err)) => {
            let hint = format!(
                "{err}. Check {DATA_FILE}, or run cargo run -p xtask -- check-settings to see what is wrong."
            );
            widgets::empty_state(ui, Icon::Info, "The new-game questions did not load", &hint);
            return;
        }
        None => return,
        Some(Ok(_)) => {}
    }
    if studio.new_game.made.is_some() {
        done(ui, studio);
        return;
    }
    let p = studio.palette;
    widgets::progress_bar(
        ui,
        (studio.new_game.step + 1) as f32 / steps.max(1) as f32,
        p.accent,
        ui.available_width(),
    );
    ui.add_space(6.0);
    step_names(ui, studio);
    ui.add_space(22.0);
    if studio.new_game.step + 1 >= steps {
        summary(ui, studio);
    } else {
        questions(ui, studio, steps);
    }
}

/// The steps by name, the current one strong. A step already passed can be clicked.
fn step_names(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(Ok(flow)) = &studio.new_game.flow else {
        return;
    };
    let mut names: Vec<String> = flow
        .data
        .steps()
        .iter()
        .map(|step| step[0].label.clone())
        .collect();
    names.push("Summary".into());
    let current = studio.new_game.step;
    let mut go = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (index, name) in names.iter().enumerate() {
            if index > 0 {
                widgets::text(ui, "·", size::TINY, p.text3);
            }
            let color = if index == current { p.text } else { p.text3 };
            let font = if index == current {
                theme::strong(size::TINY)
            } else {
                theme::body(size::TINY)
            };
            let label = egui::Label::new(egui::RichText::new(name).font(font).color(color)).sense(
                if index < current {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let response = ui.add(label);
            if index < current
                && response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                go = Some(index);
            }
        }
    });
    if let Some(index) = go {
        studio.new_game.step = index;
        studio.new_game.focus = true;
    }
}

/// One step: its questions, then Back and Next.
fn questions(ui: &mut Ui, studio: &mut Studio, steps: usize) {
    let p = studio.palette;
    let Some(Ok(flow)) = studio.new_game.flow.take() else {
        return;
    };
    let step = studio.new_game.step;
    let group: Vec<Question> = flow
        .data
        .steps()
        .get(step)
        .map(|questions| {
            questions
                .iter()
                .map(|question| (*question).clone())
                .collect()
        })
        .unwrap_or_default();
    let mut blocked: Option<String> = None;
    let mut enter = false;
    for (index, question) in group.iter().enumerate() {
        if index > 0 {
            ui.add_space(26.0);
        }
        let title = if index == 0 {
            size::TITLE + 4.0
        } else {
            size::HEADING + 2.0
        };
        ui.add(
            egui::Label::new(
                egui::RichText::new(&question.title)
                    .font(theme::strong(title))
                    .color(p.text),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        widgets::paragraph(ui, &question.help, p.text2);
        ui.add_space(14.0);
        match question.kind {
            QuestionKind::Name => {
                let (why, pressed) = name_field(ui, studio, &flow);
                blocked = blocked.or(why);
                enter |= pressed;
            }
            QuestionKind::Text => {
                let state = &mut studio.new_game;
                let response = widgets::text_box(
                    ui,
                    &mut state.description,
                    "Two players race paper boats down a gutter in the rain.",
                    3,
                );
                if std::mem::take(&mut state.focus) {
                    response.request_focus();
                }
                widgets::text(
                    ui,
                    "Leave it empty to write it later.",
                    size::SMALL,
                    p.text3,
                );
            }
            QuestionKind::One | QuestionKind::Many { .. } => {
                options(ui, studio, &flow, question);
            }
        }
    }
    studio.new_game.flow = Some(Ok(flow));

    ui.add_space(26.0);
    let mut back = false;
    let mut next = false;
    let last = step + 2 == steps;
    ui.horizontal(|ui| {
        if step > 0 && widgets::button(ui, Tone::Secondary, None, "Back").clicked() {
            back = true;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if last { "Review" } else { "Next" };
            let response = ui
                .add_enabled_ui(blocked.is_none(), |ui| {
                    widgets::button(ui, Tone::Primary, Some(Icon::ChevronRight), label)
                })
                .inner;
            match &blocked {
                Some(why) => {
                    response.on_disabled_hover_text(why.as_str());
                }
                None => {
                    if response.on_hover_text("Enter").clicked() {
                        next = true;
                    }
                }
            }
            if !last {
                ui.add_space(4.0);
                widgets::text(ui, "You can change any answer later.", size::SMALL, p.text3);
            }
        });
    });
    // Enter goes on from a step with no text field in use.
    enter |= ui.input(|i| i.key_pressed(Key::Enter)) && ui.memory(|m| m.focused().is_none());
    if enter && blocked.is_none() {
        next = true;
    }
    let state = &mut studio.new_game;
    if back {
        state.step = step.saturating_sub(1);
        state.focus = true;
    } else if next {
        state.step = step + 1;
        state.focus = true;
    }
}

/// The name, with the folder it makes. Returns why Next waits, and whether Enter was pressed.
fn name_field(ui: &mut Ui, studio: &mut Studio, flow: &NewGame) -> (Option<String>, bool) {
    let p = studio.palette;
    let state = &mut studio.new_game;
    let shown = Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(radius::CONTROL)
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.name)
                    .id(egui::Id::new("new-game-name"))
                    .hint_text(egui::RichText::new("Paper Boats").color(p.text3))
                    .frame(Frame::NONE)
                    .char_limit(80)
                    .desired_width(f32::INFINITY)
                    .font(theme::body(size::HEADING + 2.0)),
            )
        });
    let field = shown.inner;
    if field.has_focus() {
        ui.painter().rect_stroke(
            shown.response.rect,
            radius::CONTROL,
            Stroke::new(1.5, p.accent),
            StrokeKind::Inside,
        );
    }
    if std::mem::take(&mut state.focus) {
        field.request_focus();
    }
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    ui.add_space(8.0);
    let (line, color, why) = if state.name.trim().is_empty() {
        (
            "Paper Boats would make engine/games/paper-boats.".to_string(),
            p.text3,
            Some("Give the game a name first.".to_string()),
        )
    } else {
        match slug(&state.name) {
            Ok(slug) => {
                let folder = format!("engine/games/{slug}");
                if flow.root.join(&folder).exists() {
                    let why = format!("{folder} already exists. Pick another name.");
                    (why.clone(), p.danger, Some(why))
                } else {
                    (
                        format!("Makes {folder}, crate {}.", slug.replace('-', "_")),
                        p.text2,
                        None,
                    )
                }
            }
            Err(why) => (why.clone(), p.danger, Some(why)),
        }
    };
    widgets::text(ui, &line, size::SMALL, color);
    (why, enter)
}

/// The options of a pick-one or pick-many question.
fn options(ui: &mut Ui, studio: &mut Studio, flow: &NewGame, question: &Question) {
    let data = &flow.data;
    let state = &mut studio.new_game;
    let offered: Vec<&AnswerOption> = data.offered(question, &state.choices);
    let many = matches!(question.kind, QuestionKind::Many { .. });
    let mut clicked = None;
    ui.spacing_mut().item_spacing.y = 8.0;
    for option in offered {
        let picked = state
            .choices
            .get(&question.id)
            .is_some_and(|picks| picks.contains(&option.id));
        let available = data.available(option);
        let response = option_row(ui, option, picked, many, available, data.engine_phase);
        if available && response.clicked() {
            clicked = Some(option.id.clone());
        }
    }
    if let Some(id) = clicked {
        let picks = state.choices.entry(question.id.clone()).or_default();
        if many {
            if let Some(at) = picks.iter().position(|pick| *pick == id) {
                if let QuestionKind::Many { min } = question.kind {
                    if picks.len() > min {
                        picks.remove(at);
                    }
                }
            } else {
                picks.push(id);
            }
        } else {
            *picks = vec![id];
        }
        state.choices = data.settle(&state.choices);
    }
    if let QuestionKind::Many { min } = question.kind {
        let p = theme::palette(ui.ctx());
        let text = if min == 0 {
            "Optional. Pick any that apply, or none.".to_string()
        } else if min == 1 {
            "Pick one or more.".to_string()
        } else {
            format!("Pick {min} or more.")
        };
        widgets::text(ui, &text, size::SMALL, p.text3);
    }
}

/// One option: a mark, its name, its one-line effect and a pill for recommended or later.
fn option_row(
    ui: &mut Ui,
    option: &AnswerOption,
    picked: bool,
    many: bool,
    available: bool,
    engine_phase: u8,
) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let width = ui.available_width();
    let pill = match (available, option.phase) {
        (false, Some(phase)) => Some((format!("From phase {phase}"), p.text3)),
        _ if option.recommended => Some(("Recommended".to_string(), p.accent)),
        _ => None,
    };
    let pill_room = pill.as_ref().map_or(0.0, |(text, _)| {
        widgets::pill_width(ui.painter(), text) + 12.0
    });
    let text_left = 48.0;
    let wrap = (width - text_left - pill_room - 16.0).max(80.0);
    let (name_color, says_color) = if available {
        (p.text, p.text2)
    } else {
        (p.text3, p.text3.gamma_multiply(0.8))
    };
    let name = ui.painter().layout(
        option.name.clone(),
        theme::strong(size::BODY + 0.5),
        name_color,
        wrap,
    );
    let says = ui.painter().layout(
        option.says.clone(),
        theme::body(size::SMALL + 0.5),
        says_color,
        wrap,
    );
    let height = 14.0 + name.size().y + 3.0 + says.size().y + 14.0;
    let sense = if available {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    let hovered = available && response.hovered();
    let fill = if picked {
        p.selected
    } else if hovered {
        p.hover
    } else {
        p.surface
    };
    let stroke = if picked {
        Stroke::new(1.5, p.accent)
    } else {
        Stroke::new(1.0, p.border)
    };
    let painter = ui.painter();
    painter.rect(rect, radius::CARD, fill, stroke, StrokeKind::Inside);
    let mark = egui::pos2(rect.left() + 24.0, rect.top() + 14.0 + name.size().y / 2.0);
    let mark_color = if !available {
        p.border
    } else if picked {
        p.accent
    } else {
        p.border_strong
    };
    if many {
        let square = Rect::from_center_size(mark, vec2(16.0, 16.0));
        if picked {
            painter.rect_filled(square, 4, p.accent);
            icons::paint(painter, square.shrink(2.0), Icon::Check, p.on_accent);
        } else {
            painter.rect_stroke(square, 4, Stroke::new(1.5, mark_color), StrokeKind::Inside);
        }
    } else {
        painter.circle_stroke(mark, 8.0, Stroke::new(1.5, mark_color));
        if picked {
            painter.circle_filled(mark, 4.5, p.accent);
        }
    }
    let top = rect.top() + 14.0;
    let name_height = name.size().y;
    painter.galley(egui::pos2(rect.left() + text_left, top), name, name_color);
    painter.galley(
        egui::pos2(rect.left() + text_left, top + name_height + 3.0),
        says,
        says_color,
    );
    if let Some((text, color)) = &pill {
        widgets::paint_pill(
            painter,
            egui::pos2(rect.right() - 14.0, rect.top() + 14.0 + name_height / 2.0),
            text,
            *color,
        );
    }
    widgets::focus_ring(ui, &response, rect, radius::CARD);
    if available {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        let phase = option.phase.unwrap_or_default();
        response.on_hover_text(format!(
            "Arrives in phase {phase}. The engine is building phase {engine_phase} now, so this cannot be picked yet."
        ))
    }
}

/// The last step: what Create makes, and the button.
fn summary(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let plan = match studio.new_game.plan() {
        Some(Ok(plan)) => plan.clone(),
        Some(Err(err)) => {
            let err = err.clone();
            widgets::paragraph(ui, &err, p.danger);
            ui.add_space(12.0);
            if widgets::button(ui, Tone::Secondary, None, "Back").clicked() {
                studio.new_game.step = 0;
            }
            return;
        }
        None => return,
    };
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!("Ready to make {}?", plan.name))
                .font(theme::strong(size::TITLE + 4.0))
                .color(p.text),
        )
        .wrap(),
    );
    ui.add_space(4.0);
    widgets::paragraph(
        ui,
        "This is everything Create writes. Nothing is written until you press it.",
        p.text2,
    );
    ui.add_space(18.0);

    let mut go_to = None;
    card(ui, "ANSWERS", |ui| {
        let steps = studio
            .new_game
            .flow
            .as_ref()
            .and_then(|flow| flow.as_ref().ok())
            .map(|flow| flow.data.steps())
            .unwrap_or_default();
        let step_of = |id: &str| {
            steps
                .iter()
                .position(|step| step.iter().any(|question| question.id == id))
        };
        let mut rows: Vec<(String, String, Option<usize>)> =
            vec![("Name".into(), plan.name.clone(), step_of("name"))];
        rows.extend(plan.answers.iter().map(|effect| {
            (
                effect.label.clone(),
                effect.names.join(", "),
                step_of(&effect.question),
            )
        }));
        rows.push((
            "Description".into(),
            if plan.description.is_empty() {
                "None yet".into()
            } else {
                plan.description.clone()
            },
            step_of("description"),
        ));
        for (label, value, step) in rows {
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                widgets::cell(ui, &label, 110.0, theme::body(size::SMALL), p.text3);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(step) = step {
                        if widgets::button(ui, Tone::Ghost, None, "Change").clicked() {
                            go_to = Some(step);
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(value)
                                    .font(theme::body(size::SMALL + 0.5))
                                    .color(p.text),
                            )
                            .truncate(),
                        );
                    });
                });
            });
        }
    });
    if let Some(step) = go_to {
        studio.new_game.step = step;
        studio.new_game.focus = true;
        return;
    }

    card(ui, "MODULES", |ui| {
        let base: Vec<&str> = plan
            .modules
            .iter()
            .filter(|module| module.because == "Every game")
            .map(|module| module.title.as_str())
            .collect();
        let added: Vec<String> = plan
            .modules
            .iter()
            .filter(|module| module.because != "Every game")
            .map(|module| format!("{}, for {}", module.title, module.because))
            .collect();
        widgets::strong(
            ui,
            &format!("Uses {} modules", plan.modules.len()),
            size::BODY,
        );
        ui.add_space(2.0);
        widgets::paragraph(ui, &format!("Every game: {}.", base.join(", ")), p.text2);
        if !added.is_empty() {
            ui.add_space(4.0);
            widgets::paragraph(
                ui,
                &format!("From your answers: {}.", added.join("; ")),
                p.text2,
            );
        }
        let waiting: Vec<&str> = plan
            .modules
            .iter()
            .filter(|module| module.crate_name.is_none())
            .map(|module| module.title.as_str())
            .collect();
        if !waiting.is_empty() {
            ui.add_space(4.0);
            widgets::paragraph(
                ui,
                &format!(
                    "Not built yet, so not in the game's Cargo.toml until they are: {}.",
                    waiting.join(", ")
                ),
                p.text3,
            );
        }
        ui.add_space(10.0);
        widgets::strong(
            ui,
            &format!("Leaves out {} modules", plan.left_out.len()),
            size::BODY,
        );
        ui.add_space(2.0);
        let mut by_phase: BTreeMap<Option<u8>, Vec<&str>> = BTreeMap::new();
        for module in &plan.left_out {
            by_phase
                .entry(module.phase)
                .or_default()
                .push(module.title.as_str());
        }
        for (phase, titles) in by_phase {
            let when = match phase {
                Some(phase) => format!("Phase {phase}"),
                None => "Later".to_string(),
            };
            ui.horizontal_top(|ui| {
                widgets::cell(ui, &when, 70.0, theme::body(size::SMALL), p.text3);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(titles.join(", "))
                            .font(theme::body(size::SMALL + 0.5))
                            .color(p.text2),
                    )
                    .wrap(),
                );
            });
        }
        ui.add_space(4.0);
        widgets::text(
            ui,
            &format!(
                "The studio and agent tools are in every game: {}.",
                plan.tooling
                    .iter()
                    .map(|module| module.title.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            size::SMALL,
            p.text3,
        );
    });

    card(ui, "SETTINGS", |ui| {
        widgets::fact(ui, "Preset", &capitalised(&plan.preset));
        widgets::fact(ui, "Platforms", &plan.answer("platforms"));
        widgets::fact(
            ui,
            "Template",
            &format!(
                "{}. Its starter code arrives with {}.",
                plan.template.name, plan.template.arrives
            ),
        );
        ui.add_space(8.0);
        if plan.settings.is_empty() {
            widgets::text(
                ui,
                "Every setting keeps the engine's default.",
                size::SMALL + 0.5,
                p.text2,
            );
        }
        for setting in &plan.settings {
            setting_row(ui, setting);
        }
        if plan.waiting().next().is_some() {
            ui.add_space(4.0);
            widgets::paragraph(
                ui,
                "Values the engine does not read yet wait in game.ron, and a starter task saves them once it does.",
                p.text3,
            );
        }
    });

    card(ui, "FILES", |ui| {
        let paths: Vec<&str> = plan.files.iter().map(|file| file.path.as_str()).collect();
        ui.add(
            egui::Label::new(
                egui::RichText::new(paths.join("\n"))
                    .font(theme::mono(size::SMALL))
                    .line_height(Some(19.0))
                    .color(p.text),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        widgets::text(
            ui,
            "The design notes in docs/ are the same sections as docs/game/, each Status: Open.",
            size::SMALL,
            p.text3,
        );
    });

    card(ui, "STARTER TASKS", |ui| {
        for task in &plan.tasks {
            ui.horizontal(|ui| {
                ui.set_min_height(24.0);
                widgets::cell(
                    ui,
                    &crate::pages::home::kind_label(
                        mer_agents::TaskKind::parse(&task.kind).unwrap_or_default(),
                    ),
                    80.0,
                    theme::body(size::SMALL),
                    p.text3,
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&task.title)
                            .font(theme::body(size::SMALL + 0.5))
                            .color(p.text),
                    )
                    .truncate(),
                )
                .on_hover_text(&task.intent);
            });
        }
    });

    if let Some(err) = &studio.new_game.error {
        widgets::paragraph(ui, err, p.danger);
        ui.add_space(8.0);
    }
    ui.add_space(8.0);
    let mut back = false;
    let mut create = false;
    ui.horizontal(|ui| {
        if widgets::button(ui, Tone::Secondary, None, "Back").clicked() {
            back = true;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let response = ui
                .add_enabled_ui(plan.blocked.is_none(), |ui| {
                    widgets::button(ui, Tone::Primary, Some(Icon::Plus), "Create")
                })
                .inner;
            match &plan.blocked {
                Some(why) => {
                    response.on_disabled_hover_text(why.as_str());
                }
                None => {
                    if response
                        .on_hover_text(format!(
                            "Writes {} files, adds the crate to the workspace and files {} tasks.",
                            plan.files.len() - 1,
                            plan.tasks.len()
                        ))
                        .clicked()
                    {
                        create = true;
                    }
                }
            }
        });
    });
    if back {
        studio.new_game.step = studio.new_game.step.saturating_sub(1);
    }
    if create {
        make(studio, &plan);
    }
}

/// One setting the answers set: its name (key on hover), value, what it would be otherwise,
/// and where it is saved.
fn setting_row(ui: &mut Ui, setting: &mer_knowledge::new_game::PlannedSetting) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (text, color, why) = if setting.live {
                (
                    "Saved".to_string(),
                    p.accent,
                    format!("Saved in {}", setting.file),
                )
            } else {
                (
                    "Waits".to_string(),
                    p.text3,
                    "The engine does not read this setting yet, so it waits in game.ron."
                        .to_string(),
                )
            };
            widgets::pill(ui, &text, color).on_hover_text(why);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(&setting.name)
                        .font(theme::body(size::SMALL + 0.5))
                        .color(p.text),
                )
                .on_hover_text(format!("{} · {}", setting.key, setting.module));
                widgets::text(ui, &setting.shown, size::SMALL + 0.5, p.text)
                    .on_hover_text(format!("Set by {}", setting.because));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("instead of {}", setting.instead))
                            .font(theme::body(size::SMALL))
                            .color(p.text3),
                    )
                    .truncate(),
                );
            });
        });
    });
}

/// A titled card in the summary.
fn card(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    widgets::section(ui, title);
    ui.add_space(4.0);
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        add(ui);
    });
    ui.add_space(16.0);
}

/// Makes the game, then shows it across the studio.
fn make(studio: &mut Studio, plan: &Plan) {
    let answers = studio.new_game.answers();
    let author = studio.person().to_string();
    let root = studio.project.root.clone();
    match mer_engine_mcp::create_game(&root, &answers, &author) {
        Ok(made) => {
            let created = &made.created;
            studio.new_game.made = Some(Made {
                name: created.plan.name.clone(),
                slug: created.plan.slug.clone(),
                folder: created.plan.folder.clone(),
                files: created.files.len(),
                tasks: made
                    .tasks
                    .iter()
                    .map(|task| (task.id, task.title.clone()))
                    .collect(),
                saved: created.plan.saved().count(),
                waiting: created.plan.waiting().count(),
                problem: made.task_problem.clone(),
            });
            studio.new_game.error = None;
            studio.project.games = mer_knowledge::settings::games(&root);
            studio.project.reload_modules();
            studio.project.reload_tasks_now();
            studio.run(Command::SetGame(created.plan.slug.clone()));
            studio.toast(format!("Made {}", plan.name));
        }
        Err(err) => {
            studio.new_game.error = Some(format!("Create did not make the game: {err}"));
            studio.toast_failure("Create did not make the game");
        }
    }
}

/// After Create: what was made and where to go next.
fn done(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(made) = &studio.new_game.made else {
        return;
    };
    let mut go = None;
    let mut again = false;
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(48.0), Sense::hover());
        ui.painter().rect_filled(tile, 14, p.accent_soft);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(tile.center(), egui::Vec2::splat(26.0)),
            Icon::Check,
            p.accent,
        );
        ui.add_space(14.0);
        widgets::strong(ui, &format!("{} is ready", made.name), size::DISPLAY);
        ui.add_space(4.0);
        ui.set_max_width(560.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "Wrote {} files in {} and added it to the workspace. The studio now shows it. {} starter tasks are on the board.",
                    made.files, made.folder, made.tasks.len()
                ))
                .font(theme::body(size::BODY))
                .color(p.text2),
            )
            .wrap(),
        );
    });
    ui.add_space(20.0);
    card(ui, "NEXT", |ui| {
        widgets::fact(
            ui,
            "Build it",
            &format!("cargo test -p {}", made.slug.replace('-', "_")),
        );
        widgets::fact(
            ui,
            "Settings",
            &format!(
                "{} saved in config/, {} waiting in game.ron until the engine reads them",
                made.saved, made.waiting
            ),
        );
        widgets::fact(
            ui,
            "Design",
            "Every section in docs/ is Open. A person marks one Decided.",
        );
        if let Some(problem) = &made.problem {
            ui.add_space(4.0);
            widgets::paragraph(ui, problem, p.danger);
        }
        ui.add_space(6.0);
        for (id, title) in &made.tasks {
            ui.horizontal(|ui| {
                ui.set_min_height(24.0);
                widgets::cell(
                    ui,
                    &format!("#{id}"),
                    48.0,
                    theme::body(size::SMALL),
                    p.text3,
                );
                let response = ui.add(
                    egui::Label::new(
                        egui::RichText::new(title)
                            .font(theme::body(size::SMALL + 0.5))
                            .color(p.text),
                    )
                    .truncate()
                    .sense(Sense::click()),
                );
                if response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    go = Some(Command::OpenTask(*id));
                }
            });
        }
    });
    ui.horizontal(|ui| {
        if widgets::button(ui, Tone::Secondary, Some(Icon::Plus), "Make another").clicked() {
            again = true;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::button(ui, Tone::Primary, Some(Icon::Tasks), "Open the board").clicked() {
                go = Some(Command::Go(Page::Tasks));
            }
            if widgets::button(
                ui,
                Tone::Secondary,
                Some(Icon::Settings),
                "See its settings",
            )
            .clicked()
            {
                go = Some(Command::Go(Page::Settings));
            }
        });
    });
    if again {
        let root = studio.project.root.clone();
        studio.new_game.start(&root, Page::NewGame);
    }
    if let Some(command) = go {
        studio.run(command);
    }
}

/// `medium` reads as `Medium`.
fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::studio::ThemeChoice;

    fn frame(ctx: &egui::Context, studio: &mut Studio) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| studio.show(ui))
            .textures_delta
            .clear();
    }

    fn engine_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
    }

    /// Every step and the summary draw in both themes, and Cancel goes back.
    #[test]
    fn every_step_draws() {
        let ctx = egui::Context::default();
        let mut studio = Studio::new(&ctx, &engine_root());
        studio.page = Page::Engine;
        studio.run(Command::NewGame);
        frame(&ctx, &mut studio);
        assert_eq!(studio.page, Page::NewGame);
        assert_eq!(
            studio.new_game.back_to,
            Some(Page::Engine),
            "Cancel goes back"
        );
        let steps = match &studio.new_game.flow {
            Some(Ok(flow)) => flow.data.steps().len() + 1,
            Some(Err(err)) => panic!("the questions did not load: {err}"),
            None => panic!("the questions did not load"),
        };
        studio.new_game.name = "Paper Boats".into();
        studio
            .new_game
            .choices
            .insert("dimension".into(), vec!["2d".into()]);
        if let Some(Ok(flow)) = &studio.new_game.flow {
            studio.new_game.choices = flow.data.settle(&studio.new_game.choices);
        }
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            studio.settings.theme = theme;
            for step in 0..steps {
                studio.new_game.step = step;
                frame(&ctx, &mut studio);
                frame(&ctx, &mut studio);
            }
        }
        let plan = studio.new_game.plan().unwrap().as_ref().unwrap();
        assert_eq!(plan.slug, "paper-boats");
        assert!(plan.blocked.is_none());
    }

    /// Picking 2D moves the camera to a 2D one, and a later-phase option cannot be picked.
    #[test]
    fn answers_settle_as_they_change() {
        let mut state = State::default();
        state.start(&engine_root(), Page::Home);
        let Some(Ok(flow)) = &state.flow else {
            panic!("the questions did not load");
        };
        assert_eq!(state.choices["camera"], ["third_person"]);
        let mut given = state.choices.clone();
        given.insert("dimension".into(), vec!["2d".into()]);
        given.insert("world".into(), vec!["open_world".into()]);
        let settled = flow.data.settle(&given);
        assert_eq!(settled["camera"], ["fixed_scene"]);
        assert_eq!(settled["world"], ["one_scene"]);
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let path = entry.unwrap().path();
            let target = to.join(path.file_name().unwrap());
            if path.is_dir() {
                copy_dir(&path, &target);
            } else {
                std::fs::copy(&path, &target).unwrap();
            }
        }
    }

    /// Create makes the game in a copy of the project and the studio switches to it.
    #[test]
    fn create_makes_the_game_and_shows_it() {
        let root = std::env::temp_dir().join(format!("mer_editor_new_game_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        copy_dir(
            &engine_root().join("docs/game-engine"),
            &root.join("docs/game-engine"),
        );
        std::fs::create_dir_all(root.join("engine/games")).unwrap();
        std::fs::copy(
            engine_root().join("engine/Cargo.toml"),
            root.join("engine/Cargo.toml"),
        )
        .unwrap();
        let ctx = egui::Context::default();
        let mut studio = Studio::new(&ctx, &root);
        studio.run(Command::NewGame);
        frame(&ctx, &mut studio);
        studio.new_game.name = "Gutter Race".into();
        let plan = studio.new_game.plan().unwrap().clone().unwrap();
        make(&mut studio, &plan);
        frame(&ctx, &mut studio);
        frame(&ctx, &mut studio);
        assert!(
            studio.new_game.made.is_some(),
            "{:?}",
            studio.new_game.error
        );
        assert_eq!(studio.game(), Some("gutter-race"));
        assert!(root.join("engine/games/gutter-race/game.ron").is_file());
        let starter = studio
            .project
            .tasks
            .iter()
            .filter(|task| task.meta.game == "gutter-race")
            .count();
        assert!(starter >= 3, "{starter}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
