//! Studio shell: tool sidebar, chat, and the first panel.
//! The footer is the project selector with a settings cog. Play sits in World.
//!
//! The OS window and `wgpu` clear live in the `mer_editor` binary. This library holds the
//! state and the egui layout so tests can run without a GPU.

#![forbid(unsafe_code)]

mod components;
mod frame;
mod map_view;
mod module_map;
mod pages;
mod session;
mod settings_page;
mod shell;
mod studio;
mod theme;
mod ui;

pub use module_map::{edges, modules, Layer, Module, Progress};
pub use session::{CvarPanel, Inspector, Launcher, PieSession, Project, UndoStack};
pub use studio::{LogLine, Studio};

/// The studio window: title and logical size.
pub fn studio_window() -> mer_platform::WindowDesc {
    mer_platform::WindowDesc {
        title: "Eucalyptus".to_string(),
        width: 1280,
        height: 800,
    }
}

/// Draw one studio frame into the root [`egui::Ui`] from `Context::run_ui`.
pub fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    ui::show(ui, studio);
}
