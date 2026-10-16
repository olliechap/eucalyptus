//! Builds: a package for each platform packaging-deployment names, and its certification
//! checklist read from `cert/<platform>.ron`.
//!
//! Nothing packages yet: the build system's packaging step arrives in P1 M5. The checklists
//! are real files when a project has them, read from `cert/`, `engine/cert/` and each game's
//! `cert/` folder.

use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use egui::{pos2, vec2, Align, Frame, Layout, Margin, Sense, Ui};

use crate::icons::Icon;
use crate::shell::{self, Planned};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

const PACKAGING_SPEC: &str = "docs/game-engine/modules/build-ops/packaging-deployment.md";

#[derive(Default)]
pub struct State {
    checklists: Option<Vec<Checklist>>,
    pending: Option<Receiver<Vec<Checklist>>>,
    scanned: Option<Instant>,
}

/// A platform row: what packaging-deployment's `PlatformTarget` names, when it arrives, and
/// which checklist file names belong to it.
struct Platform {
    name: &'static str,
    targets: &'static str,
    phase: &'static str,
    /// Why Package is greyed out.
    waits: &'static str,
    /// Checklist file stems for this row: the stem itself, or the stem followed by `-`.
    keys: &'static [&'static str],
}

const PLATFORMS: [Platform; 5] = [
    Platform {
        name: "Desktop",
        targets: "Windows, Linux and macOS · signed desktop archive",
        phase: "P1 M5",
        waits: "Needs the build system's packaging step (P1 M5).",
        keys: &["desktop", "pc", "windows", "linux", "macos"],
    },
    Platform {
        name: "PC stores",
        targets: "Steam and Epic · store manifest and install-time shader payload",
        phase: "P2",
        waits: "Needs packaging-deployment v1's PC store manifest (P2).",
        keys: &["steam", "epic", "pc-store"],
    },
    Platform {
        name: "Dedicated server",
        targets: "Server image from the server-ship profile, editor and tools off",
        phase: "P3",
        waits: "Needs packaging-deployment's server image descriptor (P3).",
        keys: &["dedicated-server", "server"],
    },
    Platform {
        name: "Consoles",
        targets: "Station, Box and Hybrid · console export with AOT mods",
        phase: "P5",
        waits: "Needs packaging-deployment's console export and checklist reports (P5).",
        keys: &["console", "station", "box", "hybrid"],
    },
    Platform {
        name: "Cloud streaming host",
        targets: "Client-ship image with a capture sink",
        phase: "P7",
        waits: "Needs packaging-deployment v3's streaming-host target (P7).",
        keys: &["cloud-streaming-host", "streaming-host", "streaming"],
    },
];

/// One `cert/<platform>.ron` file.
#[derive(Clone, Debug, PartialEq)]
pub struct Checklist {
    pub path: String,
    pub stem: String,
    /// The game folder, or empty for the project's own `cert/`.
    pub game: String,
    pub items: Vec<CertItem>,
    pub error: Option<String>,
}

/// A checklist row: `{id, trc_clause, platform, kind: Auto|Manual, gate_id, owner}`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CertItem {
    pub id: String,
    pub clause: String,
    pub auto: bool,
    pub gate: Option<String>,
    pub owner: String,
}

impl CertItem {
    /// What is wrong with the row by the spec's rules: an automatic row names a gate, every
    /// row has an owner.
    pub fn problems(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.auto && self.gate.is_none() {
            out.push("automatic but names no gate");
        }
        if self.owner.trim().is_empty() || self.owner == "placeholder" {
            out.push("no owner named");
        }
        out
    }
}

/// Reads a checklist. `kind` is a bare name (`Manual`), which RON reads as a unit, so it is
/// found in the item's own text.
pub fn parse_checklist(text: &str) -> Result<Vec<CertItem>, String> {
    let value: ron::Value = ron::from_str(text).map_err(|err| err.to_string())?;
    let ron::Value::Seq(rows) = value else {
        return Err("a checklist is a list of items".into());
    };
    // The text of each item, in order, to find its bare `kind`.
    let kinds: Vec<bool> = text
        .split("kind")
        .skip(1)
        .map(|rest| {
            rest.trim_start()
                .trim_start_matches(':')
                .trim_start()
                .trim_start_matches('"')
                .starts_with("Auto")
        })
        .collect();
    Ok(rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let get = |name: &str| match row {
                ron::Value::Map(map) => map.iter().find_map(|(key, value)| match key {
                    ron::Value::String(key) if key == name => Some(value.clone()),
                    _ => None,
                }),
                _ => None,
            };
            let text = |name: &str| match get(name) {
                Some(ron::Value::String(text)) => text,
                Some(ron::Value::Option(Some(inner))) => match *inner {
                    ron::Value::String(text) => text,
                    _ => String::new(),
                },
                _ => String::new(),
            };
            let gate = text("gate_id");
            CertItem {
                id: text("id"),
                clause: text("trc_clause"),
                auto: kinds.get(index).copied().unwrap_or(false),
                gate: (!gate.is_empty()).then_some(gate),
                owner: text("owner"),
            }
        })
        .collect())
}

/// Every checklist under `cert/`, `engine/cert/` and each game's `cert/`.
pub fn checklists(root: &Path, games: &[String]) -> Vec<Checklist> {
    let mut dirs = vec![
        (String::new(), root.join("cert")),
        (String::new(), root.join("engine/cert")),
    ];
    dirs.extend(games.iter().map(|game| {
        (
            game.clone(),
            root.join("engine/games").join(game).join("cert"),
        )
    }));
    let mut out = Vec::new();
    for (game, dir) in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("ron"))
            .collect();
        files.sort();
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let (items, error) = match parse_checklist(&text) {
                Ok(items) => (items, None),
                Err(error) => (Vec::new(), Some(error)),
            };
            out.push(Checklist {
                path: path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/"),
                stem: path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                game: game.clone(),
                items,
                error,
            });
        }
    }
    out
}

/// The platform row a checklist file belongs to: the row with the longest key that is the
/// file's stem or starts it before a `-`, so `pc-store` goes to PC stores, not Desktop.
fn platform_of(stem: &str) -> Option<usize> {
    PLATFORMS
        .iter()
        .enumerate()
        .flat_map(|(index, platform)| platform.keys.iter().map(move |key| (index, *key)))
        .filter(|(_, key)| stem == *key || stem.starts_with(&format!("{key}-")))
        .max_by_key(|(_, key)| key.len())
        .map(|(index, _)| index)
}

fn refresh(studio: &mut Studio) {
    let state = &mut studio.builds;
    if let Some(receiver) = &state.pending {
        if let Ok(found) = receiver.try_recv() {
            state.checklists = Some(found);
            state.pending = None;
        }
        return;
    }
    if state
        .scanned
        .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
    {
        return;
    }
    state.scanned = Some(Instant::now());
    let root = studio.project.root.clone();
    let games = studio.project.games.clone();
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let _ = send.send(checklists(&root, &games));
    });
    state.pending = Some(receive);
}

/// Parts of the page that wait on later phases.
const LATER: [Planned<'static>; 2] = [
    Planned {
        icon: Icon::Layers,
        title: "DLC and live packages",
        body: "Extra packages that mount above the base game by entitlement, and live patches at a cell boundary.",
        phase: "P6",
        needs: "packaging-deployment v2 DLC mounts",
        controls: &["New DLC package", "Plan a patch"],
    },
    Planned {
        icon: Icon::Send,
        title: "Store submission",
        body: "Upload a certified package to a store, with its release notes and the checklist report that unblocks it.",
        phase: "P2",
        needs: "packaging-deployment's store adapters",
        controls: &["Submit to a store"],
    },
];

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    refresh(studio);
    let p = studio.palette;
    shell::header(
        ui,
        "Builds",
        "A package for each platform, and the certification checklist that must pass before it ships.",
        |_| {},
    );
    let found = studio.builds.checklists.clone().unwrap_or_default();
    let mut file = None;
    let mut open = None;
    egui::ScrollArea::vertical()
        .id_salt("builds-page")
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
                    ui.horizontal(|ui| {
                        widgets::section(ui, "PLATFORMS");
                        widgets::text(
                            ui,
                            &format!(
                                "from packaging-deployment's PlatformTarget · {PACKAGING_SPEC}"
                            ),
                            size::TINY,
                            p.text3,
                        );
                    });
                    ui.add_space(6.0);
                    for (index, platform) in PLATFORMS.iter().enumerate() {
                        let mine: Vec<&Checklist> = found
                            .iter()
                            .filter(|list| platform_of(&list.stem) == Some(index))
                            .collect();
                        if let Some(path) = platform_card(ui, studio, platform, &mine) {
                            open = Some(path);
                        }
                        ui.add_space(12.0);
                    }
                    let others: Vec<&Checklist> = found
                        .iter()
                        .filter(|list| platform_of(&list.stem).is_none())
                        .collect();
                    if !others.is_empty() {
                        widgets::card(ui, |ui| {
                            ui.set_width(ui.available_width());
                            widgets::strong(ui, "Other checklists", size::HEADING);
                            widgets::text(
                                ui,
                                "Checklist files whose names match no platform above.",
                                size::SMALL,
                                p.text3,
                            );
                            ui.add_space(6.0);
                            for list in others {
                                if let Some(path) = checklist(ui, list) {
                                    open = Some(path);
                                }
                            }
                        });
                        ui.add_space(12.0);
                    }
                    ui.add_space(16.0);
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
        if studio.project.assets.iter().any(|asset| asset.path == path) {
            studio.run(Command::OpenAsset(path));
        } else {
            studio.run(Command::Copy(path, "the path"));
        }
    }
    if let Some(part) = file {
        let (title, intent) = part.task();
        shell::file_task(studio, &title, &intent);
    }
}

/// One platform: what it targets, its last package, Package, and its checklists. Returns a
/// checklist file to open.
fn platform_card(
    ui: &mut Ui,
    studio: &Studio,
    platform: &Platform,
    lists: &[&Checklist],
) -> Option<String> {
    let p = studio.palette;
    let mut open = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (tile, _) = ui.allocate_exact_size(egui::Vec2::splat(30.0), Sense::hover());
            ui.painter().rect_filled(tile, 8, p.raised);
            crate::icons::paint(
                ui.painter(),
                egui::Rect::from_center_size(tile.center(), egui::Vec2::splat(17.0)),
                Icon::Build,
                p.text2,
            );
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    widgets::strong(ui, platform.name, size::BODY);
                    widgets::pill(ui, &format!("Coming in {}", platform.phase), p.text3);
                });
                widgets::text(ui, platform.targets, size::SMALL, p.text3);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                shell::soon(
                    ui,
                    Tone::Secondary,
                    Some(Icon::Build),
                    "Package",
                    platform.waits,
                );
            });
        });
        ui.add_space(8.0);
        widgets::fact(
            ui,
            "Last package",
            "None yet: nothing packages before the build system's packaging step.",
        );
        ui.add_space(4.0);
        if lists.is_empty() {
            widgets::fact(
                ui,
                "Certification",
                &format!(
                    "No checklist yet. It is a cert/<platform>.ron file of clause IDs and gates, needed from {}.",
                    platform.phase
                ),
            );
        } else {
            widgets::section(ui, "CERTIFICATION");
            ui.add_space(2.0);
            for list in lists {
                if let Some(path) = checklist(ui, list) {
                    open = Some(path);
                }
            }
        }
    });
    open
}

/// A checklist file and its rows. Returns the file when its name is clicked.
fn checklist(ui: &mut Ui, list: &Checklist) -> Option<String> {
    let p = theme::palette(ui.ctx());
    let mut open = None;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
    }
    let owner = if list.game.is_empty() {
        String::new()
    } else {
        format!(" · {}", list.game)
    };
    let manual = list.items.iter().filter(|item| !item.auto).count();
    let summary = match &list.error {
        Some(error) => format!("does not read: {error}"),
        None => format!(
            "{} {} · {} automatic · {manual} manual · no report yet",
            list.items.len(),
            if list.items.len() == 1 {
                "item"
            } else {
                "items"
            },
            list.items.len() - manual
        ),
    };
    widgets::paint_truncated_centered(
        ui.painter(),
        pos2(rect.left() + 6.0, rect.center().y),
        &format!("{}{owner} · {summary}", list.path),
        theme::body(size::SMALL + 0.5),
        if list.error.is_some() {
            p.danger
        } else {
            p.text2
        },
        rect.width() - 12.0,
    );
    if response
        .on_hover_text("A release is blocked while any row is failing or waiting for a manual sign-off. Click to open the file.")
        .clicked()
    {
        open = Some(list.path.clone());
    }
    for item in &list.items {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
            let problems = item.problems();
            ui.painter().circle_filled(
                dot.center(),
                3.0,
                if problems.is_empty() {
                    p.text3
                } else {
                    p.review
                },
            );
            widgets::cell(ui, &item.id, 200.0, theme::mono(size::SMALL), p.text);
            let kind = if item.auto {
                format!(
                    "Automatic · gate {}",
                    item.gate.as_deref().unwrap_or("none")
                )
            } else {
                "Manual sign-off · not recorded".to_string()
            };
            widgets::cell(ui, &kind, 230.0, theme::body(size::SMALL), p.text2);
            let mut rest = Vec::new();
            if !item.clause.is_empty() {
                rest.push(format!("clause {}", item.clause));
            }
            if !item.owner.is_empty() && item.owner != "placeholder" {
                rest.push(format!("owner {}", item.owner));
            }
            rest.extend(problems.iter().map(|problem| problem.to_string()));
            widgets::text(
                ui,
                &rest.join(" · "),
                size::SMALL,
                if problems.is_empty() {
                    p.text3
                } else {
                    p.review
                },
            );
        });
    }
    ui.add_space(4.0);
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checklists_read_both_seeded_shapes() {
        let items = parse_checklist(
            "[ (id: \"pc-high-001\", trc_clause: \"\", platform: \"pc-high\", kind: Manual, gate_id: None, owner: \"\"), (id: \"pc-high-002\", trc_clause: \"R-12\", kind: Auto, gate_id: Some(\"perf.first_launch\"), owner: \"Ollie\") ]",
        )
        .unwrap();
        assert_eq!(items.len(), 2);
        assert!(!items[0].auto);
        assert_eq!(items[0].problems(), ["no owner named"]);
        assert!(items[1].auto);
        assert_eq!(items[1].gate.as_deref(), Some("perf.first_launch"));
        assert!(items[1].problems().is_empty());
        let short = parse_checklist("[(id: \"pc-001\", kind: Auto, owner: \"Sam\")]").unwrap();
        assert_eq!(short[0].problems(), ["automatic but names no gate"]);
        assert!(parse_checklist("(id: \"x\")").is_err());
    }

    #[test]
    fn checklist_files_find_their_platform() {
        assert_eq!(platform_of("pc"), Some(0));
        assert_eq!(platform_of("pc-high"), Some(0));
        assert_eq!(platform_of("pc-store"), Some(1));
        assert_eq!(platform_of("dedicated-server"), Some(2));
        assert_eq!(platform_of("console-baseline"), Some(3));
        assert_eq!(platform_of("hybrid"), Some(3));
        assert_eq!(platform_of("cloud-streaming-host"), Some(4));
        assert_eq!(platform_of("boxing"), None);
    }
}
