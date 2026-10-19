//! The commit box: which changelist to commit, its message and trailers, the checks' findings,
//! and Commit. A task's changelist carries the task's provenance trailers; an agent's work is
//! committed only after a person marks its task done. Commit pushes too when the person asks and
//! a remote is set up.

use std::collections::BTreeMap;
use std::path::PathBuf;

use egui::{vec2, Ui};
use euc_agents::TaskState;
use euc_collab::{Changelist, ChangelistId, Home, Participant, Severity, ValidationState};

use super::Listing;
use crate::collab::{self, Job};
use crate::git::ChangedFile;
use crate::icons::Icon;
use crate::studio::Studio;
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

/// The box's height under the file list.
pub const HEIGHT: f32 = 276.0;

/// What the commit box commits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// Whatever is staged.
    #[default]
    Staged,
    /// Every file in one changelist.
    In(Home),
}

/// The box's choices with their file counts, staged first.
fn targets(files: &[ChangedFile], list: &Listing) -> Vec<(Target, usize)> {
    let mut out = Vec::new();
    let staged = files.iter().filter(|file| file.partly_staged()).count();
    if staged > 0 {
        out.push((Target::Staged, staged));
    }
    let mut homes: BTreeMap<&Home, usize> = BTreeMap::new();
    for home in &list.homes {
        *homes.entry(home).or_default() += 1;
    }
    out.extend(
        homes
            .into_iter()
            .map(|(home, count)| (Target::In(home.clone()), count)),
    );
    out
}

fn label(studio: &Studio, target: &Target, lists: &[Changelist]) -> String {
    match target {
        Target::Staged => "Staged files".into(),
        Target::In(Home::Default) => "Default changelist".into(),
        Target::In(Home::Listed(id)) => lists
            .iter()
            .find(|cl| cl.id == *id)
            .map_or_else(|| "A changelist".into(), |cl| cl.title().to_string()),
        Target::In(Home::Task(task)) => task
            .parse()
            .ok()
            .and_then(|id| studio.project.task(id))
            .map_or_else(
                || format!("Task {task}"),
                |task| format!("#{} {}", task.id, task.title),
            ),
    }
}

/// The files a target covers, by path from the repository root.
fn files_of(target: &Target, files: &[ChangedFile], list: &Listing) -> Vec<PathBuf> {
    files
        .iter()
        .enumerate()
        .filter(|(index, file)| match target {
            Target::Staged => file.partly_staged(),
            Target::In(home) => list.homes.get(*index) == Some(home),
        })
        .map(|(_, file)| PathBuf::from(&file.path))
        .collect()
}

/// The message a target starts with.
fn prefill(studio: &Studio, target: &Target, lists: &[Changelist]) -> String {
    match target {
        Target::In(Home::Listed(id)) => lists
            .iter()
            .find(|cl| cl.id == *id)
            .map(|cl| cl.description.clone())
            .unwrap_or_default(),
        Target::In(Home::Task(task)) => task
            .parse()
            .ok()
            .and_then(|id| studio.project.task(id))
            .map(|task| task.title.clone())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// The changelist Commit would submit, and whether it is stored on disk.
fn changelist(
    studio: &Studio,
    target: &Target,
    files: Vec<PathBuf>,
    lists: &[Changelist],
) -> (Changelist, bool) {
    let person = studio.project.changes.person.clone();
    let message = studio.changes.message.trim().to_string();
    let (mut cl, stored) = match target {
        Target::In(Home::Task(task)) => {
            match task.parse().ok().and_then(|id| studio.project.task(id)) {
                Some(task) => (collab::task_changelist(task, &person, files.clone()), false),
                None => (Changelist::new(ChangelistId(0), &message), false),
            }
        }
        Target::In(Home::Listed(id)) => match lists.iter().find(|cl| cl.id == *id) {
            Some(stored) => (stored.clone(), true),
            None => (Changelist::new(ChangelistId(0), &message), false),
        },
        _ => (Changelist::new(ChangelistId(0), &message), false),
    };
    // A stored changelist's own list may hold files that are no longer changed; commit the
    // changed ones the box worked out.
    cl.files = files;
    if cl.authors.is_empty() {
        cl.authors.push(Participant::human(&person));
    }
    cl.description = message;
    (cl, stored)
}

pub fn show(
    ui: &mut Ui,
    studio: &mut Studio,
    files: &[ChangedFile],
    list: &Listing,
    lists: &[Changelist],
) {
    let p = studio.palette;
    let rect = ui.max_rect();
    widgets::surface(ui, rect, radius::CARD);
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(12.0, 10.0))));
    let ui = &mut ui;
    let choices = targets(files, list);
    if !choices
        .iter()
        .any(|(target, _)| *target == studio.changes.target)
    {
        if let Some((first, _)) = choices.first() {
            studio.changes.target = first.clone();
            studio.changes.message = prefill(studio, first, lists);
        }
    }
    let target = studio.changes.target.clone();
    let covered = files_of(&target, files, list);
    let (cl, stored) = changelist(studio, &target, covered.clone(), lists);

    ui.horizontal(|ui| {
        widgets::strong(ui, "Commit", size::SMALL + 0.5);
        let mut picked = None;
        egui::ComboBox::from_id_salt("commit-target")
            .selected_text(
                egui::RichText::new(label(studio, &target, lists))
                    .font(theme::body(size::SMALL + 0.5)),
            )
            .width((ui.available_width() - 8.0).max(80.0))
            .show_ui(ui, |ui| {
                for (choice, count) in &choices {
                    let text = format!("{} ({count})", label(studio, choice, lists));
                    if ui.selectable_label(*choice == target, text).clicked() {
                        picked = Some(choice.clone());
                    }
                }
            })
            .response
            .on_hover_text("The changelist to commit");
        if let Some(choice) = picked.filter(|choice| *choice != target) {
            let message = prefill(studio, &choice, lists);
            if !message.is_empty() || studio.changes.message.trim().is_empty() {
                studio.changes.message = message;
            }
            studio.changes.target = choice;
        }
    });
    ui.add_space(6.0);
    widgets::text_box(
        ui,
        &mut studio.changes.message,
        "What the change does, in one line, then more if it helps",
        2,
    );
    if !cl.trailers.is_empty() {
        ui.add_space(4.0);
        let lines: Vec<String> = cl
            .trailers
            .iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect();
        ui.label(
            egui::RichText::new(lines.join("\n"))
                .font(theme::mono(size::TINY))
                .color(p.text3),
        )
        .on_hover_text("Trailers from the task, added under the message");
    }

    // The last checks, when they covered these files.
    let checked = studio
        .changes
        .jobs
        .checked
        .as_ref()
        .filter(|(paths, _)| *paths == covered)
        .map(|(_, state)| state.clone());
    if let Some(state) = &checked {
        ui.add_space(4.0);
        let findings = state
            .done()
            .map(|done| done.findings.clone())
            .unwrap_or_default();
        if findings.is_empty() {
            widgets::text(ui, "The checks passed.", size::SMALL, p.accent);
        }
        let all: Vec<String> = findings
            .iter()
            .map(|finding| format!("{}: {}", finding.check, finding.message))
            .collect();
        for finding in findings.iter().take(3) {
            let color = match finding.severity {
                Severity::Error => p.danger,
                Severity::Warning => p.review,
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&finding.message)
                        .font(theme::body(size::TINY))
                        .color(color),
                )
                .truncate(),
            )
            .on_hover_text(all.join("\n"));
        }
        if findings.len() > 3 {
            widgets::text(
                ui,
                &format!("and {} more", findings.len() - 3),
                size::TINY,
                p.text3,
            )
            .on_hover_text(all.join("\n"));
        }
    }

    // Push, Check and Commit along the bottom.
    let remote = studio.project.changes.remote.clone();
    let busy = studio
        .changes
        .jobs
        .running
        .as_ref()
        .map(|running| format!("Wait for {} to finish.", running.label.to_lowercase()));
    let waiting = busy.clone().or_else(|| {
        covered
            .is_empty()
            .then(|| "Nothing to commit here. Stage files, or pick another changelist.".into())
    });
    let commit_waiting = waiting.clone().or_else(|| {
        studio
            .changes
            .message
            .trim()
            .is_empty()
            .then(|| "Write what the change does first.".into())
    });
    let land = match &target {
        Target::In(Home::Task(task)) => task
            .parse()
            .ok()
            .and_then(|id| studio.project.task(id))
            .filter(|task| task.state == TaskState::Done)
            .map(|task| task.id),
        _ => None,
    };
    let failed = matches!(checked, Some(ValidationState::Failed(_)));
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let title = match land {
                    Some(id) => format!("Land task #{id}"),
                    None => format!(
                        "Commit {} {}",
                        covered.len(),
                        if covered.len() == 1 { "file" } else { "files" }
                    ),
                };
                let commit = ui
                    .add_enabled_ui(commit_waiting.is_none(), |ui| {
                        widgets::button(ui, Tone::Primary, Some(Icon::Check), &title)
                    })
                    .inner
                    .on_disabled_hover_text(commit_waiting.clone().unwrap_or_default())
                    .on_hover_text(if failed {
                        "The last checks found problems; Commit runs them again first."
                    } else {
                        "Runs the checks, then commits when nothing blocks it."
                    });
                if commit.clicked() {
                    studio.changes.checking = covered.clone();
                    let push = studio.changes.push_after && remote.is_some();
                    collab::start(
                        studio,
                        Job::Submit {
                            cl: cl.clone(),
                            push,
                            stored,
                        },
                    );
                }
                let check = ui
                    .add_enabled_ui(waiting.is_none(), |ui| {
                        widgets::button(ui, Tone::Secondary, None, "Check")
                    })
                    .inner
                    .on_disabled_hover_text(waiting.clone().unwrap_or_default())
                    .on_hover_text(
                        "Runs the pre-submit checks: files, locks, provenance, assets and the project's own checks",
                    );
                if check.clicked() {
                    studio.changes.checking = covered.clone();
                    collab::start(studio, Job::Check(cl.clone()));
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            match &remote {
                Some(remote) => {
                    widgets::switch(ui, &mut studio.changes.push_after);
                    widgets::text(ui, &format!("Push to {remote}"), size::SMALL, p.text2)
                        .on_hover_text("Send the commit to the remote straight after");
                }
                None => {
                    widgets::text(ui, "No remote: commits stay here", size::SMALL, p.text3)
                        .on_hover_text("Add a remote with git remote add to push");
                }
            }
        });
    });
}
