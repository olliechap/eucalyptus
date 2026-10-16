//! Story: Chapters, missions, dialogue and the cast.

use egui::Ui;

use crate::icons::Icon;
use crate::shell::{self, Planned};
use crate::studio::Studio;

#[derive(Default)]
pub struct State {}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    shell::planned_page(
        ui,
        studio,
        "Story",
        "Chapters, missions, dialogue and the cast.",
        &[Planned {
            icon: Icon::Book,
            title: "Story map",
            body: "Chapters by main and side missions, each mission with its quest graph, dialogue lines, sequences, voice and nightly runs, and the cast with who appears where.",
            phase: "P5",
            needs: "narrative-cinematics and graph-tools v2",
            controls: &[],
        }],
    );
}
