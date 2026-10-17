//! Docked panels shared by pages: the inspector, the asset list, the output log, the cvar
//! browser and the edit history. Each reads the studio and asks for changes as commands.

pub mod actor;
pub mod content;
pub mod cvars;
pub mod history;
pub mod inspector;
pub mod log;

use egui::Ui;

/// Every docked panel's own state.
#[derive(Default)]
pub struct State {
    pub inspector: inspector::State,
    pub log: log::State,
    pub history: history::State,
    pub cvars: cvars::State,
    pub content: content::State,
}

use crate::theme::size;
use crate::widgets;

/// A panel's title row: a name and a muted line under it.
pub fn heading(ui: &mut Ui, title: &str, subtitle: &str) {
    let p = crate::theme::palette(ui.ctx());
    widgets::strong(ui, title, size::BODY);
    if !subtitle.is_empty() {
        widgets::text(ui, subtitle, size::SMALL, p.text3);
    }
    ui.add_space(8.0);
}
