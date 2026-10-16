//! Live: What players are running, by environment and region.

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
        "Live",
        "What players are running, by environment and region.",
        &[Planned {
            icon: Icon::Signal,
            title: "Live environments",
            body: "What is live in each environment and region, the weekly turnover with who approved it, and rollback.",
            phase: "P6",
            needs: "telemetry-liveops and online-services",
            controls: &[],
        }],
    );
}
