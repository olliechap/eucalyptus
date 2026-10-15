//! Studio shell: tool sidebar, thread tabs, and view tabs.
//! The project selector sits at the bottom of the sidebar with the local user.
//!
//! The OS window and `wgpu` clear live in the `mer_editor` binary. This library holds the
//! state and the egui layout so tests can run without a GPU.

#![forbid(unsafe_code)]

mod map_view;
mod module_map;
mod session;
mod shell;
mod studio;
mod theme;
mod ui;

pub use module_map::{edges, modules, Layer, Module, Progress};
pub use session::{CvarPanel, Inspector, Launcher, PieSession, Project, UndoStack};
pub use studio::{LogLine, Studio};

/// Draw one studio frame into the root [`egui::Ui`] from `Context::run_ui`.
pub fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    ui::show(ui, studio);
}
