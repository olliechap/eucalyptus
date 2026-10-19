//! History: the commits before the working tree, newest first, each with its message, its
//! provenance trailers and the files it changed; a file shows how that commit changed it.
//! Everything is read on background threads and stays on this machine.

use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use egui::{pos2, vec2, Rect, Ui, UiBuilder};
use euc_collab::{Change, FileStatus, RevisionInfo, VcsProvider, VcsRevision};

use super::{text_diff, Wrapped, ROW};
use crate::git;
use crate::icons::Icon;
use crate::studio::Studio;
use crate::theme::{self, radius, size};
use crate::widgets;

/// How many commits the list reads.
const LIMIT: usize = 300;

/// Git's empty tree: the parent a first commit is compared with.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

type Log = Result<Vec<RevisionInfo>, String>;
type Files = (String, Result<Vec<FileStatus>, String>);
type Diff = ((String, String), Vec<git::DiffLine>);

#[derive(Default)]
pub struct History {
    /// The commits, and the commit HEAD was on when they were read.
    log: Option<(Option<String>, Log)>,
    pending_log: Option<(Option<String>, Receiver<Log>)>,
    selected: Option<String>,
    files: Option<Files>,
    pending_files: Option<Receiver<Files>>,
    file: Option<String>,
    diff: Option<Diff>,
    pending_diff: Option<Receiver<Diff>>,
    wrapped: Option<Wrapped>,
    reads: u64,
}

fn take<T>(pending: &mut Option<Receiver<T>>) -> Option<T> {
    let value = pending.as_ref()?.try_recv().ok()?;
    *pending = None;
    Some(value)
}

/// Starts reads that are due and takes in finished ones.
fn keep_fresh(ctx: &egui::Context, studio: &mut Studio) {
    let Some(vcs) = studio.project.vcs.clone() else {
        return;
    };
    let head = studio.project.changes.head.commit.clone();
    let state = &mut studio.changes.history;
    if let Some((at, receiver)) = &state.pending_log {
        if let Ok(log) = receiver.try_recv() {
            state.log = Some((at.clone(), log));
            state.pending_log = None;
        }
    }
    let stale = state.log.as_ref().is_none_or(|(at, _)| *at != head);
    if stale && state.pending_log.is_none() {
        let (send, receive) = channel();
        let vcs = vcs.clone();
        std::thread::spawn(move || {
            let _ = send.send(vcs.log(None, LIMIT).map_err(|err| err.to_string()));
        });
        state.pending_log = Some((head, receive));
    }
    if let Some(files) = take(&mut state.pending_files) {
        state.files = Some(files);
    }
    if let Some(diff) = take(&mut state.pending_diff) {
        state.diff = Some(diff);
        state.reads += 1;
    }
    let commits = match &state.log {
        Some((_, Ok(commits))) => commits.clone(),
        _ => Vec::new(),
    };
    let selected = state
        .selected
        .clone()
        .filter(|id| commits.iter().any(|commit| commit.id == *id))
        .or_else(|| commits.first().map(|commit| commit.id.clone()));
    state.selected = selected.clone();
    if let Some(id) = &selected {
        if state.files.as_ref().is_none_or(|(at, _)| at != id) && state.pending_files.is_none() {
            let (send, receive) = channel();
            let (vcs, id) = (vcs.clone(), id.clone());
            std::thread::spawn(move || {
                let files = vcs
                    .changes_in(&VcsRevision::Id(id.clone()))
                    .map_err(|err| err.to_string());
                let _ = send.send((id, files));
            });
            state.pending_files = Some(receive);
            state.file = None;
        }
        let commit = commits.iter().find(|commit| commit.id == *id);
        if let (Some(commit), Some(file)) = (commit, &state.file) {
            let key = (id.clone(), file.clone());
            if state.diff.as_ref().is_none_or(|(at, _)| *at != key) && state.pending_diff.is_none()
            {
                let (send, receive) = channel();
                let parent = commit
                    .parents
                    .first()
                    .cloned()
                    .unwrap_or_else(|| EMPTY_TREE.into());
                let vcs = vcs.clone();
                std::thread::spawn(move || {
                    let lines = git::diff_lines(vcs.diff(
                        Path::new(&key.1),
                        VcsRevision::Id(parent),
                        VcsRevision::Id(key.0.clone()),
                    ));
                    let _ = send.send((key, lines));
                });
                state.pending_diff = Some(receive);
            }
        }
    }
    if state.pending_log.is_some() || state.pending_files.is_some() || state.pending_diff.is_some()
    {
        ctx.request_repaint_after(Duration::from_millis(60));
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    keep_fresh(ui.ctx(), studio);
    let p = studio.palette;
    let commits = match &studio.changes.history.log {
        None => {
            widgets::empty_state(ui, Icon::Branch, "Reading the history…", "");
            return;
        }
        Some((_, Err(error))) => {
            let (title, hint) = git::plain_problem(error);
            widgets::empty_state(ui, Icon::Branch, title, &hint);
            return;
        }
        Some((_, Ok(commits))) if commits.is_empty() => {
            widgets::empty_state(
                ui,
                Icon::Branch,
                "No commits yet",
                "Commit a changelist from the working tree and it shows up here.",
            );
            return;
        }
        Some((_, Ok(commits))) => commits.clone(),
    };
    let body = ui.available_rect_before_wrap();
    let list_width = (body.width() * 0.4).clamp(260.0, 420.0);
    let list_rect = Rect::from_min_max(
        body.min + vec2(16.0, 0.0),
        pos2(body.left() + list_width - 16.0, body.bottom() - 12.0),
    );
    let view = Rect::from_min_max(
        pos2(body.left() + list_width + 4.0, body.top()),
        body.max - vec2(20.0, 16.0),
    );

    // The commits.
    let mut child = ui.new_child(UiBuilder::new().max_rect(list_rect));
    let selected = studio.changes.history.selected.clone();
    let mut clicked = None;
    child.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("history")
        .auto_shrink([false, false])
        .show_rows(&mut child, ROW + 6.0, commits.len(), |ui, range| {
            for commit in &commits[range] {
                let on = selected.as_deref() == Some(commit.id.as_str());
                let (rect, response) = widgets::row(ui, ROW + 6.0, on);
                let left = rect.left() + 10.0;
                widgets::paint_path(
                    ui.painter(),
                    pos2(left, rect.top() + 13.0),
                    &commit.summary,
                    theme::body(size::SMALL + 0.5),
                    if on { p.text } else { p.text2 },
                    rect.width() - 20.0,
                );
                let mut line = format!(
                    "{} · {} · {}",
                    commit.short_id(),
                    commit.author,
                    widgets::ago(commit.time.saturating_mul(1000))
                );
                if let Some(task) = commit.trailer("Eucalyptus-Task") {
                    line.push_str(&format!(" · {task}"));
                }
                widgets::paint_path(
                    ui.painter(),
                    pos2(left, rect.top() + 31.0),
                    &line,
                    theme::body(size::TINY),
                    p.text3,
                    rect.width() - 20.0,
                );
                if response.on_hover_text(&commit.message).clicked() {
                    clicked = Some(commit.id.clone());
                }
            }
        });
    if let Some(id) = clicked {
        studio.changes.history.selected = Some(id);
    }

    // The commit: message, trailers, files, and the picked file's diff.
    let Some(commit) = commits
        .iter()
        .find(|commit| Some(&commit.id) == studio.changes.history.selected.as_ref())
        .cloned()
    else {
        return;
    };
    widgets::surface(ui, view, radius::CARD);
    let mut inner = ui.new_child(UiBuilder::new().max_rect(view.shrink2(vec2(16.0, 12.0))));
    inner.set_clip_rect(view.shrink(1.0));
    widgets::strong(&mut inner, &commit.summary, size::BODY);
    widgets::text(
        &mut inner,
        &format!(
            "{} · {} <{}> · {}",
            commit.short_id(),
            commit.author,
            commit.email,
            widgets::ago(commit.time.saturating_mul(1000))
        ),
        size::SMALL,
        p.text3,
    );
    let (body_text, trailers) = euc_collab::trailers::parse(&commit.message);
    let rest: String = body_text.lines().skip(1).collect::<Vec<_>>().join("\n");
    if !rest.trim().is_empty() {
        inner.add_space(6.0);
        widgets::paragraph(&mut inner, rest.trim(), p.text2);
    }
    if !trailers.is_empty() {
        inner.add_space(6.0);
        let lines: Vec<String> = trailers
            .iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect();
        inner.label(
            egui::RichText::new(lines.join("\n"))
                .font(theme::mono(size::SMALL))
                .color(p.text2),
        );
    }
    inner.add_space(8.0);
    let files = match &studio.changes.history.files {
        Some((id, Ok(files))) if *id == commit.id => files.clone(),
        Some((id, Err(error))) if *id == commit.id => {
            widgets::paragraph(&mut inner, error, p.danger);
            return;
        }
        _ => {
            widgets::text(&mut inner, "Reading the files…", size::SMALL, p.text3);
            return;
        }
    };
    widgets::section(
        &mut inner,
        &format!(
            "{} {}",
            files.len(),
            if files.len() == 1 { "FILE" } else { "FILES" }
        ),
    );
    let mut picked = None;
    let current = studio.changes.history.file.clone();
    egui::ScrollArea::vertical()
        .id_salt(("history-files", &commit.id))
        .max_height(140.0)
        .auto_shrink([false, true])
        .show(&mut inner, |ui| {
            for file in &files {
                let path = git::slash(&file.path);
                let word = match file.change() {
                    Change::Added => "New",
                    Change::Deleted => "Deleted",
                    Change::Renamed => "Renamed",
                    Change::Copied => "Copied",
                    _ => "Changed",
                };
                let on = current.as_deref() == Some(path.as_str());
                let (rect, response) = widgets::row(ui, 24.0, on);
                ui.painter().text(
                    pos2(rect.left() + 8.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    word,
                    theme::body(size::TINY),
                    p.text3,
                );
                widgets::paint_path(
                    ui.painter(),
                    pos2(rect.left() + 72.0, rect.center().y),
                    &path,
                    theme::mono(size::SMALL),
                    if on { p.text } else { p.text2 },
                    rect.width() - 80.0,
                );
                let hint = match &file.from {
                    Some(from) => format!("{path}\nFrom {}", git::slash(from)),
                    None => path.clone(),
                };
                if response.on_hover_text(hint).clicked() {
                    picked = Some(path);
                }
            }
        });
    if let Some(path) = picked {
        studio.changes.history.file = Some(path);
    }
    let Some(file) = studio.changes.history.file.clone() else {
        inner.add_space(8.0);
        widgets::text(
            &mut inner,
            "Pick a file to see how this commit changed it.",
            size::SMALL,
            p.text3,
        );
        return;
    };
    inner.add_space(8.0);
    let state = &mut studio.changes.history;
    match &state.diff {
        Some(((id, path), lines)) if *id == commit.id && *path == file => {
            let rect = inner.available_rect_before_wrap();
            let id = state.reads;
            text_diff(&mut inner, &mut state.wrapped, &p, id, lines, rect);
        }
        _ => {
            widgets::text(&mut inner, "Reading the diff…", size::SMALL, p.text3);
        }
    }
}
