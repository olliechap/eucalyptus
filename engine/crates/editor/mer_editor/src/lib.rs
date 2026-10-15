//! Milestone 1 studio shell: three panes, a stub agent loop, and the module map.
//!
//! The OS window and `wgpu` clear live in the `mer_editor` binary. This library holds the
//! state and the egui layout so tests can run without a GPU.

#![forbid(unsafe_code)]

mod module_map;
mod session;
mod studio;
mod ui;

pub use module_map::{edges, modules, Layer, Module, Progress};
pub use session::{CvarPanel, Inspector, Launcher, PieSession, UndoStack};
pub use studio::{LogLine, SidebarSection, Studio};

/// Draw one studio frame into the root [`egui::Ui`] from `Context::run_ui`.
pub fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    ui::show(ui, studio);
}
