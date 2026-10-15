//! Changes: what agents and people changed since the last commit, file by file.

use std::time::{Duration, Instant};

use egui::{pos2, vec2, Align2, Color32, Rect, Sense, Stroke, Ui, UiBuilder};

use crate::git::{self, ChangedFile, DiffLine, LineKind};
use crate::icons::Icon;
use crate::shell;
use crate::studio::Studio;
use crate::theme::{self, radius, size, Palette};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    selected: Option<String>,
    diff: Option<(ChangedFile, Instant, Vec<DiffLine>)>,
}

impl State {
    pub fn select(&mut self, path: String) {
        self.selected = Some(path);
        self.diff = None;
    }
}

const COMMIT_LATER: &str =
    "Committing from the studio is not built yet. Commit with git, or ask an agent to.";

fn status_color(p: &Palette, letter: &str) -> Color32 {
    match letter {
        "A" | "U" => p.accent,
        "D" | "!" => p.danger,
        "R" | "C" => p.running,
        _ => p.review,
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let changes = studio.project.changes.clone();
    let subtitle = match (&changes.error, changes.files.len()) {
        (Some(_), _) => "Git is not available for this folder.".to_string(),
        (None, 0) => format!(
            "On {}. Nothing changed since the last commit.",
            changes.branch
        ),
        (None, 1) => format!(
            "On {}. 1 file changed since the last commit.",
            changes.branch
        ),
        (None, n) => format!(
            "On {}. {n} files changed since the last commit.",
            changes.branch
        ),
    };
    shell::header(ui, "Changes", &subtitle, |ui| {
        shell::soon(ui, Tone::Primary, Some(Icon::Check), "Commit", COMMIT_LATER);
        if widgets::icon_button(ui, Icon::Refresh, "Look again").clicked() {
            studio.project.refresh_changes();
            studio.changes.diff = None;
        }
    });

    if let Some(error) = &changes.error {
        widgets::empty_state(ui, Icon::Branch, "No git history here", error);
        return;
    }
    if changes.files.is_empty() {
        widgets::empty_state(
            ui,
            Icon::Check,
            "All clear",
            "The working tree matches the last commit. When an agent edits files, they appear here for review.",
        );
        return;
    }

    let selected = studio
        .changes
        .selected
        .clone()
        .filter(|path| changes.files.iter().any(|file| &file.path == path))
        .unwrap_or_else(|| changes.files[0].path.clone());
    studio.changes.selected = Some(selected.clone());

    let body = ui.available_rect_before_wrap();
    let list = Rect::from_min_max(body.min, pos2(body.left() + 300.0, body.bottom()));
    let view = Rect::from_min_max(
        pos2(list.right() + 4.0, body.top()),
        body.max - vec2(20.0, 16.0),
    );

    let mut child = ui.new_child(UiBuilder::new().max_rect(list.shrink2(vec2(16.0, 0.0))));
    egui::ScrollArea::vertical()
        .id_salt("changed-files")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for file in &changes.files {
                let on = file.path == selected;
                let (rect, response) = widgets::row(ui, 40.0, on);
                let (letter, word) = file.status();
                let color = status_color(&p, letter);
                let badge = Rect::from_center_size(
                    pos2(rect.left() + 18.0, rect.center().y),
                    vec2(20.0, 20.0),
                );
                ui.painter()
                    .rect_filled(badge, 5, color.gamma_multiply(0.16));
                ui.painter().text(
                    badge.center(),
                    Align2::CENTER_CENTER,
                    letter,
                    theme::strong(size::TINY),
                    color,
                );
                let (dir, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
                widgets::paint_truncated(
                    ui.painter(),
                    pos2(rect.left() + 38.0, rect.top() + 4.0),
                    name,
                    theme::body(size::SMALL + 0.5),
                    if on { p.text } else { p.text2 },
                    rect.width() - 46.0,
                );
                widgets::paint_truncated(
                    ui.painter(),
                    pos2(rect.left() + 38.0, rect.top() + 21.0),
                    if dir.is_empty() { "/" } else { dir },
                    theme::body(size::TINY),
                    p.text3,
                    rect.width() - 46.0,
                );
                if response
                    .on_hover_text(format!("{word}: {}", file.path))
                    .clicked()
                {
                    studio.changes.select(file.path.clone());
                }
            }
        });

    let Some(file) = changes.files.iter().find(|file| file.path == selected) else {
        return;
    };
    let stale = studio
        .changes
        .diff
        .as_ref()
        .is_none_or(|(shown, at, _)| shown != file || at.elapsed() > Duration::from_secs(3));
    if stale {
        let lines = git::diff(studio.root(), file);
        studio.changes.diff = Some((file.clone(), Instant::now(), lines));
    }
    let lines = studio
        .changes
        .diff
        .as_ref()
        .map(|(_, _, lines)| lines.as_slice())
        .unwrap_or_default();
    let mut child = ui.new_child(UiBuilder::new().max_rect(view));
    diff_view(&mut child, &p, file, lines);
    ui.allocate_rect(body, Sense::hover());
}

fn diff_view(ui: &mut Ui, p: &Palette, file: &ChangedFile, lines: &[DiffLine]) {
    let rect = ui.max_rect();
    widgets::surface(ui, rect, radius::CARD);
    let mut inner = ui.new_child(UiBuilder::new().max_rect(rect.shrink(1.0)));
    inner.set_clip_rect(rect.shrink(1.0));
    let added = lines
        .iter()
        .filter(|line| line.kind == LineKind::Added)
        .count();
    let removed = lines
        .iter()
        .filter(|line| line.kind == LineKind::Removed)
        .count();
    inner.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new(&file.path)
                .font(theme::mono(size::SMALL + 0.5))
                .color(p.text),
        );
        ui.label(
            egui::RichText::new(format!("+{added}"))
                .font(theme::mono(size::SMALL))
                .color(p.accent),
        );
        ui.label(
            egui::RichText::new(format!("-{removed}"))
                .font(theme::mono(size::SMALL))
                .color(p.danger),
        );
    });
    let top = inner.cursor().top();
    inner
        .painter()
        .hline(rect.x_range(), top, Stroke::new(1.0, p.border));
    let row_height = 19.0;
    let font = theme::mono(12.5);
    egui::ScrollArea::both()
        .id_salt("diff")
        .auto_shrink([false, false])
        .show_rows(&mut inner, row_height, lines.len(), |ui, range| {
            for line in &lines[range] {
                let width = ui.available_width().max(rect.width());
                let (row, _) = ui.allocate_exact_size(vec2(width, row_height), Sense::hover());
                let (fill, mark, color) = match line.kind {
                    LineKind::Added => (p.added, "+", p.text),
                    LineKind::Removed => (p.removed, "-", p.text),
                    LineKind::Hunk => (p.hover, "", p.running),
                    LineKind::Note => (Color32::TRANSPARENT, "", p.text3),
                    LineKind::Context => (Color32::TRANSPARENT, "", p.text2),
                };
                if fill != Color32::TRANSPARENT {
                    ui.painter().rect_filled(row, 0, fill);
                }
                let number = |n: Option<u32>| n.map_or(String::new(), |n| n.to_string());
                let painter = ui.painter();
                painter.text(
                    pos2(row.left() + 44.0, row.center().y),
                    Align2::RIGHT_CENTER,
                    number(line.old),
                    font.clone(),
                    p.text3,
                );
                painter.text(
                    pos2(row.left() + 88.0, row.center().y),
                    Align2::RIGHT_CENTER,
                    number(line.new),
                    font.clone(),
                    p.text3,
                );
                painter.text(
                    pos2(row.left() + 100.0, row.center().y),
                    Align2::LEFT_CENTER,
                    mark,
                    font.clone(),
                    color,
                );
                painter.text(
                    pos2(row.left() + 114.0, row.center().y),
                    Align2::LEFT_CENTER,
                    line.text.replace('\t', "    "),
                    font.clone(),
                    color,
                );
            }
        });
}
