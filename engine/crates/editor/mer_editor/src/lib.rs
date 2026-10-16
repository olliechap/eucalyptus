//! The Eucalyptus studio: one window where people direct agents, review their work, and look
//! at the game and the engine.
//!
//! Agents (Claude Code, Codex CLI and others) work through the engine's MCP server. The studio
//! reads the same project files they write: the task board in `.eucalyptus/tasks/`, the tool
//! audit log in `.eucalyptus/audit.jsonl`, the module specs, the assets, and `git`. It never
//! runs a model. `docs/studio.md` is the guide.
//!
//! The window, the GPU and the event loop live in the binary (`src/app.rs`). This library holds
//! the state and the egui drawing, so tests run without a GPU.

#![forbid(unsafe_code)]

mod dock;
mod editing;
mod git;
mod icons;
mod pages;
mod panels;
mod people;
mod project;
mod shell;
mod studio;
mod theme;
mod viewport;
mod widgets;

pub use people::People;
pub use project::{find_project_root, Project};
pub use studio::{Command, Page, ProjectPrefs, Settings, Studio, ThemeChoice};
pub use theme::Palette;

/// The studio window: title and logical size.
pub fn studio_window(project: &str) -> mer_platform::WindowDesc {
    mer_platform::WindowDesc {
        title: format!("{project} · Eucalyptus"),
        width: 1440,
        height: 900,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws every page for a few frames without a GPU, in both themes.
    #[test]
    fn every_page_draws() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        let frame = |studio: &mut Studio| {
            // A test has no GPU to take the textures, so drop them on purpose.
            ctx.run_ui(input(), |ui| studio.show(ui))
                .textures_delta
                .clear();
        };
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            studio.settings.theme = theme;
            for page in Page::MAIN.into_iter().chain([Page::Settings]) {
                studio.page = page;
                frame(&mut studio);
                frame(&mut studio);
            }
        }
        studio.finder.open = true;
        frame(&mut studio);
    }

    /// Keyboard flows: open the finder, run an action from it, close it with Escape.
    #[test]
    fn the_finder_runs_actions_from_the_keyboard() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let frame = |studio: &mut Studio, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| studio.show(ui))
                .textures_delta
                .clear();
        };
        frame(
            &mut studio,
            vec![key(egui::Key::K, egui::Modifiers::COMMAND)],
        );
        assert!(studio.finder.open);
        frame(&mut studio, vec![egui::Event::Text("Engine".into())]);
        frame(
            &mut studio,
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        assert!(!studio.finder.open);
        assert_eq!(studio.page, Page::Engine);

        frame(
            &mut studio,
            vec![key(egui::Key::K, egui::Modifiers::COMMAND)],
        );
        frame(&mut studio, vec![egui::Event::Text("box".into())]);
        frame(
            &mut studio,
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(!studio.finder.open, "Escape closes the finder");
        assert_eq!(studio.page, Page::Engine);
    }
}
