//! Builds: Packages for each platform and their certification.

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
        "Builds",
        "Packages for each platform and their certification.",
        &[Planned {
            icon: Icon::Build,
            title: "Packages",
            body: "A package for each platform with its certification checklist, from the build system.",
            phase: "P1 M5",
            needs: "the build system packaging step",
            controls: &[],
        }],
    );
}
