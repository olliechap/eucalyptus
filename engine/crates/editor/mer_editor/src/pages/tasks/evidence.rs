//! A task's evidence: the files it changes, its checks, attachments and runs, who must approve
//! it, and an accept or reject for each image and sound it made.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use egui::{pos2, vec2, Align, Layout, Rect, Sense, Ui, Vec2};
use mer_agents::{CheckOutcome, FileDecision, Task, TaskChange, TaskState};
use mer_asset_pipeline::AssetKind;
use mer_verify::ProposalStatus;

use super::model::Standing;
use crate::git::Status;
use crate::icons::{self, Icon};
use crate::pages::content::kind_icon;
use crate::people::glob;
use crate::project::{Asset, Project};
use crate::shell::{self, harness_name};
use crate::studio::{Command, Studio};
use crate::theme::{self, size, Palette};
use crate::viewport::{self, Thumb, Thumbnails};
use crate::widgets::{self, Tone};

/// The most files the evidence lists before "Show all".
const FILE_ROWS: usize = 6;

/// The most images and sounds the review list draws before "Show all".
const REVIEW_ROWS: usize = 40;

const AUDIO_LATER: &str = "Playback needs an audio output; mer_audio has no output device yet";
const REPLAY_LATER: &str = "Replay viewer arrives in P6";

/// One file the task changes or may change.
pub struct FileRow {
    pub path: String,
    /// A write-set pattern such as `art/sprites/*.png`, not one file.
    pub pattern: bool,
    /// The git status letter and word, when the file has an uncommitted change.
    pub change: Option<(&'static str, &'static str)>,
    pub asset: bool,
    /// Who may approve a change here and why, when the file is in a protected area.
    pub protected: Option<(String, String)>,
}

/// What the evidence block shows for one task, rebuilt when the task or the project changes.
pub struct Evidence {
    /// The task id, its change time, the project generation and the person it was built for.
    key: (u64, u64, u64, String),
    pub files: Vec<FileRow>,
    /// Images and sounds a person can accept or reject one by one.
    pub reviewable: Vec<Asset>,
    pub standing: Standing,
    /// The task's golden proposals: waiting, approved and rejected.
    pub goldens: [usize; 3],
}

impl Evidence {
    pub fn is_for(&self, task: &Task, generation: u64, person: &str) -> bool {
        let (id, updated, built, who) = &self.key;
        (*id, *updated, *built, who.as_str()) == (task.id, task.updated_ms, generation, person)
    }

    pub fn build(project: &Project, task: &Task) -> Self {
        let standing = Standing::of(
            task,
            &project.people,
            &project.changes.files,
            project.person.trim(),
        );
        let assets: HashMap<&str, &Asset> = project
            .assets
            .iter()
            .map(|asset| (asset.path.as_str(), asset))
            .collect();
        let change = |path: &str| {
            project
                .changes
                .files
                .iter()
                .find(|file| file.path == path)
                .map(|file| {
                    let status = file.status();
                    (letter(status), status.word())
                })
        };
        let protected = |path: &str| {
            project
                .people
                .protected(path)
                .map(|area| (area.owners.join(", "), area.why.clone()))
        };
        let mut files: Vec<FileRow> = Vec::new();
        let literal = task
            .meta
            .write_set
            .iter()
            .filter(|path| !path.contains('*'))
            .chain(
                standing
                    .touched
                    .iter()
                    .filter(|path| !task.meta.write_set.contains(path)),
            );
        for pattern in task.meta.write_set.iter().filter(|path| path.contains('*')) {
            files.push(FileRow {
                path: pattern.clone(),
                pattern: true,
                change: None,
                asset: false,
                protected: protected(pattern),
            });
        }
        for path in literal {
            files.push(FileRow {
                path: path.clone(),
                pattern: false,
                change: change(path),
                asset: assets.contains_key(path.as_str()),
                protected: protected(path),
            });
        }
        // Images and sounds: the files named, the changed files, and assets the patterns cover.
        let mut reviewable: Vec<Asset> = Vec::new();
        let mut add = |path: &str| {
            let kind = AssetKind::of(Path::new(path));
            // Goldens and their proposals are reviewed on the Goldens page, beside each other.
            if path.starts_with("goldens/") || path.starts_with("verify/golden-proposals/") {
                return;
            }
            if !matches!(kind, Some(AssetKind::Image | AssetKind::Audio))
                || reviewable.iter().any(|asset| asset.path == path)
            {
                return;
            }
            reviewable.push(match assets.get(path) {
                Some(asset) => (*asset).clone(),
                None => {
                    let meta = std::fs::metadata(project.root.join(path)).ok();
                    Asset {
                        path: path.to_string(),
                        kind: kind.unwrap_or(AssetKind::Image),
                        bytes: meta.as_ref().map_or(0, |meta| meta.len()),
                        modified: meta.and_then(|meta| meta.modified().ok()),
                    }
                }
            });
        };
        for row in files.iter().filter(|row| !row.pattern) {
            add(&row.path);
        }
        let patterns: Vec<&String> = task
            .meta
            .write_set
            .iter()
            .filter(|path| path.contains('*'))
            .collect();
        if !patterns.is_empty() {
            for asset in &project.assets {
                if matches!(asset.kind, AssetKind::Image | AssetKind::Audio)
                    && patterns.iter().any(|pattern| glob(pattern, &asset.path))
                {
                    add(&asset.path);
                }
            }
        }
        let mut goldens = [0; 3];
        for proposal in project.goldens.of_task(task.id) {
            goldens[match proposal.status {
                ProposalStatus::Pending => 0,
                ProposalStatus::Approved { .. } => 1,
                ProposalStatus::Rejected { .. } => 2,
            }] += 1;
        }
        Self {
            key: (
                task.id,
                task.updated_ms,
                project.generation,
                project.person.trim().to_string(),
            ),
            files,
            reviewable,
            standing,
            goldens,
        }
    }

    /// True when there is anything to show beyond who may approve.
    pub fn has_any(&self, task: &Task) -> bool {
        self.goldens != [0; 3]
            || !self.files.is_empty()
            || !task.checks.is_empty()
            || !task.meta.attachments.is_empty()
            || !task.runs.is_empty()
    }
}

/// The per-file review's own state.
#[derive(Default)]
pub struct Review {
    pub thumbs: Thumbnails,
    /// The file being rejected and the note typed for it.
    pub rejecting: Option<(String, String)>,
    /// Put the cursor in the reject note on the next frame.
    pub focus_note: bool,
    pub show_all: bool,
    pub show_files: bool,
    pub batch: Batch,
}

/// The generated and third-party files approving a task in review approves with it, read in
/// the background since it hashes each file.
#[derive(Default)]
pub struct Batch {
    /// The task id and change time it was read for.
    for_task: Option<(u64, u64)>,
    pending: Option<Receiver<Result<Vec<String>, String>>>,
    /// Project-relative paths, or why they did not read.
    pub found: Option<Result<Vec<String>, String>>,
}

impl Batch {
    /// Reads the batch again when the task changed, and takes in a finished read.
    pub fn poll(&mut self, ctx: &egui::Context, root: &Path, task: &Task) {
        let key = (task.id, task.updated_ms);
        if self.for_task != Some(key) {
            self.for_task = Some(key);
            self.found = None;
            let (root, task) = (root.to_path_buf(), task.clone());
            let (send, receive) = channel();
            std::thread::spawn(move || {
                let _ = send.send(mer_agents::task_assets(&root, &task));
            });
            self.pending = Some(receive);
        }
        let Some(receiver) = &self.pending else {
            return;
        };
        match receiver.try_recv() {
            Ok(found) => {
                self.found = Some(found);
                self.pending = None;
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Err(TryRecvError::Disconnected) => self.pending = None,
        }
    }

    /// How many files approving the task approves, once read.
    pub fn count(&self) -> Option<usize> {
        match &self.found {
            Some(Ok(paths)) => Some(paths.len()),
            _ => None,
        }
    }
}

/// How many of the reviewable files are accepted and rejected.
pub fn tally(task: &Task, reviewable: &[Asset]) -> (usize, Vec<String>) {
    let mut accepted = 0;
    let mut rejected = Vec::new();
    for asset in reviewable {
        match task.decision(&asset.path) {
            Some(decision) if decision.accepted => accepted += 1,
            Some(_) => rejected.push(asset.path.clone()),
            None => {}
        }
    }
    (accepted, rejected)
}

/// "3 of 19 accepted, 2 rejected".
pub fn tally_text(total: usize, accepted: usize, rejected: usize) -> String {
    let mut text = format!("{accepted} of {total} accepted");
    if rejected > 0 {
        text.push_str(&format!(", {rejected} rejected"));
    }
    text
}

/// The note that sends rejected files back.
pub fn send_back_note(task: &Task, rejected: &[String], extra: &str) -> String {
    let mut text = format!(
        "Sent back {} rejected {}:",
        rejected.len(),
        if rejected.len() == 1 { "file" } else { "files" }
    );
    for path in rejected {
        text.push_str(&format!("\n- {path}"));
        if let Some(note) = task
            .decision(path)
            .map(|decision| decision.note.trim())
            .filter(|note| !note.is_empty())
        {
            text.push_str(&format!(": {note}"));
        }
    }
    if !extra.trim().is_empty() {
        text.push_str(&format!("\n\n{}", extra.trim()));
    }
    text
}

/// The evidence block. Queues the commands its links run.
pub fn show(
    ui: &mut Ui,
    studio: &mut Studio,
    review: &mut Review,
    task: &Task,
    evidence: &Evidence,
) {
    let p = studio.palette;
    let mut commands = Vec::new();
    widgets::section(ui, "EVIDENCE");
    ui.add_space(4.0);
    if !evidence.has_any(task) {
        widgets::paragraph(
            ui,
            "No files, checks or attachments yet. Agents add them with tasks_update when they move the task to review.",
            p.text3,
        );
        ui.add_space(8.0);
    }

    if !evidence.files.is_empty() {
        sub(ui, &p, &format!("Files {}", evidence.files.len()));
        let shown = if review.show_files {
            evidence.files.len()
        } else {
            evidence.files.len().min(FILE_ROWS)
        };
        for row in &evidence.files[..shown] {
            file_row(ui, &p, row, &mut commands);
        }
        if shown < evidence.files.len()
            && widgets::button(
                ui,
                Tone::Ghost,
                Some(Icon::ChevronRight),
                &format!("Show all {} files", evidence.files.len()),
            )
            .clicked()
        {
            review.show_files = true;
        }
        ui.add_space(8.0);
    }

    if !task.checks.is_empty() {
        let s = &evidence.standing;
        let summary = s.checks_summary();
        sub(ui, &p, &format!("Checks · {summary}"));
        for check in &task.checks {
            check_row(ui, studio, check, &mut commands);
        }
        ui.add_space(8.0);
    }

    if !task.meta.attachments.is_empty() {
        sub(
            ui,
            &p,
            &format!("Attachments {}", task.meta.attachments.len()),
        );
        for path in &task.meta.attachments {
            attachment_row(ui, studio, path, &mut commands);
        }
        ui.add_space(8.0);
    }

    let [waiting, approved, rejected] = evidence.goldens;
    if waiting + approved + rejected > 0 {
        let mut parts = Vec::new();
        for (count, word) in [
            (waiting, "waiting"),
            (approved, "approved"),
            (rejected, "rejected"),
        ] {
            if count > 0 {
                parts.push(format!("{count} {word}"));
            }
        }
        sub(ui, &p, &format!("Goldens · {}", parts.join(", ")));
        let hint = match task.state {
            _ if waiting == 0 => "Its proposed goldens are closed.",
            TaskState::Done => "Marked done: its goldens can be approved now.",
            _ => "A proposed golden is approved after the task is done, on the Goldens page.",
        };
        widgets::text(ui, hint, size::SMALL, p.text3);
        ui.add_space(2.0);
        let label = if waiting > 0 && task.state == TaskState::Done {
            format!("Approve {waiting} goldens")
        } else {
            "Review goldens".to_string()
        };
        if widgets::button(ui, Tone::Secondary, Some(Icon::Image), &label)
            .on_hover_text("Each proposed image beside its approved golden and the difference")
            .clicked()
        {
            commands.push(Command::OpenGoldens(Some(task.id)));
        }
        ui.add_space(8.0);
    }

    if task.state == TaskState::Review {
        review.batch.poll(ui.ctx(), &studio.project.root, task);
        match &review.batch.found {
            Some(Ok(paths)) if !paths.is_empty() => {
                sub(
                    ui,
                    &p,
                    &format!("Assets · {} approved with the task", paths.len()),
                );
                widgets::text(
                    ui,
                    "Generated and third-party files in its batch. A release cook refuses them until a person approves.",
                    size::SMALL,
                    p.text3,
                );
                for path in paths.iter().take(4) {
                    widgets::text(ui, path, size::SMALL, p.text2).on_hover_text(path);
                }
                if paths.len() > 4 {
                    widgets::text(
                        ui,
                        &format!("and {} more", paths.len() - 4),
                        size::SMALL,
                        p.text3,
                    );
                }
                ui.add_space(8.0);
            }
            Some(Err(error)) => {
                sub(ui, &p, "Assets");
                widgets::text(
                    ui,
                    &format!("Its batch did not read: {error}"),
                    size::SMALL,
                    p.danger,
                );
                ui.add_space(8.0);
            }
            _ => {}
        }
    }

    if !task.runs.is_empty() {
        sub(ui, &p, "Runs");
        for run in task.runs.iter().rev() {
            let length = match run.ended_ms {
                Some(end) => duration(end.saturating_sub(run.started_ms)),
                None => format!(
                    "running for {}",
                    duration(now_ms().saturating_sub(run.started_ms))
                ),
            };
            let mut parts = vec![format!("started {}", widgets::ago(run.started_ms)), length];
            if !run.outcome.is_empty() {
                parts.push(run.outcome.clone());
            }
            ui.horizontal_wrapped(|ui| {
                widgets::strong(ui, &harness_name(&run.harness), size::SMALL + 0.5);
                widgets::text(ui, &parts.join(" · "), size::SMALL, p.text2);
            });
        }
        ui.add_space(8.0);
    }

    approvers(ui, studio, task, evidence);
    for command in commands {
        studio.run(command);
    }
}

fn sub(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add_space(2.0);
    widgets::text(ui, text, size::SMALL, p.text2);
    ui.add_space(2.0);
}

fn file_row(ui: &mut Ui, p: &Palette, row: &FileRow, commands: &mut Vec<Command>) {
    let (rect, response) = widgets::row(ui, 30.0, false);
    let painter = ui.painter();
    let icon = match AssetKind::of(Path::new(&row.path)) {
        _ if row.pattern => Icon::Layers,
        Some(kind) => kind_icon(kind),
        None => Icon::Data,
    };
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), Vec2::splat(14.0)),
        icon,
        p.text3,
    );
    let mut right = rect.right() - 8.0;
    if let Some((letter, _)) = row.change {
        painter.text(
            pos2(right, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            letter,
            theme::strong(size::SMALL),
            p.review,
        );
        right -= 16.0;
    }
    if row.protected.is_some() {
        icons::paint(
            painter,
            Rect::from_center_size(pos2(right - 6.0, rect.center().y), Vec2::splat(13.0)),
            Icon::Lock,
            p.review,
        );
        right -= 20.0;
    }
    let (name, folder) = match row.path.rsplit_once('/') {
        Some((folder, name)) if !row.pattern => (name.to_string(), folder.to_string()),
        _ => (row.path.clone(), String::new()),
    };
    let left = rect.left() + 28.0;
    let name_galley = widgets::truncated(
        painter,
        &name,
        theme::body(size::SMALL + 0.5),
        p.text,
        right - left - 4.0,
    );
    let name_w = name_galley.size().x;
    painter.galley(
        pos2(left, rect.center().y - name_galley.size().y / 2.0),
        name_galley,
        p.text,
    );
    if !folder.is_empty() && right - left - name_w > 40.0 {
        widgets::paint_truncated_centered(
            painter,
            pos2(left + name_w + 8.0, rect.center().y),
            &folder,
            theme::body(size::TINY),
            p.text3,
            right - left - name_w - 12.0,
        );
    }
    let mut hint = row.path.clone();
    if let Some((_, word)) = row.change {
        hint.push_str(&format!("\n{word}, not committed. Opens in Changes."));
    } else if row.pattern {
        hint.push_str("\nEvery file this pattern covers.");
    } else if row.asset {
        hint.push_str("\nNo uncommitted change. Opens in Content.");
    } else {
        hint.push_str("\nNo uncommitted change to this file.");
    }
    if let Some((owners, why)) = &row.protected {
        hint.push_str(&format!(
            "\nProtected: only {owners} can approve a change here."
        ));
        if !why.is_empty() {
            hint.push_str(&format!(" {why}."));
        }
    }
    if response.on_hover_text(hint).clicked() {
        if row.change.is_some() {
            commands.push(Command::OpenChange(row.path.clone()));
        } else if row.asset {
            commands.push(Command::OpenAsset(row.path.clone()));
        }
    }
}

fn check_row(ui: &mut Ui, studio: &Studio, check: &mer_agents::Check, commands: &mut Vec<Command>) {
    let p = studio.palette;
    let (word, color) = match check.outcome {
        CheckOutcome::Pass => ("Pass", p.accent),
        CheckOutcome::Fail => ("Fail", p.danger),
        CheckOutcome::Pending => ("Pending", p.review),
        CheckOutcome::Skipped => ("Skipped", p.text3),
    };
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.5, color);
        widgets::strong(ui, &check.name, size::SMALL + 0.5);
        widgets::text(ui, word, size::SMALL, color);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !check.link.is_empty() {
                link_button(ui, studio, &check.link, commands);
            }
        });
    });
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if !check.detail.is_empty() {
                widgets::paragraph(ui, &check.detail, p.text2);
            }
            let mut who = Vec::new();
            if !check.by.is_empty() {
                who.push(harness_name(&check.by));
            }
            if check.at_ms > 0 {
                who.push(widgets::ago(check.at_ms));
            }
            if !who.is_empty() {
                widgets::text(ui, &who.join(" · "), size::TINY, p.text3);
            }
        });
    });
    ui.add_space(2.0);
}

/// Opens a link that names a file in the project, or copies one that does not.
fn link_button(ui: &mut Ui, studio: &Studio, link: &str, commands: &mut Vec<Command>) {
    let changed = studio.project.changes.files.iter().any(|f| f.path == link);
    let asset = studio.project.assets.iter().any(|a| a.path == link);
    if changed {
        if widgets::icon_button(ui, Icon::Changes, &format!("Open {link} in Changes")).clicked() {
            commands.push(Command::OpenChange(link.to_string()));
        }
    } else if asset {
        if widgets::icon_button(ui, Icon::Content, &format!("Open {link} in Content")).clicked() {
            commands.push(Command::OpenAsset(link.to_string()));
        }
    } else if widgets::icon_button(ui, Icon::Copy, &format!("Copy {link}")).clicked() {
        commands.push(Command::Copy(link.to_string(), "the link"));
    }
}

fn attachment_row(ui: &mut Ui, studio: &Studio, path: &str, commands: &mut Vec<Command>) {
    let p = studio.palette;
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let icon = if path.ends_with(".mrec") {
            Icon::Play
        } else {
            AssetKind::of(Path::new(path)).map_or(Icon::Data, kind_icon)
        };
        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
        icons::paint(ui.painter(), rect, icon, p.text3);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if path.ends_with(".mrec") {
                shell::soon(ui, Tone::Secondary, None, "Open in World", REPLAY_LATER);
            } else {
                link_button(ui, studio, path, commands);
            }
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            widgets::paint_truncated_centered(
                ui.painter(),
                rect.left_center(),
                path,
                theme::body(size::SMALL + 0.5),
                p.text,
                rect.width(),
            );
            response.on_hover_text(path);
        });
    });
}

/// Who must approve, and who did.
fn approvers(ui: &mut Ui, studio: &Studio, task: &Task, evidence: &Evidence) {
    let p = studio.palette;
    let people = &studio.project.people;
    sub(ui, &p, "Approval");
    if let Some(by) = task.approved_by() {
        ui.horizontal_wrapped(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            icons::paint(ui.painter(), rect, Icon::Check, p.accent);
            widgets::text(ui, "Approved by", size::SMALL + 0.5, p.text2);
            widgets::strong(ui, &harness_name(by), size::SMALL + 0.5);
        });
    }
    let required = &evidence.standing.required;
    if required.is_empty() {
        widgets::text(ui, "Any person may approve it.", size::SMALL + 0.5, p.text2);
    } else {
        let who: Vec<String> = required
            .iter()
            .map(|approver| match people.roles.get(approver) {
                Some(members) if !members.is_empty() => {
                    format!("{approver} ({})", members.join(", "))
                }
                Some(_) => format!("{approver} (nobody yet)"),
                None => approver.clone(),
            })
            .collect();
        ui.horizontal_wrapped(|ui| {
            if evidence.standing.protected {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                icons::paint(ui.painter(), rect, Icon::Lock, p.review);
            }
            widgets::text(ui, "Needs", size::SMALL + 0.5, p.text2);
            widgets::strong(ui, &who.join(" or "), size::SMALL + 0.5);
        });
    }
    if task.state == mer_agents::TaskState::Review {
        if let Some(why) = &evidence.standing.refused {
            widgets::text(ui, why, size::SMALL, p.text3);
        }
    }
}

/// Accept or reject each image and sound. Returns the decisions made this frame.
pub fn review_files(
    ui: &mut Ui,
    studio: &Studio,
    review: &mut Review,
    task: &Task,
    reviewable: &[Asset],
) -> Vec<FileDecision> {
    let p = studio.palette;
    let mut decisions = Vec::new();
    if reviewable.is_empty() {
        return decisions;
    }
    let (accepted, rejected) = tally(task, reviewable);
    ui.horizontal(|ui| {
        widgets::section(ui, "IMAGES AND SOUNDS");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::text(
                ui,
                &tally_text(reviewable.len(), accepted, rejected.len()),
                size::SMALL,
                if rejected.is_empty() {
                    p.text3
                } else {
                    p.danger
                },
            );
        });
    });
    ui.add_space(4.0);
    let root = studio.root().clone();
    let mut budget = 3;
    let shown = if review.show_all {
        reviewable.len()
    } else {
        reviewable.len().min(REVIEW_ROWS)
    };
    let editable = task.state.is_open();
    for asset in &reviewable[..shown] {
        let decision = task.decision(&asset.path);
        ui.horizontal(|ui| {
            ui.set_min_height(60.0);
            let (well, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
            ui.painter().rect_filled(well, 8, p.raised);
            match review.thumbs.get(ui.ctx(), &root, asset, &mut budget) {
                Some(Thumb::Texture(texture)) => {
                    let size = texture.size_vec2();
                    let scale = (well.width() / size.x).min(well.height() / size.y);
                    ui.painter().image(
                        texture.id(),
                        Rect::from_center_size(well.center(), size * scale),
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
                Some(Thumb::Wave(peaks)) => {
                    viewport::paint_wave(
                        ui.painter(),
                        well.shrink2(vec2(6.0, 14.0)),
                        &peaks,
                        p.accent,
                    );
                }
                _ => icons::paint(
                    ui.painter(),
                    Rect::from_center_size(well.center(), Vec2::splat(22.0)),
                    kind_icon(asset.kind),
                    p.text3,
                ),
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_enabled_ui(editable, |ui| {
                    let rejected = decision.is_some_and(|d| !d.accepted);
                    let accepted = decision.is_some_and(|d| d.accepted);
                    if decision_button(ui, &p, Icon::Close, "Reject", rejected, p.danger).clicked()
                    {
                        review.rejecting = Some((asset.path.clone(), String::new()));
                        review.focus_note = true;
                    }
                    if decision_button(ui, &p, Icon::Check, "Accept", accepted, p.accent).clicked()
                    {
                        decisions.push(FileDecision {
                            path: asset.path.clone(),
                            accepted: true,
                            ..FileDecision::default()
                        });
                    }
                });
                if asset.kind == AssetKind::Audio {
                    ui.add_enabled_ui(false, |ui| {
                        widgets::icon_button(ui, Icon::Play, AUDIO_LATER);
                    });
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.add_space(8.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let width = ui.available_width();
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
                    widgets::paint_truncated_centered(
                        ui.painter(),
                        rect.left_center(),
                        asset.name(),
                        theme::strong(size::SMALL + 0.5),
                        p.text,
                        width,
                    );
                    response.on_hover_text(&asset.path);
                    let (line, color) = match decision {
                        Some(d) if d.accepted => {
                            (format!("Accepted by {}", harness_name(&d.by)), p.accent)
                        }
                        Some(d) if d.note.is_empty() => {
                            (format!("Rejected by {}", harness_name(&d.by)), p.danger)
                        }
                        Some(d) => (format!("Rejected: {}", d.note), p.danger),
                        None => (asset.folder().to_string(), p.text3),
                    };
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
                    widgets::paint_truncated_centered(
                        ui.painter(),
                        rect.left_center(),
                        &line,
                        theme::body(size::TINY),
                        color,
                        width,
                    );
                    response.on_hover_text(&line);
                });
            });
        });
        let rejecting = review
            .rejecting
            .as_ref()
            .is_some_and(|(path, _)| *path == asset.path);
        if rejecting {
            let mut done = None;
            let focus = std::mem::take(&mut review.focus_note);
            if let Some((_, note)) = review.rejecting.as_mut() {
                ui.horizontal(|ui| {
                    ui.add_space(64.0);
                    ui.vertical(|ui| {
                        let edit = ui.add(
                            egui::TextEdit::singleline(note)
                                .hint_text("What is wrong with it? (optional)")
                                .desired_width(f32::INFINITY),
                        );
                        if focus {
                            edit.request_focus();
                        }
                        let enter = (edit.lost_focus() || edit.has_focus())
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.horizontal(|ui| {
                            if widgets::button(ui, Tone::Secondary, None, "Reject").clicked()
                                || enter
                            {
                                done = Some(true);
                            }
                            if widgets::button(ui, Tone::Ghost, None, "Cancel").clicked() {
                                done = Some(false);
                            }
                        });
                    });
                });
            }
            match done {
                Some(true) => {
                    let (path, note) = review.rejecting.take().unwrap_or_default();
                    decisions.push(FileDecision {
                        path,
                        accepted: false,
                        note: note.trim().to_string(),
                        ..FileDecision::default()
                    });
                }
                Some(false) => review.rejecting = None,
                None => {}
            }
        }
    }
    if shown < reviewable.len()
        && widgets::button(
            ui,
            Tone::Ghost,
            Some(Icon::ChevronRight),
            &format!("Show all {}", reviewable.len()),
        )
        .clicked()
    {
        review.show_all = true;
    }
    if editable && accepted + rejected.len() < reviewable.len() {
        let undecided: Vec<&Asset> = reviewable
            .iter()
            .filter(|asset| task.decision(&asset.path).is_none())
            .collect();
        ui.add_space(4.0);
        if widgets::button(
            ui,
            Tone::Ghost,
            Some(Icon::Check),
            &format!("Accept the other {}", undecided.len()),
        )
        .on_hover_text("Accepts every image and sound not decided yet")
        .clicked()
        {
            decisions.extend(undecided.into_iter().map(|asset| FileDecision {
                path: asset.path.clone(),
                accepted: true,
                ..FileDecision::default()
            }));
        }
    }
    ui.add_space(12.0);
    decisions
}

/// A square button that stays tinted when its decision is the one made.
fn decision_button(
    ui: &mut Ui,
    p: &Palette,
    icon: Icon,
    tooltip: &str,
    on: bool,
    color: egui::Color32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let hovered = response.hovered() && ui.is_enabled();
    if on {
        ui.painter()
            .rect_filled(rect, 8, color.gamma_multiply(0.18));
    } else if hovered {
        ui.painter().rect_filled(rect, 8, p.hover);
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(16.0)),
        icon,
        if on || hovered { color } else { p.text2 },
    );
    response
        .on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The change that records `decisions`.
pub fn decide(decisions: Vec<FileDecision>) -> TaskChange {
    TaskChange {
        decisions,
        ..TaskChange::default()
    }
}

/// "42 min", "3 h 5 min".
pub fn duration(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0 => format!("{} s", ms / 1000),
        1..=59 => format!("{minutes} min"),
        60..=1439 if minutes.is_multiple_of(60) => format!("{} h", minutes / 60),
        60..=1439 => format!("{} h {} min", minutes / 60, minutes % 60),
        _ => format!("{} d", minutes / 1440),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// One letter for a file's change, beside its name.
fn letter(status: Status) -> &'static str {
    match status {
        Status::New => "A",
        Status::Changed => "M",
        Status::Deleted => "D",
        Status::Renamed => "R",
        Status::Copied => "C",
        Status::Conflict => "!",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_agents::{TaskKind, TaskMeta, TaskState};

    fn asset(path: &str) -> Asset {
        Asset {
            path: path.into(),
            kind: AssetKind::Image,
            bytes: 0,
            modified: None,
        }
    }

    #[test]
    fn rejected_files_go_back_with_their_notes() {
        let mut task = Task {
            id: 1,
            title: "Sprites".into(),
            intent: String::new(),
            kind: TaskKind::Content,
            state: TaskState::Review,
            created_by: "claude-code".into(),
            created_ms: 0,
            updated_ms: 0,
            meta: TaskMeta::default(),
            checks: Vec::new(),
            decisions: Vec::new(),
            runs: Vec::new(),
            notes: Vec::new(),
        };
        let files = [asset("a.png"), asset("b.png"), asset("c.png")];
        task.decisions = vec![
            FileDecision {
                path: "a.png".into(),
                accepted: true,
                ..FileDecision::default()
            },
            FileDecision {
                path: "b.png".into(),
                accepted: false,
                note: "too dark".into(),
                ..FileDecision::default()
            },
        ];
        let (accepted, rejected) = tally(&task, &files);
        assert_eq!(
            (accepted, rejected.as_slice()),
            (1, ["b.png".to_string()].as_slice())
        );
        assert_eq!(tally_text(3, 1, 1), "1 of 3 accepted, 1 rejected");
        assert_eq!(tally_text(3, 3, 0), "3 of 3 accepted");
        let note = send_back_note(&task, &rejected, "Keep the palette.");
        assert_eq!(
            note,
            "Sent back 1 rejected file:\n- b.png: too dark\n\nKeep the palette."
        );
        assert_eq!(duration(42 * 60_000), "42 min");
        assert_eq!(duration(185 * 60_000), "3 h 5 min");
    }
}
