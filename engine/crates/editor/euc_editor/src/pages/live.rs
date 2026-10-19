//! Live: what runs in each environment and region, the Monday turnover, remote config, review
//! cases and dashboards. Almost all of it arrives in P6 with telemetry-liveops v2,
//! online-services v2 and anti-cheat v2, so the page draws its final shape with disabled
//! controls, and lists the live files a project already keeps: weekly sets, remote config
//! generations and regions.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use egui::{pos2, vec2, Align, Align2, Frame, Layout, Margin, Sense, Stroke, StrokeKind, Ui};

use crate::icons::Icon;
use crate::shell::{self, Planned};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

/// The environments the live-ops plan stages a change through.
const ENVIRONMENTS: [&str; 3] = ["dev", "test", "live"];

const HUMAN_ONLY: &str = "Human only.";

#[derive(Default)]
pub struct State {
    files: Option<LiveFiles>,
    pending: Option<Receiver<LiveFiles>>,
    scanned: Option<Instant>,
}

/// Live files a project already keeps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveFiles {
    /// Folders of weekly sets: the parent folder, its week folders in order, and files in all.
    pub weeks: Vec<(String, Vec<String>, usize)>,
    /// Remote config documents: the folder and the generation numbers found, in order.
    pub configs: Vec<(String, Vec<u64>)>,
    /// Region files: the name and the path.
    pub regions: Vec<(String, String)>,
}

/// `week-01`, `week_13` and `week3` are week folders.
pub fn is_week(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("week") else {
        return false;
    };
    let rest = rest.trim_start_matches(['-', '_']);
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

/// `generation_0042.ron` gives 42.
pub fn generation(name: &str) -> Option<u64> {
    name.strip_suffix(".ron")?
        .strip_prefix("generation")?
        .trim_start_matches(['-', '_'])
        .parse()
        .ok()
}

/// Walks each game (and `engine/services/`) for week folders, config generations and regions.
pub fn scan(root: &Path, games: &[String]) -> LiveFiles {
    let mut files = LiveFiles::default();
    let relative = |path: &Path| {
        path.strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    };
    let mut dirs: Vec<PathBuf> = games
        .iter()
        .map(|game| root.join("engine/games").join(game))
        .collect();
    dirs.push(root.join("engine/services"));
    for dir in dirs {
        walk(&dir, 0, &relative, &mut files);
    }
    files.weeks.sort();
    files.configs.sort();
    files.regions.sort();
    files
}

fn walk(dir: &Path, depth: usize, relative: &dyn Fn(&Path) -> String, files: &mut LiveFiles) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut weeks = Vec::new();
    let mut week_files = 0;
    let mut generations = Vec::new();
    let in_regions = dir.file_name().is_some_and(|name| name == "regions");
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if is_week(&name) {
                week_files += std::fs::read_dir(&path).map_or(0, |inside| inside.count());
                weeks.push(name);
            } else if !matches!(name.as_str(), "target" | "src" | "cells" | "missions") {
                walk(&path, depth + 1, relative, files);
            }
        } else if let Some(number) = generation(&name) {
            generations.push(number);
        } else if in_regions && name.ends_with(".ron") {
            files
                .regions
                .push((name.trim_end_matches(".ron").to_string(), relative(&path)));
        }
    }
    if !weeks.is_empty() {
        weeks.sort();
        files.weeks.push((relative(dir), weeks, week_files));
    }
    if !generations.is_empty() {
        generations.sort_unstable();
        files.configs.push((relative(dir), generations));
    }
}

fn refresh(studio: &mut Studio) {
    let state = &mut studio.live;
    if let Some(receiver) = &state.pending {
        if let Ok(found) = receiver.try_recv() {
            state.files = Some(found);
            state.pending = None;
        }
        return;
    }
    if state
        .scanned
        .is_some_and(|at| at.elapsed() < Duration::from_secs(15))
    {
        return;
    }
    state.scanned = Some(Instant::now());
    let root = studio.project.root.clone();
    let games = studio.project.games.clone();
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let _ = send.send(scan(&root, &games));
    });
    state.pending = Some(receive);
}

/// Parts of the page that are planned cards.
const LATER: [Planned<'static>; 2] = [
    Planned {
        icon: Icon::Flag,
        title: "Review cases",
        body: "Anti-cheat's ReviewCase queue: each case with its player, match, score and rule hits, and the replay span to watch before a person records Dismiss, Watch, Restrict or a ban request.",
        phase: "P6",
        needs: "anti-cheat v2 review cases and replication's ReplayLog",
        controls: &["Open replay", "Dismiss", "Watch", "Restrict", "Request a ban"],
    },
    Planned {
        icon: Icon::Chart,
        title: "Dashboards and alerts",
        body: "Links out to the dashboards and the on-call alerts for tick time, crash-free sessions and queue time. They run beside the service, not in the studio, and no setting declares their address yet.",
        phase: "P6",
        needs: "telemetry-liveops' dashboard pack and a dashboard address setting",
        controls: &["Open dashboards", "Open alerts"],
    },
];

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    refresh(studio);
    shell::header(
        ui,
        "Live",
        "What runs in each environment and region, and the Monday turnover. Arrives in P6.",
        |ui| {
            shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Stop),
                "Drain region",
                &format!("{HUMAN_ONLY} Stops new sessions in a region. Needs online-services' drain_region, which arrives in P6."),
            );
            shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Refresh),
                "Roll back",
                &format!("{HUMAN_ONLY} Puts the last good build, set and config back live. Needs telemetry-liveops v2 and packaging-deployment's live patches, in P6."),
            );
        },
    );
    let files = studio.live.files.clone().unwrap_or_default();
    let mut file = None;
    let mut open = None;
    egui::ScrollArea::vertical()
        .id_salt("live-page")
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
                    environments(ui, studio, &files);
                    ui.add_space(24.0);
                    turnover(ui, studio);
                    ui.add_space(24.0);
                    if let Some(path) = in_the_repo(ui, studio, &files) {
                        open = Some(path);
                    }
                    ui.add_space(24.0);
                    remote_config(ui, studio, &files);
                    ui.add_space(24.0);
                    widgets::section(ui, "STILL TO COME");
                    ui.add_space(6.0);
                    ui.spacing_mut().item_spacing.y = 12.0;
                    for part in LATER {
                        if shell::planned(ui, &part) {
                            file = Some(part);
                        }
                    }
                });
        });
    if let Some(path) = open {
        studio.run(Command::Copy(path, "the path"));
    }
    if let Some(part) = file {
        let (title, intent) = part.task();
        shell::file_task(studio, &title, &intent);
    }
}

/// Environments by region, each cell with its build, weekly set and config generation.
fn environments(ui: &mut Ui, studio: &Studio, files: &LiveFiles) {
    let p = studio.palette;
    let regions: Vec<String> = if files.regions.is_empty() {
        vec!["Every region".to_string()]
    } else {
        files.regions.iter().map(|(name, _)| name.clone()).collect()
    };
    ui.horizontal(|ui| {
        widgets::section(ui, "ENVIRONMENTS");
        widgets::text(
            ui,
            if files.regions.is_empty() {
                "no region files yet; online-services v1 brings two regions"
            } else {
                "regions from engine/services/*/regions"
            },
            size::TINY,
            p.text3,
        );
    });
    ui.add_space(6.0);
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        let label_w = 90.0;
        let cell_w = ((ui.available_width() - label_w) / regions.len() as f32).max(160.0);
        // Cells are sized to fill the card exactly, so no spacing between them.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(label_w);
            for region in &regions {
                widgets::cell(ui, region, cell_w, theme::strong(size::SMALL), p.text2);
            }
        });
        ui.add_space(4.0);
        for env in ENVIRONMENTS {
            widgets::divider(ui);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.set_min_height(72.0);
                widgets::cell(ui, env, label_w, theme::strong(size::BODY), p.text);
                for region in &regions {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(cell_w - 8.0, 64.0), Sense::hover());
                    ui.add_space(8.0);
                    ui.painter().rect(
                        rect,
                        radius::CONTROL,
                        p.raised,
                        Stroke::new(1.0, p.border),
                        StrokeKind::Inside,
                    );
                    for (line, (key, value)) in
                        [("Build", "—"), ("Weekly set", "—"), ("Config", "—")]
                            .iter()
                            .enumerate()
                    {
                        let y = rect.top() + 14.0 + line as f32 * 18.0;
                        ui.painter().text(
                            pos2(rect.left() + 10.0, y),
                            Align2::LEFT_CENTER,
                            key,
                            theme::body(size::TINY),
                            p.text3,
                        );
                        ui.painter().text(
                            pos2(rect.left() + 86.0, y),
                            Align2::LEFT_CENTER,
                            value,
                            theme::body(size::SMALL),
                            p.text3,
                        );
                    }
                    response.on_hover_text(format!(
                        "What runs in {env} for {region}: the build, the weekly set and the remote config generation. Read from online-services and telemetry-liveops in P6; nothing reports it yet."
                    ));
                    ui.add_space(8.0);
                }
            });
        }
    });
}

/// The Monday turnover: staged, approved by a named person, live, and rolled back.
fn turnover(ui: &mut Ui, studio: &Studio) {
    let p = studio.palette;
    widgets::section(ui, "MONDAY TURNOVER");
    ui.add_space(6.0);
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            widgets::strong(ui, "Next turnover", size::BODY);
            widgets::pill(ui, "Coming in P6", p.text3);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                shell::soon(
                    ui,
                    Tone::Secondary,
                    Some(Icon::Check),
                    "Approve",
                    &format!("{HUMAN_ONLY} A named person approves every live change. Needs agent-orchestration's live approval gate and telemetry-liveops v2, in P6."),
                );
            });
        });
        widgets::text(
            ui,
            "Every live change is approved by a named person, staged, and rolled back on a metric regression (phase 6 plan).",
            size::SMALL,
            p.text3,
        );
        ui.add_space(12.0);
        let steps = ["Staged", "Approved by —", "Live", "Rolled back"];
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
        let step_w = width / steps.len() as f32;
        for (index, step) in steps.iter().enumerate() {
            let center = pos2(
                rect.left() + step_w * (index as f32 + 0.5),
                rect.top() + 10.0,
            );
            if index + 1 < steps.len() {
                ui.painter().hline(
                    (center.x + 10.0)..=(center.x + step_w - 10.0),
                    center.y,
                    Stroke::new(1.0, p.border_strong),
                );
            }
            ui.painter()
                .circle_stroke(center, 6.0, Stroke::new(1.5, p.text3));
            ui.painter().text(
                pos2(center.x, rect.top() + 32.0),
                Align2::CENTER_CENTER,
                step,
                theme::body(size::SMALL),
                p.text2,
            );
        }
    });
}

/// Live files the project already keeps. Returns a path to copy.
fn in_the_repo(ui: &mut Ui, studio: &Studio, files: &LiveFiles) -> Option<String> {
    let p = studio.palette;
    let mut open = None;
    widgets::section(ui, "LIVE FILES IN THE PROJECT");
    ui.add_space(6.0);
    if files.weeks.is_empty() && files.configs.is_empty() && files.regions.is_empty() {
        widgets::paragraph(
            ui,
            "No weekly sets, remote config generations or region files yet. They show here once a game keeps them: week folders, generation_<n>.ron documents, and region files under engine/services.",
            p.text3,
        );
        return None;
    }
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut rows: Vec<(Icon, String, String, String)> = Vec::new();
        for (dir, weeks, count) in &files.weeks {
            let span = match (weeks.first(), weeks.last()) {
                (Some(first), Some(last)) if first != last => format!("{first} to {last}"),
                (Some(first), _) => first.clone(),
                _ => String::new(),
            };
            rows.push((
                Icon::Layers,
                format!("{} weekly sets", weeks.len()),
                format!("{span} · {count} files · which one is live arrives in P6"),
                dir.clone(),
            ));
        }
        for (dir, generations) in &files.configs {
            let span = match (generations.first(), generations.last()) {
                (Some(first), Some(last)) if first != last => {
                    format!("generations {first} to {last}")
                }
                (Some(first), _) => format!("generation {first}"),
                _ => String::new(),
            };
            rows.push((
                Icon::Settings,
                format!("{} remote config documents", generations.len()),
                format!("{span} · not signed or published from here yet"),
                dir.clone(),
            ));
        }
        if !files.regions.is_empty() {
            let names: Vec<&str> = files
                .regions
                .iter()
                .map(|(name, _)| name.as_str())
                .collect();
            let dir = files.regions[0]
                .1
                .rsplit_once('/')
                .map_or(String::new(), |(dir, _)| dir.to_string());
            rows.push((
                Icon::Map,
                format!("{} regions", names.len()),
                names.join(", "),
                dir,
            ));
        }
        for (index, (icon, title, detail, path)) in rows.into_iter().enumerate() {
            if index > 0 {
                widgets::divider(ui);
            }
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
            }
            crate::icons::paint(
                ui.painter(),
                egui::Rect::from_center_size(
                    pos2(rect.left() + 16.0, rect.center().y),
                    egui::Vec2::splat(16.0),
                ),
                icon,
                p.text2,
            );
            ui.painter().text(
                pos2(rect.left() + 36.0, rect.center().y - 8.0),
                Align2::LEFT_CENTER,
                &title,
                theme::strong(size::SMALL + 0.5),
                p.text,
            );
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(rect.left() + 36.0, rect.center().y + 9.0),
                &format!("{path} · {detail}"),
                theme::body(size::SMALL),
                p.text3,
                rect.width() - 44.0,
            );
            if response.on_hover_text("Copy the folder path").clicked() {
                open = Some(path);
            }
        }
    });
    open
}

/// Publishing a remote config document, and the cvars it may never set.
fn remote_config(ui: &mut Ui, studio: &Studio, files: &LiveFiles) {
    let p = studio.palette;
    widgets::section(ui, "REMOTE CONFIG");
    ui.add_space(6.0);
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(30.0), Sense::hover());
            ui.painter().rect_filled(tile, 8, p.raised);
            crate::icons::paint(
                ui.painter(),
                egui::Rect::from_center_size(tile.center(), egui::Vec2::splat(17.0)),
                Icon::Lock,
                p.text2,
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    widgets::strong(ui, "Publish a config generation", size::BODY);
                    widgets::pill(ui, "Coming in P6", p.text3);
                });
                let newest = files
                    .configs
                    .iter()
                    .filter_map(|(_, generations)| generations.last())
                    .max();
                widgets::text(
                    ui,
                    &match newest {
                        Some(newest) => format!("Newest document in the project: generation {newest}. Live: not reported yet."),
                        None => "No config documents in the project yet.".to_string(),
                    },
                    size::SMALL,
                    p.text3,
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                shell::soon(
                    ui,
                    Tone::Secondary,
                    Some(Icon::Send),
                    "Publish",
                    &format!("{HUMAN_ONLY} Signs and publishes a document through telemetry.config_publish, which refuses locked cvars. Live publishing arrives in P6."),
                );
            });
        });
        ui.add_space(8.0);
        widgets::paragraph(
            ui,
            "Locked cvars: none are marked yet. The cvar registry marks hit registration, damage and economy amounts live_ops: locked, and the service rejects any document that sets them (telemetry-liveops, TEL-D5).",
            p.text2,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn week_and_generation_names_read() {
        assert!(is_week("week-01"));
        assert!(is_week("week_13"));
        assert!(!is_week("weekly"));
        assert!(!is_week("week-"));
        assert_eq!(generation("generation_0042.ron"), Some(42));
        assert_eq!(generation("generation.ron"), None);
        assert_eq!(generation("generation_0001.json"), None);
    }

    #[test]
    fn a_seeded_project_scans() {
        let dir = std::env::temp_dir().join(format!("euc_live_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let game = dir.join("engine/games/demo/liveops");
        for week in ["week_01", "week_02"] {
            std::fs::create_dir_all(game.join("weeks").join(week)).unwrap();
            std::fs::write(game.join("weeks").join(week).join("a.ron"), "()").unwrap();
        }
        std::fs::create_dir_all(game.join("remote_config")).unwrap();
        for n in [1, 2, 3] {
            std::fs::write(
                game.join(format!("remote_config/generation_{n:04}.ron")),
                "()",
            )
            .unwrap();
        }
        std::fs::create_dir_all(dir.join("engine/services/session/regions")).unwrap();
        std::fs::write(
            dir.join("engine/services/session/regions/region-a.ron"),
            "()",
        )
        .unwrap();
        let files = scan(&dir, &["demo".to_string()]);
        assert_eq!(
            files.weeks,
            [(
                "engine/games/demo/liveops/weeks".to_string(),
                vec!["week_01".to_string(), "week_02".into()],
                2
            )]
        );
        assert_eq!(files.configs[0].1, [1, 2, 3]);
        assert_eq!(files.regions[0].0, "region-a");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
