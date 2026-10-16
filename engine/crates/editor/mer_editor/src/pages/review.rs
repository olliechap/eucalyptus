//! Review: Changes grouped by what they were for, riskiest first.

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
        "Review",
        "Changes grouped by what they were for, riskiest first.",
        &[Planned {
            icon: Icon::Review,
            title: "Review by intent and risk",
            body: "Tasks in review grouped by what they were for, riskiest first, with their files, checks and replays beside them, and decisions for a batch at once.",
            phase: "P2",
            needs: "the task fields agents now fill in (write_set, checks, attachments)",
            controls: &[],
        }],
    );
}
