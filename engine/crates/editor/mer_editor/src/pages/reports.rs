//! Reports: Soak, gates, validators and nightly runs, with their trends.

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
        "Reports",
        "Soak, gates, validators and nightly runs, with their trends.",
        &[Planned {
            icon: Icon::Chart,
            title: "Reports and problems",
            body: "Soak and matrix runs against their thresholds, verification gates, validators and nightly runs, each failure linked to its task.",
            phase: "P3",
            needs: "report files from mer_verify",
            controls: &[],
        }],
    );
}
