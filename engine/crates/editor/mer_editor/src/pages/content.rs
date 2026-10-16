//! Content: every asset in the project, by folder and kind, with thumbnails.

use egui::{
    pos2, vec2, Align2, Rect, Sense, Stroke, StrokeKind, TextureOptions, Ui, UiBuilder, Vec2,
};
use mer_asset_pipeline::{decode_png, decode_wav, AssetKind};

use crate::icons::{self, Icon};
use crate::project::Asset;
use crate::shell::{self, matches};
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size};
use crate::viewport::{self, load_mesh, LoadedMesh, MeshView, Thumb, Thumbnails};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    pub selected: Option<String>,
    pub filter: String,
    pub kind: Option<AssetKind>,
    pub folder: Option<String>,
    thumbs: Thumbnails,
    preview: MeshView,
    facts: Option<Facts>,
}

/// What the detail panel shows for one asset, read once per selection.
struct Facts {
    path: String,
    rows: Vec<(&'static str, String)>,
    text: Option<String>,
    image: Option<egui::TextureHandle>,
    wave: Option<Vec<f32>>,
    mesh: Option<LoadedMesh>,
}

pub fn kind_icon(kind: AssetKind) -> Icon {
    match kind {
        AssetKind::Mesh => Icon::Mesh,
        AssetKind::Image => Icon::Image,
        AssetKind::Audio => Icon::Audio,
        AssetKind::Data => Icon::Data,
    }
}

fn kind_name(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Mesh => "Meshes",
        AssetKind::Image => "Images",
        AssetKind::Audio => "Audio",
        AssetKind::Data => "Data",
    }
}

const IMPORT_LATER: &str = "Importing FBX, EXR and other formats is not built yet. Copy .gltf, .png, .wav or .ron files into the project.";
const GENERATE_LATER: &str =
    "Your agent makes assets and the studio imports them. Importing them is not built yet.";

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let total = studio.project.assets.len();
    shell::header(
        ui,
        "Content",
        &format!(
            "{total} {}: glTF meshes, PNG images, WAV audio and RON data.",
            if total == 1 { "asset" } else { "assets" }
        ),
        |ui| {
            shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Agents),
                "Generate",
                GENERATE_LATER,
            );
            shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Plus),
                "Import",
                IMPORT_LATER,
            );
            if widgets::icon_button(ui, Icon::Refresh, "Scan again").clicked() {
                studio.project.refresh_assets();
            }
            widgets::search_field(ui, &mut studio.content.filter, "Filter assets", 220.0);
        },
    );

    // Kind chips.
    ui.horizontal(|ui| {
        ui.add_space(28.0);
        let all = studio.content.kind.is_none();
        if widgets::chip(ui, &format!("All {total}"), all).clicked() {
            studio.content.kind = None;
        }
        for kind in AssetKind::ALL {
            let count = studio
                .project
                .assets
                .iter()
                .filter(|a| a.kind == kind)
                .count();
            if count == 0 {
                continue;
            }
            let on = studio.content.kind == Some(kind);
            if widgets::chip(ui, &format!("{} {count}", kind_name(kind)), on).clicked() {
                studio.content.kind = if on { None } else { Some(kind) };
            }
        }
    });
    ui.add_space(12.0);

    let body = ui.available_rect_before_wrap();
    let tree = Rect::from_min_max(body.min, pos2(body.left() + 224.0, body.bottom()));
    let grid = Rect::from_min_max(
        pos2(tree.right() + 4.0, body.top()),
        body.max - vec2(20.0, 0.0),
    );
    let mut child = ui.new_child(UiBuilder::new().max_rect(tree.shrink2(vec2(16.0, 0.0))));
    folders(&mut child, studio);
    let mut child = ui.new_child(UiBuilder::new().max_rect(grid));
    cards(&mut child, studio, &p);
    ui.allocate_rect(body, Sense::hover());
}

fn folders(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let mut list: Vec<&str> = studio.project.assets.iter().map(Asset::folder).collect();
    list.sort();
    list.dedup();
    widgets::section(ui, "FOLDERS");
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    egui::ScrollArea::vertical()
        .id_salt("folders")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut pick = None;
            let rows = std::iter::once(None).chain(list.iter().map(|folder| Some(*folder)));
            for folder in rows {
                let selected = studio.content.folder.as_deref() == folder;
                let (rect, response) = widgets::row(ui, 28.0, selected);
                let label = folder.map_or("All folders", |path| {
                    path.rsplit('/').next().unwrap_or(path)
                });
                let depth = folder.map_or(0, |path| path.matches('/').count().min(6)) as f32;
                let x = rect.left() + 10.0 + depth * 10.0;
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(pos2(x + 7.0, rect.center().y), Vec2::splat(14.0)),
                    if folder.is_none() {
                        Icon::Layers
                    } else {
                        Icon::Folder
                    },
                    if selected { p.accent } else { p.text3 },
                );
                ui.painter().text(
                    pos2(x + 22.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    theme::body(size::SMALL + 0.5),
                    if selected { p.text } else { p.text2 },
                );
                let response = match folder {
                    Some(path) => response.on_hover_text(path),
                    None => response,
                };
                if response.clicked() {
                    pick = Some(folder.map(str::to_string));
                }
            }
            if let Some(folder) = pick {
                studio.content.folder = folder;
            }
        });
}

fn cards(ui: &mut Ui, studio: &mut Studio, p: &theme::Palette) {
    let state = &studio.content;
    let assets: Vec<Asset> = studio
        .project
        .assets
        .iter()
        .filter(|asset| state.kind.is_none_or(|kind| asset.kind == kind))
        .filter(|asset| {
            state.folder.as_deref().is_none_or(|folder| {
                asset.folder() == folder || asset.folder().starts_with(&format!("{folder}/"))
            })
        })
        .filter(|asset| matches(&asset.path, &state.filter))
        .cloned()
        .collect();
    if assets.is_empty() {
        let (title, hint) = if studio.project.assets.is_empty() {
            ("No assets yet", "Put .gltf, .png, .wav or .ron files anywhere in the project and they show up here.")
        } else {
            (
                "Nothing matches",
                "Clear the filter or pick another folder.",
            )
        };
        widgets::empty_state(ui, Icon::Content, title, hint);
        return;
    }

    let card = vec2(176.0, 178.0);
    let gap = 14.0;
    let per_row = (((ui.available_width() + gap) / (card.x + gap)).floor() as usize).max(1);
    let rows = assets.len().div_ceil(per_row);
    let root = studio.root().clone();
    let mut budget = 3;
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .id_salt("assets")
        .auto_shrink([false, false])
        .show_rows(ui, card.y + gap, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for asset in assets.iter().skip(row * per_row).take(per_row) {
                        let selected = studio.content.selected.as_deref() == Some(&asset.path);
                        let (rect, response) = ui.allocate_exact_size(card, Sense::click());
                        let thumb = studio
                            .content
                            .thumbs
                            .get(ui.ctx(), &root, asset, &mut budget);
                        paint_card(ui, rect, asset, thumb, selected, response.hovered(), p);
                        if response
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            clicked = Some(asset.path.clone());
                        }
                    }
                });
                ui.add_space(gap - ui.spacing().item_spacing.y);
            }
        });
    if let Some(path) = clicked {
        let again = studio.content.selected.as_deref() == Some(&path);
        studio.content.selected = if again { None } else { Some(path) };
    }
}

fn paint_card(
    ui: &Ui,
    rect: Rect,
    asset: &Asset,
    thumb: Option<Thumb>,
    selected: bool,
    hovered: bool,
    p: &theme::Palette,
) {
    let painter = ui.painter();
    let stroke = if selected {
        Stroke::new(1.5, p.accent)
    } else if hovered {
        Stroke::new(1.0, p.border_strong)
    } else {
        Stroke::new(1.0, p.border)
    };
    painter.rect(rect, radius::CARD, p.surface, stroke, StrokeKind::Inside);
    let well = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(rect.width() - 12.0, 118.0));
    painter.rect_filled(well, radius::CONTROL, p.raised);
    match thumb {
        Some(Thumb::Texture(texture)) => {
            let size = texture.size_vec2();
            let scale = (well.width() / size.x).min(well.height() / size.y);
            let fit = Rect::from_center_size(well.center(), size * scale);
            painter.image(
                texture.id(),
                fit,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        Some(Thumb::Wave(peaks)) => {
            viewport::paint_wave(painter, well.shrink2(vec2(14.0, 26.0)), &peaks, p.accent);
        }
        _ => {
            icons::paint(
                painter,
                Rect::from_center_size(well.center(), Vec2::splat(30.0)),
                kind_icon(asset.kind),
                p.text3,
            );
        }
    }
    widgets::paint_truncated(
        painter,
        pos2(rect.left() + 12.0, well.bottom() + 10.0),
        asset.name(),
        theme::strong(size::SMALL + 0.5),
        p.text,
        rect.width() - 22.0,
    );
    painter.text(
        pos2(rect.left() + 12.0, rect.bottom() - 12.0),
        Align2::LEFT_BOTTOM,
        format!("{} · {}", asset.kind.as_str(), widgets::bytes(asset.bytes)),
        theme::body(size::TINY),
        p.text3,
    );
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(path) = studio.content.selected.clone() else {
        return;
    };
    let Some(asset) = studio
        .project
        .assets
        .iter()
        .find(|a| a.path == path)
        .cloned()
    else {
        if crate::pages::detail_header(ui, asset_name(&path), "This file is gone") {
            studio.content.selected = None;
        }
        return;
    };
    if crate::pages::detail_header(ui, asset.name(), asset.folder()) {
        studio.content.selected = None;
        return;
    }
    let root = studio.root().clone();
    if studio
        .content
        .facts
        .as_ref()
        .is_none_or(|facts| facts.path != path)
    {
        studio.content.facts = Some(read_facts(ui.ctx(), &root, &asset));
        studio.content.preview = MeshView::default();
    }

    // Preview.
    let width = ui.available_width();
    let preview = Rect::from_min_size(ui.cursor().min, vec2(width, (width * 0.72).min(280.0)));
    ui.painter().rect_filled(preview, radius::CARD, p.raised);
    match asset.kind {
        AssetKind::Mesh => {
            let mesh = studio
                .content
                .facts
                .as_ref()
                .and_then(|facts| facts.mesh.clone());
            let mut clip = ui.new_child(UiBuilder::new().max_rect(preview));
            clip.set_clip_rect(preview);
            studio
                .content
                .preview
                .show(&mut clip, preview, mesh.as_ref(), &p);
        }
        _ => {
            let facts = studio.content.facts.as_ref();
            if let Some(texture) = facts.and_then(|facts| facts.image.as_ref()) {
                let size = texture.size_vec2();
                let scale = ((preview.width() - 24.0) / size.x)
                    .min((preview.height() - 24.0) / size.y)
                    .min(8.0);
                ui.painter().image(
                    texture.id(),
                    Rect::from_center_size(preview.center(), size * scale),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            } else if let Some(wave) = facts.and_then(|facts| facts.wave.as_ref()) {
                viewport::paint_wave(
                    ui.painter(),
                    preview.shrink2(vec2(20.0, 40.0)),
                    wave,
                    p.accent,
                );
            } else {
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(preview.center(), Vec2::splat(40.0)),
                    kind_icon(asset.kind),
                    p.text3,
                );
            }
        }
    }
    ui.allocate_rect(preview, Sense::hover());
    ui.add_space(14.0);

    ui.horizontal_wrapped(|ui| {
        if widgets::button(ui, Tone::Secondary, Some(Icon::Copy), "Copy path").clicked() {
            studio.run(Command::Copy(asset.path.clone(), "the path"));
        }
        if asset.kind == AssetKind::Mesh
            && widgets::button(ui, Tone::Secondary, Some(Icon::World), "View in World").clicked()
        {
            studio.world.path = Some(asset.path.clone());
            studio.run(Command::Go(Page::World));
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Agents), "Ask for a change").clicked() {
            studio.home.draft = format!("In {}: ", asset.path);
            studio.home.focus = true;
            studio.run(Command::Go(Page::Home));
        }
    });
    ui.add_space(14.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::section(ui, "DETAILS");
            ui.add_space(2.0);
            widgets::fact(ui, "Kind", asset.kind.as_str());
            widgets::fact(ui, "Size", &widgets::bytes(asset.bytes));
            widgets::fact(ui, "Path", &asset.path);
            if let Some(facts) = &studio.content.facts {
                for (key, value) in &facts.rows {
                    widgets::fact(ui, key, value);
                }
                if let Some(text) = &facts.text {
                    ui.add_space(12.0);
                    widgets::section(ui, "CONTENTS");
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(p.raised)
                        .corner_radius(radius::CONTROL)
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                egui::RichText::new(text)
                                    .font(theme::mono(12.0))
                                    .color(p.text2),
                            );
                        });
                }
            }
        });
}

fn asset_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn read_facts(ctx: &egui::Context, root: &std::path::Path, asset: &Asset) -> Facts {
    let mut facts = Facts {
        path: asset.path.clone(),
        rows: Vec::new(),
        text: None,
        image: None,
        wave: None,
        mesh: None,
    };
    let bytes = std::fs::read(root.join(&asset.path)).unwrap_or_default();
    match asset.kind {
        AssetKind::Mesh => match load_mesh(root, &asset.path) {
            Ok(mesh) => {
                facts.rows.push(("Vertices", mesh.vertices.to_string()));
                facts.rows.push(("Triangles", mesh.triangles.to_string()));
                facts.mesh = Some(mesh);
            }
            Err(err) => facts.rows.push(("Error", err)),
        },
        AssetKind::Image => match decode_png(&bytes) {
            Ok(image) => {
                facts
                    .rows
                    .push(("Pixels", format!("{} × {}", image.width, image.height)));
                facts.image = Some(ctx.load_texture(
                    format!("detail:{}", asset.path),
                    egui::ColorImage::from_rgba_unmultiplied(
                        [image.width as usize, image.height as usize],
                        &image.rgba,
                    ),
                    TextureOptions::NEAREST,
                ));
            }
            Err(err) => facts.rows.push(("Error", err.to_string())),
        },
        AssetKind::Audio => match decode_wav(&bytes) {
            Ok(wav) => {
                let channels = usize::from(wav.channels.max(1));
                let seconds =
                    wav.samples.len() as f32 / channels as f32 / wav.sample_rate.max(1) as f32;
                facts.rows.push(("Channels", wav.channels.to_string()));
                facts
                    .rows
                    .push(("Sample rate", format!("{} Hz", wav.sample_rate)));
                facts.rows.push(("Length", format!("{seconds:.2} s")));
                facts.wave = Some(viewport::peaks(&wav.samples, 96));
            }
            Err(err) => facts.rows.push(("Error", err.to_string())),
        },
        AssetKind::Data => {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text.lines().take(80).collect();
            let more = text.lines().count().saturating_sub(lines.len());
            let mut shown = lines.join("\n");
            if more > 0 {
                shown.push_str(&format!("\n... {more} more lines"));
            }
            facts.text = Some(shown);
            let valid = ron::from_str::<ron::Value>(&text).is_ok();
            facts.rows.push((
                "RON",
                if valid {
                    "Valid".into()
                } else {
                    "Does not parse".into()
                },
            ));
        }
    }
    facts
}
