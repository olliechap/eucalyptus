//! Changes: what agents and people changed since the last commit, grouped by the task that
//! claims each file or by folder, with each file's diff: text line by line, pictures side by
//! side, sounds as waveforms. Protected files and edits to gates or the protected-area map
//! stand out, with who must approve them.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::SystemTime;

use egui::{
    pos2, vec2, Align, Align2, Color32, ColorImage, Key, Layout, Rect, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, UiBuilder, Vec2,
};
use mer_agents::{Task, TaskState};
use mer_asset_pipeline::{decode_png, decode_wav, AssetKind};

use crate::git::{self, ChangedFile, DiffLine, LineKind, Status};
use crate::icons::{self, Icon};
use crate::people::{glob, People};
use crate::shell::{self, matches};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size, Palette};
use crate::viewport;
use crate::widgets::{self, Tone};

/// How the list groups files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Grouping {
    /// Under the task whose write set claims each file.
    #[default]
    Task,
    /// Under the folder each file is in.
    Folder,
}

#[derive(Default)]
pub struct State {
    selected: Option<String>,
    /// Narrows the list by path, state or task.
    pub filter: String,
    pub grouping: Grouping,
    /// Scroll the list to the selected file on the next frame.
    reveal: bool,
    listing: Option<Listing>,
    shown: Option<Shown>,
    pending: Option<(Stamp, Receiver<Compare>)>,
    /// Diffs read so far, so each new one gets its own texture names and wrap cache.
    reads: u64,
    wrapped: Option<Wrapped>,
}

impl State {
    /// Shows `path`, scrolling the list to it. Clears a filter that would hide it.
    pub fn select(&mut self, path: String) {
        if !self.filter.is_empty() && !matches(&path, &self.filter) {
            self.filter.clear();
        }
        self.selected = Some(path);
        self.reveal = true;
    }
}

const COMMIT_LATER: &str =
    "Committing needs a commit flow with a message and the task it closes (collaboration, P2).";
const LAND_LATER: &str = "Landing an approved task needs a commit flow with a message and the task it closes (collaboration, P2).";

/// One row of the list, painted at a fixed height so long lists only draw what is on screen.
const ROW: f32 = 40.0;

/// Why a file stands out beyond its diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    /// The protected-area map: it decides who must approve which files.
    ProtectionMap,
    /// A verification gate: its thresholds decide what passes.
    Gate,
}

impl Flag {
    pub fn of(path: &str) -> Option<Flag> {
        let name = path.rsplit('/').next().unwrap_or(path);
        if name.starts_with("protected-areas") {
            Some(Flag::ProtectionMap)
        } else if path.split('/').any(|part| part == "gates") {
            Some(Flag::Gate)
        } else {
            None
        }
    }

    fn label(self) -> &'static str {
        match self {
            Flag::ProtectionMap => "Protection map",
            Flag::Gate => "Gate",
        }
    }

    fn explain(self) -> &'static str {
        match self {
            Flag::ProtectionMap => {
                "This edits the protected-area map, which decides who must approve which files."
            }
            Flag::Gate => "This edits a verification gate, whose thresholds decide what passes.",
        }
    }
}

/// The task each file belongs to: the task whose write set matches it, preferring tasks still
/// open, then the most recently updated. Tasks are `(id, open, updated, write set)`.
pub fn owners(paths: &[&str], tasks: &[(u64, bool, u64, &[String])]) -> Vec<Option<u64>> {
    let mut claiming: Vec<&(u64, bool, u64, &[String])> = tasks
        .iter()
        .filter(|(_, _, _, write_set)| !write_set.is_empty())
        .collect();
    claiming.sort_by_key(|(id, open, updated, _)| (!open, std::cmp::Reverse(*updated), *id));
    paths
        .iter()
        .map(|path| {
            claiming
                .iter()
                .find(|(_, _, _, write_set)| write_set.iter().any(|pattern| glob(pattern, path)))
                .map(|(id, ..)| *id)
        })
        .collect()
}

/// Settings that changed between a removed line and the added line that replaced it:
/// `downstream_kbps_avg: 24.0` then `28.0` gives `("downstream_kbps_avg", "24.0", "28.0")`.
pub fn changed_numbers(lines: &[DiffLine]) -> Vec<(String, String, String)> {
    let mut found: Vec<(String, String, String)> = Vec::new();
    let mut removed: Vec<&str> = Vec::new();
    let mut added: Vec<&str> = Vec::new();
    let mut flush = |removed: &mut Vec<&str>, added: &mut Vec<&str>| {
        for (old, new) in removed.iter().zip(added.iter()) {
            let before = numbers(old);
            for (name, value) in numbers(new) {
                if let Some((_, was)) = before.iter().find(|(known, _)| *known == name) {
                    if *was != value && !found.iter().any(|(seen, ..)| *seen == name) {
                        found.push((name, was.clone(), value));
                    }
                }
            }
        }
        removed.clear();
        added.clear();
    };
    for line in lines {
        match line.kind {
            LineKind::Removed => removed.push(&line.text),
            LineKind::Added => added.push(&line.text),
            _ => flush(&mut removed, &mut added),
        }
    }
    flush(&mut removed, &mut added);
    found
}

/// `name: 1.5` pairs in a line of RON, TOML or JSON.
fn numbers(line: &str) -> Vec<(String, String)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !(bytes[at].is_ascii_alphabetic() || bytes[at] == b'_') {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at += 1;
        }
        let name = &line[start..at];
        let mut next = at;
        while next < bytes.len() && matches!(bytes[next], b' ' | b'"') {
            next += 1;
        }
        if next < bytes.len() && matches!(bytes[next], b':' | b'=') {
            next += 1;
            while next < bytes.len() && bytes[next] == b' ' {
                next += 1;
            }
            let value_start = next;
            while next < bytes.len()
                && (bytes[next].is_ascii_digit() || matches!(bytes[next], b'.' | b'-' | b'+'))
            {
                next += 1;
            }
            let value = &line[value_start..next];
            if value.bytes().any(|byte| byte.is_ascii_digit()) {
                out.push((name.to_string(), value.to_string()));
            }
            at = next;
        }
    }
    out
}

/// Who must approve a change to a protected file, as people read it: `network-lead (Sam)`.
fn needs(people: &People, owners: &[String]) -> String {
    let named: Vec<String> = owners
        .iter()
        .map(|owner| match people.roles.get(owner) {
            Some(members) if !members.is_empty() => format!("{owner} ({})", members.join(", ")),
            _ => owner.clone(),
        })
        .collect();
    named.join(" or ")
}

/// The list as it is drawn: groups and their files, rebuilt only when the changed files, the
/// tasks that claim files, the filter or the grouping change.
struct Listing {
    key: (u64, u64, String, Grouping),
    rows: Vec<Row>,
    /// File indices in list order, for the arrow keys.
    order: Vec<usize>,
    /// Which task claims each file, by file index.
    task_of: Vec<Option<u64>>,
    shown: usize,
}

enum Row {
    Header {
        title: String,
        task: Option<(u64, TaskState)>,
        count: usize,
    },
    File(usize),
}

fn files_key(files: &[ChangedFile]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut hasher);
    hasher.finish()
}

/// What the tasks that claim files look like now, to know when to regroup.
fn claims_key(tasks: &[Task]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for task in tasks.iter().filter(|task| !task.meta.write_set.is_empty()) {
        (task.id, task.updated_ms, task.state.as_str()).hash(&mut hasher);
    }
    hasher.finish()
}

fn listing(studio: &Studio) -> Listing {
    let files = &studio.project.changes.files;
    let tasks = &studio.project.tasks;
    let claims: Vec<(u64, bool, u64, &[String])> = tasks
        .iter()
        .filter(|task| !task.meta.write_set.is_empty())
        .map(|task| {
            (
                task.id,
                task.state.is_open(),
                task.updated_ms,
                task.meta.write_set.as_slice(),
            )
        })
        .collect();
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    let task_of = owners(&paths, &claims);
    let filter = studio.changes.filter.trim();
    let visible: Vec<usize> = (0..files.len())
        .filter(|&index| {
            let file = &files[index];
            let task = task_of[index]
                .and_then(|id| studio.project.task(id))
                .map(|task| format!("#{} {}", task.id, task.title))
                .unwrap_or_default();
            let flag = Flag::of(&file.path).map_or("", Flag::label);
            let locked = if studio.project.people.protected(&file.path).is_some() {
                "protected"
            } else {
                ""
            };
            matches(
                &format!(
                    "{} {} {task} {flag} {locked}",
                    file.path,
                    file.status().word()
                ),
                filter,
            )
        })
        .collect();
    // Files that stand out lead their group, and groups with such files lead the list. False
    // for a file that stands out, so it sorts first.
    let quiet = |index: usize| {
        let path = &files[index].path;
        !(Flag::of(path).is_some() || studio.project.people.protected(path).is_some())
    };
    let mut groups: BTreeMap<(u8, String), (Row, Vec<usize>)> = BTreeMap::new();
    for &index in &visible {
        let (key, header) = match studio.changes.grouping {
            Grouping::Folder => {
                let folder = files[index].folder().to_string();
                (
                    (0, folder.clone()),
                    Row::Header {
                        title: if folder.is_empty() {
                            "Project folder".into()
                        } else {
                            folder
                        },
                        task: None,
                        count: 0,
                    },
                )
            }
            Grouping::Task => match task_of[index].and_then(|id| studio.project.task(id)) {
                Some(task) => {
                    let rank = match task.state {
                        TaskState::Review => 0,
                        TaskState::InProgress => 1,
                        TaskState::Todo => 2,
                        TaskState::Done => 3,
                        TaskState::Cancelled => 4,
                    };
                    (
                        (rank, format!("{:020}", u64::MAX - task.updated_ms)),
                        Row::Header {
                            title: format!("#{} {}", task.id, task.title),
                            task: Some((task.id, task.state)),
                            count: 0,
                        },
                    )
                }
                None => (
                    (9, String::new()),
                    Row::Header {
                        title: "No task claims these".into(),
                        task: None,
                        count: 0,
                    },
                ),
            },
        };
        groups
            .entry(key)
            .or_insert_with(|| (header, Vec::new()))
            .1
            .push(index);
    }
    let mut rows = Vec::with_capacity(visible.len() + groups.len());
    let mut order = Vec::with_capacity(visible.len());
    let mut groups: Vec<(Row, Vec<usize>)> = groups.into_values().collect();
    groups.sort_by_key(|(_, members)| members.iter().all(|&index| quiet(index)));
    for (mut header, mut members) in groups {
        members.sort_by(|a, b| (quiet(*a), &files[*a].path).cmp(&(quiet(*b), &files[*b].path)));
        if let Row::Header { count, .. } = &mut header {
            *count = members.len();
        }
        rows.push(header);
        for index in members {
            rows.push(Row::File(index));
            order.push(index);
        }
    }
    Listing {
        key: (
            files_key(files),
            claims_key(tasks),
            studio.changes.filter.clone(),
            studio.changes.grouping,
        ),
        rows,
        order,
        task_of,
        shown: visible.len(),
    }
}

/// What a file's diff was read from, to read it again when the file changes.
#[derive(Clone, Debug, PartialEq)]
struct Stamp {
    file: ChangedFile,
    modified: Option<SystemTime>,
    bytes: Option<u64>,
}

impl Stamp {
    fn of(root: &Path, file: &ChangedFile) -> Self {
        let meta = std::fs::metadata(root.join(&file.path)).ok();
        Self {
            file: file.clone(),
            modified: meta.as_ref().and_then(|meta| meta.modified().ok()),
            bytes: meta.map(|meta| meta.len()),
        }
    }
}

/// One side of a picture or sound comparison.
enum Side<T> {
    /// Not there: a new file has no before, a deleted one no after.
    Absent(&'static str),
    /// Read, with facts such as its pixels or length.
    Read(T, Vec<String>),
    Failed(String),
}

impl<T> Side<T> {
    fn map<U>(self, change: impl FnOnce(T) -> U) -> Side<U> {
        match self {
            Side::Absent(why) => Side::Absent(why),
            Side::Read(value, facts) => Side::Read(change(value), facts),
            Side::Failed(why) => Side::Failed(why),
        }
    }
}

/// A file's diff, read off the UI thread.
enum Compare {
    Text(Vec<DiffLine>),
    Image([Side<ColorImage>; 2]),
    Audio([Side<Vec<f32>>; 2]),
}

/// The diff on screen.
struct Shown {
    stamp: Stamp,
    id: u64,
    view: View,
}

enum View {
    Text(Vec<DiffLine>),
    Image([Side<TextureHandle>; 2]),
    Audio([Side<Vec<f32>>; 2]),
}

/// Diff lines cut to the view's width: (line, first byte, end byte) per row.
struct Wrapped {
    key: (u64, usize),
    rows: Vec<(usize, usize, usize)>,
}

/// Reads one file's diff: before from the last commit, after from the working tree.
fn compare(root: &Path, file: &ChangedFile) -> Compare {
    let status = file.status();
    let kind = AssetKind::of(Path::new(&file.path));
    let before = || -> Option<Vec<u8>> {
        if status == Status::New {
            return None;
        }
        git::at_head(root, file.from.as_deref().unwrap_or(&file.path))
    };
    let after = || -> Option<Vec<u8>> {
        if status == Status::Deleted {
            return None;
        }
        std::fs::read(root.join(&file.path)).ok()
    };
    match kind {
        Some(AssetKind::Image) => {
            let read = |bytes: &[u8]| -> Side<ColorImage> {
                match decode_png(bytes) {
                    Ok(image) => Side::Read(
                        fit(image.width, image.height, &image.rgba, 1024),
                        vec![
                            format!("{} × {} px", image.width, image.height),
                            widgets::bytes(bytes.len() as u64),
                        ],
                    ),
                    Err(err) => Side::Failed(format!("Did not decode: {err}")),
                }
            };
            Compare::Image([
                side(before(), "Not in the last commit", read),
                side(after(), "Deleted from the working tree", read),
            ])
        }
        Some(AssetKind::Audio) => {
            let read = |bytes: &[u8]| -> Side<Vec<f32>> {
                match decode_wav(bytes) {
                    Ok(wav) => {
                        let channels = usize::from(wav.channels.max(1));
                        let seconds = wav.samples.len() as f32
                            / channels as f32
                            / wav.sample_rate.max(1) as f32;
                        Side::Read(
                            viewport::peaks(&wav.samples, 120),
                            vec![
                                format!("{seconds:.2} s"),
                                match wav.channels {
                                    1 => "Mono".to_string(),
                                    2 => "Stereo".to_string(),
                                    n => format!("{n} channels"),
                                },
                                format!("{} Hz", wav.sample_rate),
                                widgets::bytes(bytes.len() as u64),
                            ],
                        )
                    }
                    Err(err) => Side::Failed(format!(
                        "Did not decode ({err}). {}",
                        widgets::bytes(bytes.len() as u64)
                    )),
                }
            };
            Compare::Audio([
                side(before(), "Not in the last commit", read),
                side(after(), "Deleted from the working tree", read),
            ])
        }
        _ => Compare::Text(
            git::diff(root, file)
                .into_iter()
                .map(|mut line| {
                    if line.text.contains('\t') {
                        line.text = line.text.replace('\t', "    ");
                    }
                    if line.kind == LineKind::Note && line.text == "Binary file." {
                        line.text =
                            "A binary file. The studio has no preview for this kind of file yet."
                                .into();
                    }
                    line
                })
                .collect(),
        ),
    }
}

/// One side read with `read`, or why it is not there.
fn side<T>(
    bytes: Option<Vec<u8>>,
    absent: &'static str,
    read: impl Fn(&[u8]) -> Side<T>,
) -> Side<T> {
    match bytes {
        None => Side::Absent(absent),
        Some(bytes) => read(&bytes),
    }
}

/// Nearest-neighbour shrink so the longest side is at most `max`.
fn fit(width: u32, height: u32, rgba: &[u8], max: u32) -> ColorImage {
    let scale = (max as f32 / width.max(height).max(1) as f32).min(1.0);
    let (w, h) = (
        ((width as f32 * scale) as u32).max(1),
        ((height as f32 * scale) as u32).max(1),
    );
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let sx = (x * width / w).min(width.saturating_sub(1));
            let sy = (y * height / h).min(height.saturating_sub(1));
            let at = ((sy * width + sx) * 4) as usize;
            out.extend_from_slice(rgba.get(at..at + 4).unwrap_or(&[0, 0, 0, 0]));
        }
    }
    ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &out)
}

/// Starts reading the selected file's diff when it changed, and takes in a finished read.
fn keep_diff_fresh(ctx: &egui::Context, studio: &mut Studio, file: &ChangedFile) {
    let root = studio.root().clone();
    let state = &mut studio.changes;
    if let Some((stamp, receiver)) = &state.pending {
        match receiver.try_recv() {
            Ok(compare) => {
                let stamp = stamp.clone();
                state.pending = None;
                state.reads += 1;
                let id = state.reads;
                let texture = |side: Side<ColorImage>, which: &str| {
                    side.map(|image| {
                        ctx.load_texture(
                            format!("changes:{id}:{which}"),
                            image,
                            // Sharp pixels when a small picture is drawn large.
                            TextureOptions::NEAREST,
                        )
                    })
                };
                let view = match compare {
                    Compare::Text(lines) => View::Text(lines),
                    Compare::Audio(sides) => View::Audio(sides),
                    Compare::Image([before, after]) => {
                        View::Image([texture(before, "before"), texture(after, "after")])
                    }
                };
                state.shown = Some(Shown { stamp, id, view });
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
                return;
            }
            Err(TryRecvError::Disconnected) => state.pending = None,
        }
    }
    let stamp = Stamp::of(&root, file);
    let current = state
        .shown
        .as_ref()
        .is_some_and(|shown| shown.stamp == stamp);
    if !current && state.pending.is_none() {
        let (send, receive) = channel();
        let file = file.clone();
        std::thread::spawn(move || {
            let _ = send.send(compare(&root, &file));
        });
        state.pending = Some((stamp, receive));
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let changes = studio.project.changes.clone();
    let counts: Vec<(Status, usize)> = Status::ALL
        .into_iter()
        .map(|status| {
            (
                status,
                changes
                    .files
                    .iter()
                    .filter(|file| file.status() == status)
                    .count(),
            )
        })
        .filter(|(_, count)| *count > 0)
        .collect();
    let protected = changes
        .files
        .iter()
        .filter(|file| studio.project.people.protected(&file.path).is_some())
        .count();
    let subtitle = match (&changes.error, changes.files.len()) {
        (Some(_), _) => "Git could not read this folder.".to_string(),
        (None, 0) => format!(
            "On {}. Nothing changed since the last commit.",
            changes.branch
        ),
        (None, n) => {
            let parts: Vec<String> = counts
                .iter()
                .map(|(status, count)| format!("{count} {}", status.short()))
                .collect();
            let mut line = format!(
                "{n} {} changed since the last commit: {}. On {}.",
                if n == 1 { "file" } else { "files" },
                parts.join(", "),
                changes.branch,
            );
            if protected > 0 {
                line.push_str(&format!(
                    " {protected} {} an owner's approval.",
                    if protected == 1 { "needs" } else { "need" }
                ));
            }
            line
        }
    };
    shell::header(ui, "Changes", &subtitle, |ui| {
        shell::soon(ui, Tone::Primary, Some(Icon::Check), "Commit", COMMIT_LATER);
        shell::soon(ui, Tone::Secondary, None, "Land approved task", LAND_LATER);
        if widgets::icon_button(ui, Icon::Refresh, "Look again").clicked() {
            studio.project.refresh_changes();
            studio.changes.shown = None;
        }
    });

    if let Some(error) = &changes.error {
        let (title, hint) = git::plain_problem(error);
        widgets::empty_state(ui, Icon::Branch, title, &hint);
        return;
    }
    if changes.files.is_empty() {
        widgets::empty_state(
            ui,
            Icon::Check,
            "Nothing changed since the last commit",
            "When an agent or a person edits files, they show up here to review, grouped by the task they belong to.",
        );
        return;
    }

    toolbar(ui, studio, changes.files.len());

    let key = (
        files_key(&changes.files),
        claims_key(&studio.project.tasks),
        studio.changes.filter.clone(),
        studio.changes.grouping,
    );
    if studio
        .changes
        .listing
        .as_ref()
        .is_none_or(|listing| listing.key != key)
    {
        studio.changes.listing = Some(listing(studio));
    }
    let Some(list) = studio.changes.listing.take() else {
        return;
    };

    // The selection stays on a file in the list; the arrow keys move it.
    let mut selected = studio
        .changes
        .selected
        .clone()
        .filter(|path| {
            list.order
                .iter()
                .any(|&index| changes.files[index].path == *path)
        })
        .or_else(|| {
            list.order
                .first()
                .map(|&index| changes.files[index].path.clone())
        });
    if !ui.ctx().egui_wants_keyboard_input() {
        let (up, down) = ui.ctx().input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
            )
        });
        if up || down {
            let at = list
                .order
                .iter()
                .position(|&index| Some(&changes.files[index].path) == selected.as_ref());
            let next = match (at, down) {
                (Some(at), true) => (at + 1).min(list.order.len().saturating_sub(1)),
                (Some(at), false) => at.saturating_sub(1),
                (None, _) => 0,
            };
            if let Some(&index) = list.order.get(next) {
                selected = Some(changes.files[index].path.clone());
                studio.changes.reveal = true;
            }
        }
    }
    studio.changes.selected = selected.clone();

    let body = ui.available_rect_before_wrap();
    let list_width = (body.width() * 0.4).clamp(260.0, 380.0);
    let list_rect = Rect::from_min_max(
        body.min,
        pos2(body.left() + list_width, body.bottom() - 12.0),
    );
    let view = Rect::from_min_max(
        pos2(list_rect.right() + 4.0, body.top()),
        body.max - vec2(20.0, 16.0),
    );

    let mut child = ui.new_child(UiBuilder::new().max_rect(list_rect.shrink2(vec2(16.0, 0.0))));
    file_list(
        &mut child,
        studio,
        &changes.files,
        &list,
        selected.as_deref(),
    );

    let file = selected
        .as_ref()
        .and_then(|path| changes.files.iter().find(|file| &file.path == path))
        .cloned();
    let task = file.as_ref().and_then(|file| {
        let index = changes.files.iter().position(|known| known == file)?;
        list.task_of[index]
    });
    studio.changes.listing = Some(list);
    let Some(file) = file else {
        let mut child = ui.new_child(UiBuilder::new().max_rect(view));
        widgets::empty_state(
            &mut child,
            Icon::Search,
            "Nothing matches",
            "Clear the filter to see every changed file.",
        );
        ui.allocate_rect(body, Sense::hover());
        return;
    };
    keep_diff_fresh(ui.ctx(), studio, &file);
    let mut child = ui.new_child(UiBuilder::new().max_rect(view));
    diff_view(&mut child, studio, &p, &file, task);
    ui.allocate_rect(body, Sense::hover());
}

/// The filter, the grouping and how many files show.
fn toolbar(ui: &mut Ui, studio: &mut Studio, total: usize) {
    let p = studio.palette;
    ui.horizontal(|ui| {
        ui.add_space(28.0);
        ui.spacing_mut().item_spacing.x = 10.0;
        let field = widgets::search_field(
            ui,
            &mut studio.changes.filter,
            "Filter by path, state or task",
            240.0,
        );
        if field.changed() {
            studio.changes.reveal = true;
        }
        let mut grouping = studio.changes.grouping;
        if widgets::segmented(
            ui,
            &mut grouping,
            &[(Grouping::Task, "By task"), (Grouping::Folder, "By folder")],
        ) {
            studio.changes.grouping = grouping;
            studio.changes.reveal = true;
        }
        let shown = studio
            .changes
            .listing
            .as_ref()
            .map_or(total, |listing| listing.shown);
        if shown < total {
            widgets::text(
                ui,
                &format!("{shown} of {total} files"),
                size::SMALL,
                p.text3,
            );
        }
    });
    ui.add_space(10.0);
}

fn file_list(
    ui: &mut Ui,
    studio: &mut Studio,
    files: &[ChangedFile],
    list: &Listing,
    selected: Option<&str>,
) {
    let p = studio.palette;
    if list.rows.is_empty() {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            widgets::text(ui, "Nothing matches", size::BODY, p.text2);
            widgets::text(
                ui,
                "Clear the filter to see every file.",
                size::SMALL,
                p.text3,
            );
        });
        return;
    }
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("changed-files")
        .auto_shrink([false, false]);
    if std::mem::take(&mut studio.changes.reveal) {
        if let Some(at) = list.rows.iter().position(
            |row| matches!(row, Row::File(index) if Some(files[*index].path.as_str()) == selected),
        ) {
            let height = ui.available_height();
            scroll = scroll.vertical_scroll_offset((at as f32 * ROW - height / 3.0).max(0.0));
        }
    }
    let mut clicked = None;
    let mut open_task = None;
    // Rows sit flush: show_rows counts the spacing in each row's height.
    ui.spacing_mut().item_spacing.y = 0.0;
    scroll.show_rows(ui, ROW, list.rows.len(), |ui, range| {
        for row in &list.rows[range] {
            match row {
                Row::Header { title, task, count } => {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    let base = rect.bottom() - 11.0;
                    let mut right = rect.right() - 6.0;
                    let count_text = format!("{count}");
                    let galley =
                        ui.painter()
                            .layout_no_wrap(count_text, theme::body(size::TINY), p.text3);
                    right -= galley.size().x;
                    ui.painter()
                        .galley(pos2(right, base - galley.size().y / 2.0), galley, p.text3);
                    if let Some((_, state)) = task {
                        right -= 6.0;
                        let pill = widgets::paint_pill(
                            ui.painter(),
                            pos2(right, base),
                            state.label(),
                            p.state(*state),
                        );
                        right = pill.left();
                    }
                    let font = theme::strong(size::TINY);
                    let max = right - rect.left() - 14.0;
                    if task.is_some() {
                        widgets::paint_truncated_centered(
                            ui.painter(),
                            pos2(rect.left() + 6.0, base),
                            title,
                            font,
                            p.text2,
                            max,
                        );
                    } else {
                        widgets::paint_path(
                            ui.painter(),
                            pos2(rect.left() + 6.0, base),
                            title,
                            font,
                            p.text2,
                            max,
                        );
                    }
                    let hint = match task {
                        Some((id, _)) => format!("{title}\nOpen task #{id}"),
                        None => title.clone(),
                    };
                    let response = response.on_hover_text(hint);
                    if let Some((id, _)) = task {
                        if response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            open_task = Some(*id);
                        }
                    }
                }
                Row::File(index) => {
                    let file = &files[*index];
                    if file_row(ui, studio, file, Some(file.path.as_str()) == selected) {
                        clicked = Some(file.path.clone());
                    }
                }
            }
        }
    });
    if let Some(path) = clicked {
        studio.changes.selected = Some(path);
    }
    if let Some(id) = open_task {
        studio.run(Command::OpenTask(id));
    }
}

fn status_color(p: &Palette, status: Status) -> Color32 {
    match status {
        Status::New => p.accent,
        Status::Deleted | Status::Conflict => p.danger,
        Status::Renamed | Status::Copied => p.running,
        Status::Changed => p.review,
    }
}

fn file_icon(path: &str) -> Icon {
    AssetKind::of(Path::new(path)).map_or(Icon::Data, crate::pages::content::kind_icon)
}

/// One file in the list. True when clicked.
fn file_row(ui: &mut Ui, studio: &Studio, file: &ChangedFile, on: bool) -> bool {
    let p = studio.palette;
    let (rect, response) = widgets::row(ui, ROW, on);
    let status = file.status();
    let color = status_color(&p, status);
    let flag = Flag::of(&file.path);
    let area = studio.project.people.protected(&file.path);
    if flag.is_some() {
        ui.painter().rect_filled(
            Rect::from_min_size(
                rect.left_top() + vec2(0.0, 6.0),
                vec2(3.0, rect.height() - 12.0),
            ),
            radius::PILL,
            p.danger,
        );
    }
    let badge = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(24.0, 24.0));
    ui.painter()
        .rect_filled(badge, 6, color.gamma_multiply(0.14));
    icons::paint(
        ui.painter(),
        Rect::from_center_size(badge.center(), Vec2::splat(14.0)),
        file_icon(&file.path),
        color,
    );
    let mut right = rect.right() - 8.0;
    let mut marks = Vec::new();
    if area.is_some() {
        marks.push((Icon::Lock, p.review));
    }
    if flag.is_some() {
        marks.push((Icon::Flag, p.danger));
    }
    for (icon, tint) in marks {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(right - 7.0, rect.top() + 12.0), Vec2::splat(13.0)),
            icon,
            tint,
        );
        right -= 18.0;
    }
    let text_left = rect.left() + 38.0;
    widgets::paint_path(
        ui.painter(),
        pos2(text_left, rect.top() + 12.0),
        file.name(),
        theme::body(size::SMALL + 0.5),
        if on { p.text } else { p.text2 },
        right - text_left - 4.0,
    );
    let second = match studio.changes.grouping {
        Grouping::Task if !file.folder().is_empty() => {
            format!("{} · {}", status.word(), file.folder())
        }
        _ => status.word().to_string(),
    };
    widgets::paint_path(
        ui.painter(),
        pos2(text_left, rect.top() + 28.0),
        &second,
        theme::body(size::TINY),
        p.text3,
        rect.right() - text_left - 8.0,
    );
    let mut hint = format!("{}: {}", status.word(), file.path);
    if let Some(from) = &file.from {
        hint.push_str(&format!("\nFrom {from}"));
    }
    if let Some(area) = area {
        hint.push_str(&format!(
            "\nProtected. Needs {}",
            needs(&studio.project.people, &area.owners)
        ));
    }
    if let Some(flag) = flag {
        hint.push_str(&format!("\n{}", flag.explain()));
    }
    response.on_hover_text(hint).clicked()
}

fn diff_view(ui: &mut Ui, studio: &mut Studio, p: &Palette, file: &ChangedFile, task: Option<u64>) {
    let rect = ui.max_rect();
    widgets::surface(ui, rect, radius::CARD);
    let mut inner = ui.new_child(UiBuilder::new().max_rect(rect.shrink(1.0)));
    inner.set_clip_rect(rect.shrink(1.0));
    let status = file.status();
    let shown = studio
        .changes
        .shown
        .as_ref()
        .filter(|shown| shown.stamp.file.path == file.path);
    let shown_id = shown.map(|shown| shown.id);
    let lines: &[DiffLine] = match shown.map(|shown| &shown.view) {
        Some(View::Text(lines)) => lines,
        _ => &[],
    };
    let added = lines
        .iter()
        .filter(|line| line.kind == LineKind::Added)
        .count();
    let removed = lines
        .iter()
        .filter(|line| line.kind == LineKind::Removed)
        .count();

    // Title row: path, then what happened, then counts.
    inner.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.add_space(16.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            if matches!(shown.map(|shown| &shown.view), Some(View::Text(_))) {
                ui.label(
                    egui::RichText::new(format!("-{removed}"))
                        .font(theme::mono(size::SMALL))
                        .color(p.danger),
                );
                ui.label(
                    egui::RichText::new(format!("+{added}"))
                        .font(theme::mono(size::SMALL))
                        .color(p.accent),
                );
            }
            widgets::pill(ui, status.word(), status_color(p, status));
            let (cell, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            widgets::paint_path(
                ui.painter(),
                cell.left_center(),
                &file.path,
                theme::mono(size::SMALL + 0.5),
                p.text,
                cell.width(),
            );
            response.on_hover_text(&file.path);
        });
    });

    // What the file needs beyond reading: its task, an owner, a gate or the protection map.
    let area = studio.project.people.protected(&file.path).cloned();
    let flag = Flag::of(&file.path);
    let numbers = if flag.is_some() {
        changed_numbers(lines)
    } else {
        Vec::new()
    };
    let task_line = task
        .and_then(|id| studio.project.task(id))
        .map(|task| (task.id, format!("#{} {}", task.id, task.title), task.state));
    let mut open = None;
    if task_line.is_some() || area.is_some() || flag.is_some() || file.from.is_some() {
        inner.horizontal_wrapped(|ui| {
            ui.add_space(16.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if let Some((id, title, state)) = &task_line {
                widgets::pill(ui, state.label(), p.state(*state));
                if ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(title)
                                .font(theme::body(size::SMALL + 0.5))
                                .color(p.text),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    )
                    .on_hover_text(format!("Open task #{id}"))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    open = Some(*id);
                }
            } else {
                widgets::text(ui, "No task claims this file", size::SMALL, p.text3);
            }
            if let Some(from) = &file.from {
                widgets::text(ui, &format!("From {from}"), size::SMALL, p.text3);
            }
        });
        if let Some(area) = &area {
            banner(
                &mut inner,
                p,
                Icon::Lock,
                p.review,
                &format!(
                    "Protected. Needs {} to approve.",
                    needs(&studio.project.people, &area.owners)
                ),
                if area.why.is_empty() {
                    format!("Listed in {}.", People::AREAS)
                } else {
                    format!("{}. Listed in {}.", area.why, People::AREAS)
                },
            );
        }
        if let Some(flag) = flag {
            let detail = if numbers.is_empty() {
                flag.explain().to_string()
            } else {
                let changed: Vec<String> = numbers
                    .iter()
                    .map(|(name, was, now)| format!("{name} {was} → {now}"))
                    .collect();
                format!("{} Changed: {}.", flag.explain(), changed.join(", "))
            };
            banner(&mut inner, p, Icon::Flag, p.danger, flag.label(), detail);
        }
        inner.add_space(8.0);
    }
    let top = inner.cursor().top();
    inner
        .painter()
        .hline(rect.x_range(), top, Stroke::new(1.0, p.border));
    match studio.changes.shown.as_ref().map(|shown| &shown.view) {
        _ if shown_id.is_none() => {
            inner.add_space(24.0);
            inner.vertical_centered(|ui| {
                widgets::text(ui, "Reading the diff…", size::BODY, p.text3);
            });
        }
        Some(View::Text(lines)) => {
            let id = shown_id.unwrap_or_default();
            text_diff(&mut inner, &mut studio.changes.wrapped, p, id, lines, rect);
        }
        Some(View::Image(sides)) => {
            inner.add_space(12.0);
            image_diff(&mut inner, p, sides);
        }
        Some(View::Audio(sides)) => {
            inner.add_space(12.0);
            audio_diff(&mut inner, p, sides);
        }
        None => {}
    }
    if let Some(id) = open {
        studio.run(Command::OpenTask(id));
    }
}

/// A tinted line under the title: an icon, a few strong words and a quieter line.
fn banner(ui: &mut Ui, p: &Palette, icon: Icon, tint: Color32, title: &str, detail: String) {
    ui.add_space(4.0);
    let width = ui.available_width() - 32.0;
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        egui::Frame::new()
            .fill(tint.gamma_multiply(0.1))
            .stroke(Stroke::new(1.0, tint.gamma_multiply(0.35)))
            .corner_radius(radius::CONTROL)
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_width(width - 20.0);
                ui.horizontal_top(|ui| {
                    let (cell, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    icons::paint(ui.painter(), cell, icon, tint);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        widgets::strong(ui, title, size::SMALL + 0.5);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(detail)
                                    .font(theme::body(size::SMALL))
                                    .color(p.text2),
                            )
                            .wrap(),
                        );
                    });
                });
            });
    });
}

/// Cuts each line into rows of at most `columns` characters.
pub fn wrap_rows(lines: &[DiffLine], columns: usize) -> Vec<(usize, usize, usize)> {
    let columns = columns.max(1);
    let mut rows = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let text = &line.text;
        let mut start = 0;
        let mut count = 0;
        for (at, _) in text.char_indices() {
            if count == columns {
                rows.push((index, start, at));
                start = at;
                count = 0;
            }
            count += 1;
        }
        rows.push((index, start, text.len()));
    }
    rows
}

fn text_diff(
    ui: &mut Ui,
    wrapped: &mut Option<Wrapped>,
    p: &Palette,
    id: u64,
    lines: &[DiffLine],
    rect: Rect,
) {
    if let [line] = lines {
        if line.kind == LineKind::Note {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.set_max_width(rect.width() - 64.0);
                widgets::paragraph(ui, &line.text, p.text3);
            });
            return;
        }
    }
    let row_height = 19.0;
    let font = theme::mono(12.5);
    let glyph = ui
        .painter()
        .layout_no_wrap("0000000000".into(), font.clone(), p.text)
        .size()
        .x
        / 10.0;
    let text_left = 114.0;
    let columns = ((rect.width() - text_left - 20.0) / glyph.max(1.0)).floor() as usize;
    if wrapped
        .as_ref()
        .is_none_or(|wrapped| wrapped.key != (id, columns))
    {
        *wrapped = Some(Wrapped {
            key: (id, columns),
            rows: wrap_rows(lines, columns),
        });
    }
    let Some(wrapped) = wrapped.as_ref() else {
        return;
    };
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt("diff")
        .auto_shrink([false, false])
        .show_rows(ui, row_height, wrapped.rows.len(), |ui, range| {
            for &(index, start, end) in &wrapped.rows[range] {
                let line = &lines[index];
                let first = start == 0;
                let (row, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::hover());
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
                let painter = ui.painter();
                if first {
                    let number = |n: Option<u32>| n.map_or(String::new(), |n| n.to_string());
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
                    // The mark carries the colour, so a pale fill still reads.
                    let tint = match line.kind {
                        LineKind::Added => p.accent,
                        LineKind::Removed => p.danger,
                        _ => color,
                    };
                    painter.text(
                        pos2(row.left() + 100.0, row.center().y),
                        Align2::LEFT_CENTER,
                        mark,
                        font.clone(),
                        tint,
                    );
                } else {
                    painter.text(
                        pos2(row.left() + 100.0, row.center().y),
                        Align2::LEFT_CENTER,
                        "↪",
                        font.clone(),
                        p.text3,
                    );
                }
                painter.text(
                    pos2(row.left() + text_left, row.center().y),
                    Align2::LEFT_CENTER,
                    &line.text[start..end],
                    font.clone(),
                    color,
                );
            }
        });
}

/// The two sides' captions.
const SIDES: [&str; 2] = ["Before · last commit", "After · working tree"];

/// Lays out two panels side by side, or one above the other when the view is narrow.
fn two_panels(ui: &mut Ui, height: f32, mut panel: impl FnMut(&mut Ui, usize, Rect)) {
    let area = ui.available_rect_before_wrap().shrink2(vec2(16.0, 0.0));
    let side_by_side = area.width() >= 440.0;
    let rects = if side_by_side {
        let width = (area.width() - 12.0) / 2.0;
        [
            Rect::from_min_size(area.min, vec2(width, height)),
            Rect::from_min_size(area.min + vec2(width + 12.0, 0.0), vec2(width, height)),
        ]
    } else {
        [
            Rect::from_min_size(area.min, vec2(area.width(), height)),
            Rect::from_min_size(
                area.min + vec2(0.0, height + 12.0),
                vec2(area.width(), height),
            ),
        ]
    };
    for (which, rect) in rects.into_iter().enumerate() {
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
        panel(&mut child, which, rect);
    }
    let used = if side_by_side {
        height
    } else {
        height * 2.0 + 12.0
    };
    ui.allocate_space(vec2(area.width(), used));
}

/// The caption, the facts and the well a side is drawn in. Returns the well.
fn side_frame<T>(ui: &mut Ui, p: &Palette, which: usize, rect: Rect, side: &Side<T>) -> Rect {
    ui.painter().text(
        rect.left_top() + vec2(0.0, 8.0),
        Align2::LEFT_CENTER,
        SIDES[which],
        theme::strong(size::TINY),
        p.text3,
    );
    let facts = match side {
        Side::Read(_, facts) => facts.join(" · "),
        Side::Absent(_) | Side::Failed(_) => String::new(),
    };
    ui.painter().text(
        rect.right_top() + vec2(0.0, 8.0),
        Align2::RIGHT_CENTER,
        facts,
        theme::body(size::TINY),
        p.text3,
    );
    let well = Rect::from_min_max(rect.left_top() + vec2(0.0, 20.0), rect.right_bottom());
    ui.painter().rect(
        well,
        radius::CONTROL,
        p.raised,
        Stroke::new(1.0, p.border),
        StrokeKind::Inside,
    );
    let message = match side {
        Side::Absent(why) => Some(why.to_string()),
        Side::Failed(why) => Some(why.clone()),
        Side::Read(..) => None,
    };
    if let Some(message) = message {
        ui.painter().text(
            well.center(),
            Align2::CENTER_CENTER,
            message,
            theme::body(size::SMALL),
            p.text3,
        );
    }
    well
}

fn image_diff(ui: &mut Ui, p: &Palette, sides: &[Side<TextureHandle>; 2]) {
    let height = (ui.available_height() - 24.0).clamp(160.0, 520.0);
    let narrow = ui.available_width() < 472.0;
    let height = if narrow {
        (height - 12.0) / 2.0
    } else {
        height
    };
    two_panels(ui, height, |ui, which, rect| {
        let side = &sides[which];
        let well = side_frame(ui, p, which, rect, side);
        if let Side::Read(texture, _) = side {
            let size = texture.size_vec2();
            let room = well.shrink(12.0);
            let scale = (room.width() / size.x)
                .min(room.height() / size.y)
                .clamp(0.01, 8.0);
            let shown = Rect::from_center_size(room.center(), size * scale);
            checkerboard(ui, p, shown);
            ui.painter().image(
                texture.id(),
                shown,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    });
}

/// A quiet checkerboard behind a picture, so transparent pixels read as transparent.
fn checkerboard(ui: &Ui, p: &Palette, rect: Rect) {
    let cell = 8.0;
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0, p.surface);
    let mut y = rect.top();
    let mut row = 0;
    while y < rect.bottom() {
        let mut x = rect.left() + if row % 2 == 0 { 0.0 } else { cell };
        while x < rect.right() {
            painter.rect_filled(
                Rect::from_min_size(pos2(x, y), Vec2::splat(cell)),
                0,
                p.hover,
            );
            x += cell * 2.0;
        }
        y += cell;
        row += 1;
    }
}

fn audio_diff(ui: &mut Ui, p: &Palette, sides: &[Side<Vec<f32>>; 2]) {
    two_panels(ui, 150.0, |ui, which, rect| {
        let side = &sides[which];
        let well = side_frame(ui, p, which, rect, side);
        if let Side::Read(peaks, _) = side {
            viewport::paint_wave(
                ui.painter(),
                well.shrink2(vec2(14.0, 18.0)),
                peaks,
                if which == 0 { p.text3 } else { p.accent },
            );
        }
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        widgets::text(
            ui,
            "Playing sounds arrives with the audio module's preview player.",
            size::SMALL,
            p.text3,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: LineKind, text: &str) -> DiffLine {
        DiffLine {
            kind,
            old: None,
            new: None,
            text: text.into(),
        }
    }

    #[test]
    fn files_belong_to_the_open_task_that_claims_them() {
        let art = vec!["content/art/**".to_string()];
        let one = vec!["content/art/a.png".to_string()];
        let tasks = [
            (1, false, 900, art.as_slice()),
            (2, true, 100, art.as_slice()),
            (3, true, 500, one.as_slice()),
        ];
        let owned = owners(
            &["content/art/a.png", "content/art/b.png", "src/lib.rs"],
            &tasks,
        );
        assert_eq!(owned, [Some(3), Some(2), None]);
    }

    #[test]
    fn gates_and_the_protection_map_stand_out() {
        assert_eq!(
            Flag::of("engine/agents/protected-areas.toml"),
            Some(Flag::ProtectionMap)
        );
        assert_eq!(
            Flag::of("engine/verify/gates/net_soak_16.ron"),
            Some(Flag::Gate)
        );
        assert_eq!(Flag::of("engine/games/x/gatesway.ron"), None);
    }

    #[test]
    fn changed_thresholds_are_named() {
        let lines = [
            line(LineKind::Hunk, "@@ -1 +1 @@"),
            line(
                LineKind::Removed,
                "(id: \"net.soak.16\", thresholds: (downstream_kbps_avg: 24.0, peak: 48.0))",
            ),
            line(
                LineKind::Added,
                "(id: \"net.soak.16\", thresholds: (downstream_kbps_avg: 28.0, peak: 48.0))",
            ),
        ];
        assert_eq!(
            changed_numbers(&lines),
            [(
                "downstream_kbps_avg".to_string(),
                "24.0".to_string(),
                "28.0".to_string()
            )]
        );
        assert!(changed_numbers(&lines[..2]).is_empty());
        assert_eq!(
            numbers("max_ms = 3"),
            [("max_ms".to_string(), "3".to_string())]
        );
    }

    #[test]
    fn long_lines_wrap_into_rows() {
        let lines = [
            line(LineKind::Added, "abcdefghij"),
            line(LineKind::Context, ""),
        ];
        assert_eq!(
            wrap_rows(&lines, 4),
            [(0, 0, 4), (0, 4, 8), (0, 8, 10), (1, 0, 0)]
        );
        let wide = [line(LineKind::Added, "ééé")];
        assert_eq!(wrap_rows(&wide, 2), [(0, 0, 4), (0, 4, 6)]);
    }

    #[test]
    fn pictures_shrink_to_fit() {
        let image = fit(4, 2, &[255; 32], 2);
        assert_eq!(image.size, [2, 1]);
        assert_eq!(fit(3, 3, &[1; 36], 1024).size, [3, 3]);
    }
}
