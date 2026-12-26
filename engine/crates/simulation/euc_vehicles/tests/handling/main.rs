//! VEH-06: how the example vehicles handle, on scripted drives, against the targets and bounds the
//! build spec wrote down before they were tuned.
//!
//! `EUC_TRACES=<folder> cargo test --release -p euc_vehicles --test handling -- --ignored record`
//! writes every trace as a table and a summary, for a reviewer.

mod drives;
#[path = "../../src/manoeuvre/rig.rs"]
mod rig;

use std::fmt::Write as _;

use drives::{Measure, Trace, Vehicle};
use euc_vehicles::{examples, TyreModelKind, VehicleDesc, VehicleInput};
use rig::{Ground, Setup};

const LEVEL: [Ground; 2] = [Ground::Slabs, Ground::Terrain];
const ROUGH: [Ground; 2] = [Ground::Rolling, Ground::Seams];

fn vehicles() -> [Vehicle; 6] {
    [
        drives::car(),
        drives::cart(),
        drives::hatchback(),
        drives::sports_car(),
        drives::suv(),
        drives::truck(),
    ]
}

fn show(bound: f32) -> String {
    if bound.is_finite() {
        format!("{bound:.4}")
    } else {
        String::new()
    }
}

fn row(out: &mut String, vehicle: &str, tyres: TyreModelKind, on: &str, m: &Measure) {
    let _ = writeln!(
        out,
        "{},{vehicle},{},{on},{},{},{:.4},{},{}",
        if m.holds() { "ok" } else { "MISS" },
        tyres.key(),
        m.trace,
        m.what.replace(',', ";"),
        m.value,
        show(m.least),
        show(m.most),
    );
}

fn report(out: &mut String, vehicle: &str, setup: &Setup, trace: &Trace) {
    for m in &trace.measures {
        row(out, vehicle, setup.tyres, &format!("{:?}", setup.ground), m);
    }
}

/// Grip, speed and steady hands a little off: what each does to the measures. Those that should
/// hardly move are compared with the drive as it is meant, in %; the rest must still hold, but for
/// the design targets, which are for that drive. `show` is given every drive.
fn small_changes(
    vehicle: &Vehicle,
    tyres: TyreModelKind,
    show: &mut dyn FnMut(&str, &Trace),
) -> Vec<(String, Measure)> {
    let meant = Setup::new(tyres, Ground::Slabs);
    let base = drives::all(vehicle, meant);
    let mut out = Vec::new();
    for (name, setup) in [
        ("grip 0.9", Setup { grip: 0.9, ..meant }),
        ("grip 1.1", Setup { grip: 1.1, ..meant }),
        (
            "speed 0.95",
            Setup {
                pace: 0.95,
                ..meant
            },
        ),
        (
            "speed 1.05",
            Setup {
                pace: 1.05,
                ..meant
            },
        ),
        (
            "steering off by 0.01",
            Setup {
                noise: 0.01,
                ..meant
            },
        ),
    ] {
        for now in drives::all(vehicle, setup) {
            show(name, &now);
            for now in now.measures {
                let was = base
                    .iter()
                    .flat_map(|trace| &trace.measures)
                    .find(|was| (was.trace, &was.what) == (now.trace, &now.what));
                let measure = match (was.and_then(|was| was.steady), now.steady) {
                    (Some(was), Some(is)) => Measure {
                        what: format!("{}: moved by, %", now.what),
                        value: 100.0 * (is / was - 1.0),
                        least: -10.0,
                        most: 10.0,
                        ..now
                    },
                    _ if now.target => continue,
                    _ => now,
                };
                out.push((name.to_string(), measure));
            }
        }
    }
    out
}

/// What the example vehicles miss, in the build spec's words: VEH-06, "Built". A drive that no
/// longer misses is taken off here; one that starts to is a regression.
fn missed(vehicle: &Vehicle, tyres: TyreModelKind) -> &'static [(&'static str, &'static str)] {
    match (vehicle.name, tyres) {
        // On the road over hills: 94.8.
        ("car", TyreModelKind::Brush) => &[("slalom", "lowest speed, % of asked")],
        // On the road over hills: 93.4 and 93.9.
        ("hatchback", _) => &[("slalom", "lowest speed, % of asked")],
        // There too: 94.7 and 94.8, and the nearest cone at 1.099 m.
        ("suv", TyreModelKind::Brush) => &[("slalom", "lowest speed, % of asked")],
        ("suv", TyreModelKind::MagicFormula) => &[
            ("slalom", "nearest pass of a cone, m"),
            ("slalom", "lowest speed, % of asked"),
        ],
        _ => &[],
    }
}

fn handles(vehicle: &Vehicle, tyres: TyreModelKind) {
    let known = missed(vehicle, tyres);
    let mut missed = Vec::new();
    let level = Setup::new(tyres, Ground::Slabs);
    let mut traces = drives::all(vehicle, level);
    traces.extend(drives::once(vehicle, level));
    for ground in ROUGH {
        traces.extend(drives::rough(vehicle, Setup::new(tyres, ground)));
    }
    for trace in traces {
        for m in trace.measures {
            if !m.holds() {
                missed.push((m.trace, m.what, m.value));
            }
        }
    }
    let same = missed.len() == known.len()
        && missed
            .iter()
            .zip(known)
            .all(|(m, k)| (m.0, m.1.as_str()) == *k);
    assert!(same, "{} misses {missed:?}", vehicle.name);
}

#[test]
fn the_car_handles_on_the_brush() {
    handles(&drives::car(), TyreModelKind::Brush);
}

#[test]
fn the_car_handles_on_the_magic_formula() {
    handles(&drives::car(), TyreModelKind::MagicFormula);
}

#[test]
fn the_cart_handles_on_either_tyre() {
    for tyres in TyreModelKind::ALL {
        handles(&drives::cart(), tyres);
    }
}

#[test]
fn the_hatchback_handles_on_either_tyre() {
    for tyres in TyreModelKind::ALL {
        handles(&drives::hatchback(), tyres);
    }
}

#[test]
fn the_sports_car_handles_on_either_tyre() {
    for tyres in TyreModelKind::ALL {
        handles(&drives::sports_car(), tyres);
    }
}

#[test]
fn the_suv_handles_on_either_tyre() {
    for tyres in TyreModelKind::ALL {
        handles(&drives::suv(), tyres);
    }
}

#[test]
fn the_truck_handles_on_either_tyre() {
    for tyres in TyreModelKind::ALL {
        handles(&drives::truck(), tyres);
    }
}

/// A box that drags looks like a vehicle that is slow. The cart is meant to be 7 cm up.
#[test]
fn no_chassis_box_is_near_the_ground() {
    for (name, ron) in examples::ALL {
        let desc = VehicleDesc::from_ron(ron).unwrap();
        if desc.axles.is_empty() {
            continue;
        }
        let setup = Setup::new(TyreModelKind::Brush, Ground::Slabs);
        let mut rig = rig::Rig::new(&desc, setup, 0.0, 10.0, 0.0);
        for _ in 0..120 {
            rig.step(VehicleInput::default());
        }
        let clear = rig.now().height_m - desc.chassis.half_extents_m[1];
        println!("{name}: {clear:.3} m");
        let least = if name == "gravity_cart" { 0.06 } else { 0.1 };
        assert!(clear >= least, "{name} is {clear} m over the ground");
    }
}

/// Writes every trace to the folder `EUC_TRACES` names.
#[test]
#[ignore = "writes files for a review; run in release"]
fn record() {
    let folder = std::env::var("EUC_TRACES").expect("EUC_TRACES names a folder");
    let folder = std::path::Path::new(&folder);
    let changed = folder.join("small_changes");
    std::fs::create_dir_all(&changed).unwrap();
    let mut summary =
        String::from("result,vehicle,tyre_model,ground,trace,measure,value,least,most\n");
    for vehicle in vehicles() {
        for tyres in TyreModelKind::ALL {
            for ground in LEVEL.into_iter().chain(ROUGH) {
                let setup = Setup::new(tyres, ground);
                let traces = if ROUGH.contains(&ground) {
                    drives::rough(&vehicle, setup)
                } else {
                    let mut traces = drives::all(&vehicle, setup);
                    traces.extend(drives::once(&vehicle, setup));
                    traces
                };
                for trace in traces {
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
    let mut changes =
        String::from("result,vehicle,tyre_model,change,trace,measure,value,least,most\n");
    for vehicle in vehicles() {
        for tyres in TyreModelKind::ALL {
            let mut keep = |change: &str, trace: &Trace| {
                // Those that take the most grip, or are held by hands that shake.
                if ![
                    "slalom",
                    "slalom_unscaled",
                    "stop",
                    "power_slide",
                    "straight",
                ]
                .contains(&trace.name)
                {
                    return;
                }
                let name = format!(
                    "{}-{}-{}-{}.csv",
                    vehicle.name,
                    trace.name,
                    tyres.key(),
                    change.replace(' ', "_")
                );
                let every = if trace.rig.samples.len() > 2000 { 6 } else { 1 };
                std::fs::write(changed.join(name), trace.rig.csv(every)).unwrap();
            };
            for (change, m) in small_changes(&vehicle, tyres, &mut keep) {
                row(&mut changes, vehicle.name, tyres, &change, &m);
            }
        }
    }
    println!("{changes}");
    std::fs::write(folder.join("small_changes.csv"), changes).unwrap();
    std::fs::write(folder.join("summary.csv"), summary).unwrap();
}
