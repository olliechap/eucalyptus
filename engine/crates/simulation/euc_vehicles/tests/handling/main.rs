//! VEH-06: how the example vehicles handle, on scripted drives, against the targets and bounds the
//! build spec wrote down before they were tuned.
//!
//! `EUC_TRACES=<folder> cargo test --release -p euc_vehicles --test handling -- --ignored record`
//! writes every trace as a table and a summary, for a reviewer.

mod drives;
mod rig;

use std::fmt::Write as _;

use drives::{Trace, Vehicle};
use euc_vehicles::TyreModelKind;
use rig::{Ground, Setup};

const GROUNDS: [Ground; 2] = [Ground::Slabs, Ground::Terrain];

fn vehicles() -> [Vehicle; 2] {
    [drives::car(), drives::cart()]
}

fn show(bound: f32) -> String {
    if bound.is_finite() {
        format!("{bound:.4}")
    } else {
        String::new()
    }
}

fn report(out: &mut String, vehicle: &str, setup: &Setup, trace: &Trace) {
    for m in &trace.measures {
        let _ = writeln!(
            out,
            "{},{vehicle},{},{:?},{},{},{:.4},{},{}",
            if m.holds() { "ok" } else { "MISS" },
            setup.tyres.key(),
            setup.ground,
            m.trace,
            m.what.replace(',', ";"),
            m.value,
            show(m.least),
            show(m.most),
        );
    }
}

/// Writes every trace to the folder `EUC_TRACES` names.
#[test]
#[ignore = "writes files for a review; run in release"]
fn record() {
    let folder = std::env::var("EUC_TRACES").expect("EUC_TRACES names a folder");
    let folder = std::path::Path::new(&folder);
    std::fs::create_dir_all(folder).unwrap();
    let mut summary =
        String::from("result,vehicle,tyre_model,ground,trace,measure,value,least,most\n");
    for vehicle in vehicles() {
        for tyres in TyreModelKind::ALL {
            for ground in GROUNDS {
                let setup = Setup::new(tyres, ground);
                for trace in drives::all(&vehicle, setup) {
                    report(&mut summary, vehicle.name, &setup, &trace);
                    let name = format!(
                        "{}-{}-{}-{}.csv",
                        vehicle.name,
                        trace.name,
                        tyres.key(),
                        format!("{ground:?}").to_lowercase()
                    );
                    // A minute's drive, ten rows a second; a manoeuvre, every tick.
                    let every = if trace.rig.samples.len() > 2000 { 6 } else { 1 };
                    std::fs::write(folder.join(name), trace.rig.csv(every)).unwrap();
                }
            }
        }
    }
    println!("{summary}");
    std::fs::write(folder.join("summary.csv"), summary).unwrap();
}
