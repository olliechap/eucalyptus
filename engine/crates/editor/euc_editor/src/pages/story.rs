//! Story: chapters, missions, dialogue and the cast. The story tools arrive in P5; until then
//! the page lists the story files the active game already has, from its folders, and draws
//! the rest of its final shape disabled.

use std::collections::BTreeMap;

use egui::{pos2, vec2, Align, Align2, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, Vec2};
use euc_asset_pipeline::{AssetFormat, AssetKind};

use crate::icons::{self, Icon};
use crate::pages::content::{self, game_of, Shelf};
use crate::shell::{self, Planned};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

/// The modules the story tools wait on.
const NEEDS: &str = "narrative-cinematics v2, graph-tools v2 and asset-database soft refs";

/// A tab of the mission view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Quest,
    Dialogue,
    Sequence,
    Runs,
}

#[derive(Default)]
pub struct State {
    /// The mission folder picked in the matrix.
    pub mission: Option<String>,
    pub tab: Tab,
    story: Option<Story>,
}

/// What the active game's folders hold, rebuilt when the scan changes.
#[derive(Debug, Default, PartialEq)]
pub struct Story {
    key: (u64, usize, Option<String>),
    /// Chapters with mains or sides, by folder name.
    pub chapters: Vec<Chapter>,
    /// Other folders in `story/`: activities, street events and the like.
    pub others: Vec<Folder>,
    /// Files in `story/` folders, and quest, dialogue and sequence files anywhere.
    pub files: usize,
    /// WAV files among them: voice lines.
    pub voice: usize,
    /// One per folder in `characters/cast/`.
    pub cast: Vec<Folder>,
}

/// A chapter folder: `story/<chapter>/`.
#[derive(Debug, Default, PartialEq)]
pub struct Chapter {
    pub name: String,
    pub path: String,
    pub mains: BTreeMap<String, Mission>,
    pub sides: BTreeMap<String, Mission>,
}

/// A mission folder: `story/<chapter>/mains/<mission>/`.
#[derive(Debug, Default, PartialEq)]
pub struct Mission {
    pub name: String,
    pub path: String,
    /// Indices into `project.assets`.
    pub files: Vec<usize>,
    pub voice: usize,
}

/// A folder and how many files it holds.
#[derive(Debug, Default, PartialEq)]
pub struct Folder {
    pub name: String,
    pub path: String,
    pub files: usize,
}

impl Story {
    /// Reads the story from asset paths: `(index, path, is a WAV)`.
    pub fn read<'a>(paths: impl IntoIterator<Item = (usize, &'a str, bool)>) -> Story {
        let mut chapters: BTreeMap<String, Chapter> = BTreeMap::new();
        let mut others: BTreeMap<String, Folder> = BTreeMap::new();
        let mut cast: BTreeMap<String, Folder> = BTreeMap::new();
        let mut story = Story::default();
        for (index, path, wav) in paths {
            let segments: Vec<&str> = path.split('/').collect();
            let folder_at = |end: usize| segments[..end].join("/");
            if let Some(at) = segments.iter().position(|s| *s == "characters") {
                if segments.get(at + 1) == Some(&"cast") && segments.len() > at + 3 {
                    let name = segments[at + 2];
                    let entry = cast.entry(folder_at(at + 3)).or_insert_with(|| Folder {
                        name: name.to_string(),
                        path: folder_at(at + 3),
                        files: 0,
                    });
                    entry.files += 1;
                }
            }
            let story_format = AssetFormat::of(std::path::Path::new(path))
                .is_some_and(|format| Shelf::of(format) == Shelf::Story);
            let Some(at) = segments.iter().position(|s| *s == "story") else {
                if story_format {
                    story.files += 1;
                }
                continue;
            };
            if segments.len() <= at + 2 {
                story.files += 1;
                continue;
            }
            story.files += 1;
            story.voice += usize::from(wav);
            let chapter = segments[at + 1];
            let kind = segments.get(at + 2).copied();
            let is_mission = matches!(kind, Some("mains" | "sides")) && segments.len() > at + 4;
            if !is_mission {
                let entry = others.entry(folder_at(at + 2)).or_insert_with(|| Folder {
                    name: chapter.to_string(),
                    path: folder_at(at + 2),
                    files: 0,
                });
                entry.files += 1;
                continue;
            }
            let entry = chapters
                .entry(chapter.to_string())
                .or_insert_with(|| Chapter {
                    name: chapter.to_string(),
                    path: folder_at(at + 2),
                    ..Chapter::default()
                });
            let missions = if kind == Some("mains") {
                &mut entry.mains
            } else {
                &mut entry.sides
            };
            let name = segments[at + 3];
            let mission = missions.entry(name.to_string()).or_insert_with(|| Mission {
                name: name.to_string(),
                path: folder_at(at + 4),
                ..Mission::default()
            });
            mission.files.push(index);
            mission.voice += usize::from(wav);
        }
        // A chapter's own folder may also hold loose files; those stay with the chapter.
        others.retain(|path, _| !chapters.values().any(|chapter| chapter.path == *path));
        story.chapters = chapters.into_values().collect();
        story.others = others.into_values().collect();
        story.cast = cast.into_values().collect();
        story
    }

    fn missions(&self) -> usize {
        self.chapters
            .iter()
            .map(|chapter| chapter.mains.len() + chapter.sides.len())
            .sum()
    }

    fn mission(&self, path: &str) -> Option<(&Chapter, &Mission)> {
        self.chapters.iter().find_map(|chapter| {
            chapter
                .mains
                .values()
                .chain(chapter.sides.values())
                .find(|mission| mission.path == path)
                .map(|mission| (chapter, mission))
        })
    }
}

fn update(studio: &mut Studio) {
    let game = studio.game().map(str::to_string);
    let key = (
        studio.project.generation,
        studio.project.assets.len(),
        game.clone(),
    );
    if studio
        .story
        .story
        .as_ref()
        .is_some_and(|story| story.key == key)
    {
        return;
    }
    let assets = &studio.project.assets;
    let mut story = Story::read(
        assets
            .iter()
            .enumerate()
            .filter(|(_, asset)| game.is_none() || game_of(&asset.path) == game.as_deref())
            .map(|(index, asset)| (index, asset.path.as_str(), asset.kind == AssetKind::Audio)),
    );
    story.key = key;
    studio.story.story = Some(story);
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    update(studio);
    shell::header(
        ui,
        "Story",
        "Chapters, missions, dialogue and the cast. The story tools arrive in P5.",
        |ui| {
            let why = format!("Writing missions in the studio arrives in P5 with {NEEDS}.");
            shell::soon(ui, Tone::Primary, Some(Icon::Plus), "New mission", &why);
        },
    );
    let mut file = None;
    let mut open = None;
    egui::ScrollArea::vertical()
        .id_salt("story")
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
                    ui.spacing_mut().item_spacing.y = 12.0;
                    let Some(story) = studio.story.story.take() else {
                        return;
                    };
                    let game = studio.game().unwrap_or("this project").to_string();
                    summary(ui, &story, &game);
                    matrix(ui, studio, &story, &game, &mut open, &mut file);
                    mission_view(ui, studio, &story, &mut open, &mut file);
                    cast(ui, &story, &game, &mut open, &mut file);
                    studio.story.story = Some(story);
                });
        });
    match open {
        Some(Open::Asset(path)) => studio.run(Command::OpenAsset(path)),
        Some(Open::Folder(path)) => content::open_folder(studio, &path),
        None => {}
    }
    if let Some((title, intent)) = file {
        shell::file_task(studio, &title, &intent);
    }
}

/// What a click asks Content to show.
enum Open {
    Asset(String),
    Folder(String),
}

/// One line on what is on disk, and what the page waits on.
fn summary(ui: &mut Ui, story: &Story, game: &str) {
    let p = theme::palette(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        widgets::pill(ui, "Coming in P5", p.text3);
        let text = if story.files == 0 && story.cast.is_empty() {
            format!("No story files in {game} yet.")
        } else {
            format!(
                "On disk in {game}: {} chapters, {} missions, {} story files ({} voice lines), {} cast members.",
                story.chapters.len(),
                story.missions(),
                content::thousands(story.files),
                content::thousands(story.voice),
                story.cast.len()
            )
        };
        widgets::text(ui, &text, size::SMALL + 0.5, p.text2);
    });
    widgets::text(
        ui,
        &format!("Mission status, graphs, signed lines and nightly runs need {NEEDS}."),
        size::SMALL,
        p.text3,
    );
}

/// Chapters across, mains then sides down; each cell a mission folder that exists.
fn matrix(
    ui: &mut Ui,
    studio: &mut Studio,
    story: &Story,
    game: &str,
    open: &mut Option<Open>,
    file: &mut Option<(String, String)>,
) {
    let p = theme::palette(ui.ctx());
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        heading(
            ui,
            Icon::Book,
            "Chapters and missions",
            "Mains and sides by chapter, from story/<chapter>/mains and sides folders. Status, owner and the nightly runner's result fill in with the story tools.",
            &Planned {
                icon: Icon::Book,
                title: "Story matrix",
                body: "Chapters by main and side missions, each cell with the mission's state, owner and nightly runner result.",
                phase: "P5",
                needs: NEEDS,
                controls: &[],
            },
            file,
        );
        ui.add_space(10.0);
        if story.chapters.is_empty() {
            widgets::paragraph(
                ui,
                &format!("No missions in {game} yet. Missions show here from story/<chapter>/mains/<mission>/ and sides/ folders, and quest, dialogue and sequence files are .mquest, .mdlg and .mseq (narrative-cinematics)."),
                p.text3,
            );
        } else {
            egui::ScrollArea::horizontal()
                .id_salt("story-matrix")
                .auto_shrink([false, true])
                .show(ui, |ui| grid(ui, studio, story, &p));
        }
        if !story.others.is_empty() {
            ui.add_space(10.0);
            widgets::section(ui, "OTHER STORY FOLDERS");
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for folder in &story.others {
                    let label = format!("{} {}", folder.name, content::thousands(folder.files));
                    if widgets::chip(ui, &label, false)
                        .on_hover_text(format!("Open {} in Content", folder.path))
                        .clicked()
                    {
                        *open = Some(Open::Folder(folder.path.clone()));
                    }
                }
            });
        }
    });
}

fn grid(ui: &mut Ui, studio: &mut Studio, story: &Story, p: &theme::Palette) {
    let mains = story
        .chapters
        .iter()
        .map(|c| c.mains.len())
        .max()
        .unwrap_or(0);
    let sides = story
        .chapters
        .iter()
        .map(|c| c.sides.len())
        .max()
        .unwrap_or(0);
    let label_w = 72.0;
    let column =
        ((ui.available_width() - label_w) / story.chapters.len() as f32).clamp(84.0, 150.0);
    let cell_h = 26.0;
    ui.spacing_mut().item_spacing.y = 2.0;
    let font = theme::body(size::SMALL);
    // Chapter names across the top.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(label_w);
        for chapter in &story.chapters {
            let (rect, response) = ui.allocate_exact_size(vec2(column, 24.0), Sense::hover());
            let galley = content::middle_truncated(
                ui.painter(),
                &chapter.name,
                theme::strong(size::SMALL),
                p.text2,
                column - 8.0,
            );
            ui.painter().galley(
                pos2(rect.left() + 4.0, rect.center().y - galley.size().y / 2.0),
                galley,
                p.text2,
            );
            response.on_hover_text(&chapter.path);
        }
    });
    let mut pick = None;
    for (group, count) in [("Main", mains), ("Side", sides)] {
        for row in 0..count {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (rect, _) = ui.allocate_exact_size(vec2(label_w, cell_h), Sense::hover());
                ui.painter().text(
                    rect.left_center(),
                    Align2::LEFT_CENTER,
                    format!("{group} {}", row + 1),
                    font.clone(),
                    p.text3,
                );
                for chapter in &story.chapters {
                    let missions = if group == "Main" {
                        &chapter.mains
                    } else {
                        &chapter.sides
                    };
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(column, cell_h), Sense::click());
                    let cell = rect.shrink2(vec2(3.0, 2.0));
                    let Some(mission) = missions.values().nth(row) else {
                        ui.painter().text(
                            cell.center(),
                            Align2::CENTER_CENTER,
                            "·",
                            font.clone(),
                            p.text3,
                        );
                        continue;
                    };
                    let selected = studio.story.mission.as_deref() == Some(mission.path.as_str());
                    let fill = if selected {
                        p.accent_soft
                    } else if response.hovered() {
                        p.hover
                    } else {
                        p.raised
                    };
                    ui.painter().rect_filled(cell, radius::CONTROL - 2, fill);
                    if selected {
                        ui.painter().rect_stroke(
                            cell,
                            radius::CONTROL - 2,
                            Stroke::new(1.0, p.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                    ui.painter().text(
                        cell.center(),
                        Align2::CENTER_CENTER,
                        format!("{} files", mission.files.len()),
                        theme::body(size::TINY),
                        if selected { p.text } else { p.text2 },
                    );
                    if response
                        .on_hover_text(format!("{}\n{}", mission.name, mission.path))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        pick = Some(mission.path.clone());
                    }
                }
            });
        }
        if group == "Main" && sides > 0 {
            ui.add_space(6.0);
        }
    }
    if let Some(path) = pick {
        studio.story.mission = Some(path);
    }
}

/// A section's icon, title, phase and needs, with "File a task".
fn heading(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    body: &str,
    plan: &Planned<'_>,
    file: &mut Option<(String, String)>,
) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
        ui.painter().rect_filled(tile, 8, p.raised);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(tile.center(), Vec2::splat(16.0)),
            icon,
            p.text2,
        );
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.horizontal(|ui| {
                widgets::strong(ui, title, size::BODY);
                widgets::pill(ui, &format!("Full view in {}", plan.phase), p.text3);
            });
            widgets::text(ui, &format!("Needs {}", plan.needs), size::SMALL, p.text3);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::button(ui, Tone::Ghost, Some(Icon::Plus), "File a task")
                .on_hover_text("File a task to build this, for an agent to pick up")
                .clicked()
            {
                *file = Some(plan.task());
            }
        });
    });
    ui.add_space(6.0);
    widgets::paragraph(ui, body, p.text2);
}

/// What each tab of the mission view will hold.
fn tab_plan(tab: Tab) -> Planned<'static> {
    match tab {
        Tab::Quest => Planned {
            icon: Icon::Branch,
            title: "Quest graph",
            body: "The mission's objectives, predicates and effects as a graph to edit, diff and merge, cooked and checked for cycles and unreachable checkpoints.",
            phase: "P5",
            needs: "the quest adapter in graph-tools v2 and narrative-cinematics v2",
            controls: &["Open graph", "Diff with main"],
        },
        Tab::Dialogue => Planned {
            icon: Icon::People,
            title: "Dialogue lines",
            body: "Every line with its speaker, text, state (draft or signed) and voice-over, signed off by a named person.",
            phase: "P5",
            needs: "the dialogue adapter in graph-tools v2 and narrative-cinematics v2",
            controls: &["Sign line", "Play VO"],
        },
        Tab::Sequence => Planned {
            icon: Icon::Play,
            title: "Sequence",
            body: "Cameras, cuts and checkpoints on a timeline, previewed in the view.",
            phase: "P5",
            needs: "the sequencer in narrative-cinematics v2",
            controls: &["Preview", "Scrub"],
        },
        Tab::Runs => Planned {
            icon: Icon::Chart,
            title: "Runs",
            body: "The mission-runner playing this mission each night: pass or fail over the last 10 nights, with the failure and its replay.",
            phase: "P5",
            needs: "the mission-runner in verification",
            controls: &["Run tonight"],
        },
    }
}

/// The picked mission's files, and tabs for what the mission view will show.
fn mission_view(
    ui: &mut Ui,
    studio: &mut Studio,
    story: &Story,
    open: &mut Option<Open>,
    file: &mut Option<(String, String)>,
) {
    let p = theme::palette(ui.ctx());
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        let picked = studio
            .story
            .mission
            .as_deref()
            .and_then(|path| story.mission(path));
        ui.horizontal(|ui| {
            match picked {
                Some((chapter, mission)) => {
                    widgets::strong(ui, &mission.name, size::HEADING);
                    widgets::text(
                        ui,
                        &format!("in {}", chapter.name),
                        size::SMALL + 0.5,
                        p.text3,
                    );
                }
                None => {
                    widgets::strong(ui, "Mission", size::HEADING);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some((_, mission)) = picked {
                    if widgets::button(ui, Tone::Secondary, Some(Icon::Content), "Open folder")
                        .clicked()
                    {
                        *open = Some(Open::Folder(mission.path.clone()));
                    }
                }
            });
        });
        ui.add_space(8.0);
        match picked {
            Some((_, mission)) => mission_files(ui, studio, mission, open),
            None => {
                widgets::paragraph(
                    ui,
                    "Pick a mission in the matrix to see its files.",
                    p.text3,
                );
            }
        }
        ui.add_space(12.0);
        let mut tab = studio.story.tab;
        widgets::segmented(
            ui,
            &mut tab,
            &[
                (Tab::Quest, "Quest graph"),
                (Tab::Dialogue, "Dialogue lines"),
                (Tab::Sequence, "Sequence"),
                (Tab::Runs, "Runs, last 10 nights"),
            ],
        );
        studio.story.tab = tab;
        ui.add_space(10.0);
        let plan = tab_plan(tab);
        heading(ui, plan.icon, plan.title, plan.body, &plan, file);
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let reason = format!("Arrives in {} with {}.", plan.phase, plan.needs);
            for control in plan.controls {
                shell::soon(ui, Tone::Secondary, None, control, &reason);
            }
        });
    });
}

fn mission_files(ui: &mut Ui, studio: &Studio, mission: &Mission, open: &mut Option<Open>) {
    let p = theme::palette(ui.ctx());
    let assets = &studio.project.assets;
    let mut voice = 0;
    ui.spacing_mut().item_spacing.y = 2.0;
    for index in &mission.files {
        let asset = &assets[*index];
        if asset.kind == AssetKind::Audio {
            voice += 1;
            continue;
        }
        let (rect, response) = widgets::row(ui, 28.0, false);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), Vec2::splat(14.0)),
            Shelf::of_asset(asset).icon(),
            p.text2,
        );
        let relative = asset
            .path
            .strip_prefix(&mission.path)
            .map_or(asset.path.as_str(), |rest| rest.trim_start_matches('/'));
        let galley = content::middle_truncated(
            ui.painter(),
            relative,
            theme::body(size::SMALL + 0.5),
            p.text,
            rect.width() - 140.0,
        );
        ui.painter().galley(
            pos2(rect.left() + 30.0, rect.center().y - galley.size().y / 2.0),
            galley,
            p.text,
        );
        let kind = asset.format().map_or("file", AssetFormat::label);
        ui.painter().text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            kind,
            theme::body(size::TINY),
            p.text3,
        );
        if response
            .on_hover_text(format!("Open {} in Content", asset.path))
            .clicked()
        {
            *open = Some(Open::Asset(asset.path.clone()));
        }
    }
    if voice > 0 {
        ui.add_space(4.0);
        widgets::text(
            ui,
            &format!(
                "{voice} voice lines (WAV). Open the folder to hear their waveforms in Content."
            ),
            size::SMALL,
            p.text3,
        );
    }
}

/// The cast from `characters/cast/`, and the relations that will link them.
fn cast(
    ui: &mut Ui,
    story: &Story,
    game: &str,
    open: &mut Option<Open>,
    file: &mut Option<(String, String)>,
) {
    let p = theme::palette(ui.ctx());
    let plan = Planned {
        icon: Icon::People,
        title: "Cast and relations",
        body: "Characters, places, missions and voices with their first-degree links: who appears where, which voice says which lines, and a voice signed off by a named person. A view of the asset database's soft references, not a second source of truth.",
        phase: "P5",
        needs: NEEDS,
        controls: &["Show links", "Sign voice"],
    };
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        heading(ui, plan.icon, plan.title, plan.body, &plan, file);
        ui.add_space(10.0);
        if story.cast.is_empty() {
            widgets::paragraph(
                ui,
                &format!("No cast in {game} yet. Characters show here from characters/cast/<name>/ folders."),
                p.text3,
            );
        } else {
            widgets::section(ui, &format!("CAST  {}", story.cast.len()));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for member in &story.cast {
                    let label = format!("{} {}", member.name, member.files);
                    if widgets::chip(ui, &label, false)
                        .on_hover_text(format!("Open {} in Content", member.path))
                        .clicked()
                    {
                        *open = Some(Open::Folder(member.path.clone()));
                    }
                }
            });
        }
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let reason = format!("Arrives in {} with {}.", plan.phase, plan.needs);
            for control in plan.controls {
                shell::soon(ui, Tone::Secondary, None, control, &reason);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missions_cast_and_others_come_from_folders() {
        let paths = [
            "g/content/story/01-founding/mains/main-01/quest.ron",
            "g/content/story/01-founding/mains/main-01/vo/line-1.wav",
            "g/content/story/01-founding/mains/main-02/dialogue.mdlg",
            "g/content/story/01-founding/sides/side-01/quest.ron",
            "g/content/story/02-arrival/mains/main-01/quest.ron",
            "g/content/story/street-events/lost-dog/event.ron",
            "g/content/characters/cast/clem/face.png",
            "g/content/characters/cast/clem/body.gltf",
            "g/content/characters/ambient/a.png",
            "g/quests/loose.mquest",
            "g/art/sky.png",
        ];
        let story = Story::read(
            paths
                .iter()
                .enumerate()
                .map(|(i, path)| (i, *path, path.ends_with(".wav"))),
        );
        let names: Vec<&str> = story.chapters.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["01-founding", "02-arrival"]);
        let founding = &story.chapters[0];
        assert_eq!(founding.mains.len(), 2);
        assert_eq!(founding.sides.len(), 1);
        let main = &founding.mains["main-01"];
        assert_eq!(main.files, [0, 1]);
        assert_eq!(main.voice, 1);
        assert_eq!(main.path, "g/content/story/01-founding/mains/main-01");
        assert_eq!(story.missions(), 4);
        assert_eq!(story.voice, 1);
        assert_eq!(story.files, 7, "six in story/ and the loose quest");
        assert_eq!(story.others.len(), 1);
        assert_eq!(story.others[0].name, "street-events");
        assert_eq!(story.cast.len(), 1);
        assert_eq!(
            (story.cast[0].name.as_str(), story.cast[0].files),
            ("clem", 2)
        );
        assert!(story
            .mission("g/content/story/02-arrival/mains/main-01")
            .is_some());
    }
}
