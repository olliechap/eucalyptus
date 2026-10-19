//! The edit history: every transaction, newest first, with who made it and when.
//!
//! Undo and Redo act on your own steps in the focused document (`Ctrl Z`, `Ctrl Shift Z`,
//! `Ctrl Y`). An agent's changes wait here for review while the project requires it.

use egui::{pos2, Align2, Ui};
use euc_editor_core::{HistoryFilter, ParticipantId, TxState};
use serde_json::json;

use crate::icons::Icon;
use crate::studio::{Command, Studio};
use crate::theme::{self, size};
use crate::widgets::{self, Tone};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Who {
    #[default]
    Everyone,
    Me,
    Agents,
}

#[derive(Default)]
pub struct State {
    pub who: Who,
    /// The transaction opened to show what it changed.
    pub open: Option<u64>,
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let focus = studio.editing.focus.clone();
    let me = ParticipantId::LOCAL;
    let core = &studio.editing.core;
    let next_undo = core
        .transactions
        .next_undo(&focus, me)
        .map(|tx| tx.label.clone());
    let next_redo = core
        .transactions
        .next_redo(&focus, me)
        .map(|tx| tx.label.clone());
    ui.horizontal(|ui| {
        let undo = ui.add_enabled_ui(next_undo.is_some(), |ui| {
            widgets::button(ui, Tone::Secondary, Some(Icon::Refresh), "Undo")
        });
        let undo = match &next_undo {
            Some(label) => undo.inner.on_hover_text(format!("Undo {label} (Ctrl Z)")),
            None => undo
                .inner
                .on_disabled_hover_text(format!("Nothing of yours to undo in {focus}.")),
        };
        if undo.clicked() {
            studio.run(Command::Undo);
        }
        let redo = ui.add_enabled_ui(next_redo.is_some(), |ui| {
            widgets::button(ui, Tone::Ghost, None, "Redo")
        });
        let redo = match &next_redo {
            Some(label) => redo
                .inner
                .on_hover_text(format!("Redo {label} (Ctrl Shift Z or Ctrl Y)")),
            None => redo.inner.on_disabled_hover_text("Nothing undone to redo."),
        };
        if redo.clicked() {
            studio.run(Command::Redo);
        }
        ui.add_space(10.0);
        for (who, label) in [
            (Who::Everyone, "Everyone"),
            (Who::Me, "Mine"),
            (Who::Agents, "Agents"),
        ] {
            if widgets::chip(ui, label, studio.panels.history.who == who).clicked() {
                studio.panels.history.who = who;
            }
        }
    });
    ui.add_space(8.0);

    let staged = studio.editing.core.transactions.staged_groups();
    for group in &staged {
        widgets::card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::strong(
                    ui,
                    &format!("{} waits for review", group.author.name),
                    size::SMALL + 0.5,
                );
                widgets::text(
                    ui,
                    &format!("{} changes", group.transactions.len()),
                    size::SMALL,
                    p.text3,
                );
            });
            ui.horizontal(|ui| {
                if widgets::button(ui, Tone::Primary, Some(Icon::Check), "Accept").clicked() {
                    studio.run(Command::Edit(
                        "stage.accept".into(),
                        json!({"group": group.group.0}),
                    ));
                }
                if widgets::button(ui, Tone::Ghost, Some(Icon::Close), "Reject").clicked() {
                    studio.run(Command::Edit(
                        "stage.reject".into(),
                        json!({"group": group.group.0}),
                    ));
                }
            });
        });
        ui.add_space(6.0);
    }

    let who = studio.panels.history.who;
    let history: Vec<_> = studio
        .editing
        .core
        .transactions
        .history(&HistoryFilter {
            limit: Some(500),
            ..HistoryFilter::default()
        })
        .into_iter()
        .filter(|tx| match who {
            Who::Everyone => true,
            Who::Me => tx.author.id == me,
            Who::Agents => tx.author.is_agent(),
        })
        .collect();
    if history.is_empty() {
        widgets::empty_state(
            ui,
            Icon::Changes,
            "No edits yet",
            "Changes to settings made in Cvars, the inspector or the Settings page are listed here, with who made them and when. Ctrl Z takes back your last one.",
        );
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("edit_history")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for tx in history {
                let open = studio.panels.history.open == Some(tx.id.0);
                let (rect, response) = widgets::row(ui, 44.0, open);
                let faded = matches!(
                    tx.state,
                    TxState::Undone | TxState::Rejected | TxState::Superseded
                );
                let color = if faded { p.text3 } else { p.text };
                let painter = ui.painter();
                widgets::paint_truncated(
                    painter,
                    pos2(rect.left() + 10.0, rect.top() + 5.0),
                    &tx.label,
                    theme::body(size::SMALL + 0.5),
                    color,
                    rect.width() - 120.0,
                );
                let who = if tx.author.is_agent() {
                    format!("{} (agent)", tx.author.name)
                } else {
                    tx.author.name.clone()
                };
                let mut meta = vec![who, widgets::ago(tx.time_ms)];
                if tx.merged > 0 {
                    meta.push(format!("{} edits merged", tx.merged + 1));
                }
                if tx.state != TxState::Done {
                    meta.push(tx.state.label().to_string());
                }
                if tx.evicted {
                    meta.push("past the undo memory".into());
                }
                widgets::paint_truncated(
                    painter,
                    pos2(rect.left() + 10.0, rect.top() + 24.0),
                    &meta.join(" \u{b7} "),
                    theme::body(size::TINY),
                    p.text3,
                    rect.width() - 20.0,
                );
                painter.text(
                    pos2(rect.right() - 10.0, rect.top() + 12.0),
                    Align2::RIGHT_CENTER,
                    tx.document.as_str(),
                    theme::body(size::TINY),
                    p.text3,
                );
                if response.clicked() {
                    studio.panels.history.open = if open { None } else { Some(tx.id.0) };
                }
                if open {
                    for line in &tx.targets {
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            widgets::text(ui, line, size::TINY, p.text2);
                        });
                    }
                    if tx.ops > tx.targets.len() {
                        ui.horizontal(|ui| {
                            ui.add_space(14.0);
                            widgets::text(
                                ui,
                                &format!("and {} more", tx.ops - tx.targets.len()),
                                size::TINY,
                                p.text3,
                            );
                        });
                    }
                    ui.add_space(4.0);
                }
            }
        });
}
