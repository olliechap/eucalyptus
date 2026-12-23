//! VEH-04: the tyre models' curves, properties and the baked table.

use euc_math::{Rng, StreamId};
use euc_vehicles::{
    examples, BrushTyre, LookupTyre, MagicFormulaParams, MagicFormulaTyre, TyreContext, TyreForces,
    TyreModel, TyreModelKind, TyreParams, VehicleError,
};

const MODELS: [&dyn TyreModel; 2] = [&BrushTyre, &MagicFormulaTyre];

/// A wheel at the nominal load on a surface of grip 1.
fn at(params: &TyreParams, slip_ratio: f32, slip_angle: f32) -> TyreContext {
    TyreContext {
        load_n: params.nominal_load_n,
        slip_ratio,
        slip_angle,
        surface_grip: 1.0,
        camber: 0.0,
        speed_mps: 20.0,
    }
}

fn size(f: &TyreForces) -> f32 {
    f.fx.hypot(f.fy)
}

fn near(a: f32, b: f32, within: f32) -> bool {
    (a - b).abs() <= within
}

/// The example tyres, the default, and one with a sharp measured shape.
fn tyres() -> Vec<TyreParams> {
    let mut out = vec![
        TyreParams::default(),
        TyreParams {
            peak_mu: 1.4,
            load_sensitivity: 0.25,
            magic_formula: MagicFormulaParams {
                longitudinal_shape: 1.9,
                lateral_shape: 1.6,
                longitudinal_curvature: 0.9,
                lateral_curvature: -2.0,
            },
            ..TyreParams::default()
        },
    ];
    for desc in [examples::motorbike(), examples::gravity_cart()] {
        out.push(desc.unwrap().axles[0].wheel.tyre.clone());
    }
    out
}

#[test]
fn small_slip_follows_the_stiffnesses() {
    for params in tyres() {
        for model in MODELS {
            let name = model.name();
            let along = model.forces(&params, &at(&params, 1e-4, 0.0));
            let across = model.forces(&params, &at(&params, 0.0, 1e-4));
            let (cx, cy) = (along.fx / 1e-4, -across.fy / 1e-4);
            assert!(
                near(cx / params.longitudinal_stiffness, 1.0, 5e-3),
                "{name}: {cx}"
            );
            assert!(
                near(cy / params.cornering_stiffness, 1.0, 5e-3),
                "{name}: {cy}"
            );
            // The lateral force acts one trail behind the middle of the patch.
            let trail = across.mz / across.fy;
            assert!(
                near(trail / params.pneumatic_trail_m, 1.0, 5e-3),
                "{name}: {trail}"
            );
        }
    }
}

#[test]
fn no_load_or_no_grip_is_no_force() {
    let params = TyreParams::default();
    let lookup = LookupTyre::bake(&BrushTyre, &params);
    for model in [&BrushTyre as &dyn TyreModel, &MagicFormulaTyre, &lookup] {
        for ctx in [
            TyreContext {
                load_n: 0.0,
                ..at(&params, 0.2, 0.2)
            },
            TyreContext {
                load_n: -500.0,
                ..at(&params, 0.2, 0.2)
            },
            TyreContext {
                surface_grip: 0.0,
                ..at(&params, 0.2, 0.2)
            },
            at(&params, 0.0, 0.0),
        ] {
            let f = model.forces(&params, &ctx);
            assert_eq!(
                (f.fx, f.fy, f.mz),
                (0.0, 0.0, 0.0),
                "{} {ctx:?}",
                model.name()
            );
        }
    }
}

#[test]
fn the_brush_peaks_where_the_patch_slides_and_holds() {
    let params = TyreParams::default();
    let limit = params.peak_mu * params.nominal_load_n;
    let peak = 3.0 * limit / params.longitudinal_stiffness;
    let force = |slip: f32| BrushTyre.forces(&params, &at(&params, slip, 0.0)).fx;
    // Half way there by hand: rho 1.5 gives 1.5 - 0.75 + 0.125 = 7/8 of the peak.
    assert!(near(force(peak / 2.0), limit * 0.875, 0.5));
    assert!(near(force(peak), limit, 0.5));
    assert!(near(force(peak * 4.0), limit, 0.5));
    let mut last = 0.0;
    for step in 1..=200 {
        let now = force(peak * step as f32 / 200.0);
        assert!(now > last, "rises to the peak: step {step}");
        last = now;
    }
}

#[test]
fn the_magic_formula_peaks_and_falls() {
    let params = TyreParams::default();
    let limit = params.peak_mu * params.nominal_load_n;
    let forces: Vec<f32> = (0..=2000)
        .map(|i| {
            MagicFormulaTyre
                .forces(&params, &at(&params, i as f32 * 5e-4, 0.0))
                .fx
        })
        .collect();
    let (peak, top) = forces
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    assert!(near(top / limit, 1.0, 1e-3), "the peak is mu N: {top}");
    assert!(
        (100..600).contains(&peak),
        "at a slip ratio of {}",
        peak as f32 * 5e-4
    );
    assert!(forces[..=peak].windows(2).all(|w| w[1] >= w[0]));
    assert!(forces[peak..].windows(2).all(|w| w[1] <= w[0]));
    // Locked: by hand, C = 1.65 and E = 0.3 leave sin(1.65 atan(...)) of it.
    let rho = params.longitudinal_stiffness / limit;
    let bx = rho / 1.65;
    let expected = (1.65 * (bx - 0.3 * (bx - bx.atan())).atan()).sin();
    let locked = MagicFormulaTyre.forces(&params, &at(&params, -1.0, 0.0)).fx;
    assert!(near(-locked / limit, expected, 1e-4), "{locked} {expected}");
    assert!(expected < 0.95);
}

#[test]
fn forces_mirror_with_the_slip() {
    let params = TyreParams::default();
    let lookup = LookupTyre::bake(&MagicFormulaTyre, &params);
    for model in [&BrushTyre as &dyn TyreModel, &MagicFormulaTyre, &lookup] {
        for (kappa, alpha) in [
            (0.03, 0.02),
            (0.1, 0.3),
            (0.9, 0.05),
            (0.0, 0.1),
            (0.05, 0.0),
        ] {
            let f = model.forces(&params, &at(&params, kappa, alpha));
            let along = model.forces(&params, &at(&params, -kappa, alpha));
            let across = model.forces(&params, &at(&params, kappa, -alpha));
            assert_eq!((along.fx, along.fy, along.mz), (-f.fx, f.fy, f.mz));
            assert_eq!((across.fx, across.fy, across.mz), (f.fx, -f.fy, -f.mz));
            assert!(f.fx >= 0.0 && f.fy <= 0.0 && f.mz <= 0.0, "{f:?}");
        }
    }
}

#[test]
fn braking_takes_from_cornering() {
    let params = TyreParams::default();
    let limit = params.peak_mu * params.nominal_load_n;
    for model in MODELS {
        let free = model.forces(&params, &at(&params, 0.0, 0.08));
        let mut last = -free.fy;
        for slip in [0.02, 0.05, 0.1, 0.3, 1.0] {
            let f = model.forces(&params, &at(&params, -slip, 0.08));
            assert!(-f.fy < last, "{} at {slip}", model.name());
            assert!(size(&f) <= limit * 1.0001);
            last = -f.fy;
        }
        assert!(
            last < -free.fy * 0.2,
            "a locked wheel steers little: {last}"
        );
    }
}

#[test]
fn a_heavier_load_grips_more_but_less_per_newton() {
    let params = TyreParams::default(); // a tenth lost per doubling
    let peak = |load_n: f32| {
        let ctx = TyreContext {
            load_n,
            ..at(&params, 1.0, 0.0)
        };
        BrushTyre.forces(&params, &ctx).fx
    };
    let n = params.nominal_load_n;
    assert!(near(peak(n), n, 0.5));
    assert!(near(peak(2.0 * n), 2.0 * n * 0.9, 1.0));
    assert!(near(peak(4.0 * n), 4.0 * n * 0.8, 2.0));
    assert!(near(peak(0.5 * n), 0.5 * n * 1.1, 0.5));
    let mut last = 0.0;
    for step in 1..=64 {
        let now = peak(n * step as f32 / 8.0);
        assert!(now > last);
        last = now;
    }
    let ice = TyreContext {
        surface_grip: 0.1,
        ..at(&params, 1.0, 0.0)
    };
    assert!(near(BrushTyre.forces(&params, &ice).fx, n * 0.1, 0.5));
}

#[test]
fn the_aligning_torque_fades_as_the_patch_slides() {
    let params = TyreParams::default();
    let mz = |alpha: f32| -BrushTyre.forces(&params, &at(&params, 0.0, alpha)).mz;
    let slide = (3.0 * params.nominal_load_n / params.cornering_stiffness).atan();
    let (peak, _) = (1..100)
        .map(|i| (i, mz(slide * i as f32 / 100.0)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    // The brush's torque peaks at a quarter of the slip at which the whole patch slides.
    assert!((23..=27).contains(&peak), "{peak}");
    assert_eq!(mz(slide * 1.01), 0.0);
}

/// Random tyres and slips: a number always, never past the friction limit, and never a force
/// that drives the slip (which would add energy).
#[test]
fn no_context_gives_energy_or_a_nan() {
    let mut rng = Rng::stream(0x7665_6834, StreamId(1));
    let odd = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN_POSITIVE,
        -0.0,
        1e30,
    ];
    for round in 0..10_000 {
        let mut pick =
            |low: f32, high: f32| low + (high - low) * (rng.next_u32() as f32 / u32::MAX as f32);
        let params = TyreParams {
            longitudinal_stiffness: pick(500.0, 300_000.0),
            cornering_stiffness: pick(500.0, 300_000.0),
            peak_mu: pick(0.05, 2.5),
            load_sensitivity: pick(0.0, 1.0),
            nominal_load_n: pick(50.0, 50_000.0),
            magic_formula: MagicFormulaParams {
                longitudinal_shape: pick(1.0, 2.0),
                lateral_shape: pick(1.0, 2.0),
                longitudinal_curvature: pick(-10.0, 1.0),
                lateral_curvature: pick(-10.0, 1.0),
            },
            ..TyreParams::default()
        };
        let mut ctx = TyreContext {
            load_n: pick(0.0, 100_000.0),
            slip_ratio: pick(-2.0, 2.0),
            slip_angle: pick(-1.7, 1.7),
            surface_grip: pick(0.0, 1.5),
            camber: pick(-0.8, 0.8),
            speed_mps: pick(0.0, 90.0),
        };
        if round % 4 == 0 {
            let value = odd[(round / 4) % odd.len()];
            match round / 4 % 4 {
                0 => ctx.load_n = value,
                1 => ctx.slip_ratio = value,
                2 => ctx.slip_angle = value,
                _ => ctx.surface_grip = value,
            }
        }
        let lookup = (round % 100 == 0).then(|| LookupTyre::bake(&MagicFormulaTyre, &params));
        let models = MODELS
            .into_iter()
            .chain(lookup.as_ref().map(|l| l as &dyn TyreModel));
        for model in models {
            let f = model.forces(&params, &ctx);
            let what = || format!("{} {params:?} {ctx:?} gives {f:?}", model.name());
            assert!(
                f.fx.is_finite() && f.fy.is_finite() && f.mz.is_finite(),
                "{}",
                what()
            );
            // The peak at a load is at most the nominal's, plus the gain of a quarter load.
            let limit = params.peak_mu * ctx.surface_grip.max(0.0) * ctx.load_n.max(0.0) * 3.0;
            assert!(size(&f) <= limit * 1.001 || limit.is_nan(), "{}", what());
            assert!(f.fx * ctx.slip_ratio >= 0.0 || f.fx == 0.0, "{}", what());
            assert!(f.fy * ctx.slip_angle <= 0.0 || f.fy == 0.0, "{}", what());
            assert_eq!(f, model.forces(&params, &ctx), "pure");
        }
    }
}

#[test]
fn the_table_stands_in_for_the_model_it_was_baked_from() {
    let mut worst = 0.0f32;
    for params in tyres() {
        for model in MODELS {
            let lookup = LookupTyre::bake(model, &params);
            assert!(lookup.size_bytes() <= 16 * 1024);
            for load in [0.3, 1.0, 2.5] {
                for i in -40..=40 {
                    for j in -40..=40 {
                        // Fine near nothing, out to a locked wheel and past it.
                        let curve = |k: i32| (k as f32 / 40.0).powi(3) * 1.2;
                        let ctx = TyreContext {
                            load_n: params.nominal_load_n * load,
                            surface_grip: 0.7,
                            ..at(&params, curve(i), curve(j))
                        };
                        let (exact, table) =
                            (model.forces(&params, &ctx), lookup.forces(&params, &ctx));
                        let limit = params.peak_mu * 0.7 * ctx.load_n;
                        let off = size(&TyreForces {
                            fx: exact.fx - table.fx,
                            fy: exact.fy - table.fy,
                            mz: 0.0,
                        }) / limit;
                        worst = worst.max(off);
                        let torque = (exact.mz - table.mz) / (limit * params.pneumatic_trail_m);
                        worst = worst.max(torque.abs());
                    }
                }
            }
        }
    }
    println!(
        "worst table error: {:.3} % of the friction limit",
        worst * 100.0
    );
    assert!(worst <= 0.005, "{worst} of the friction limit");
}

#[test]
fn a_custom_model_bakes_too() {
    /// Coulomb friction with a stiff start: no curve at all.
    struct Blunt;
    impl TyreModel for Blunt {
        fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces {
            let most = params.peak_mu * ctx.surface_grip * ctx.load_n;
            TyreForces {
                fx: (params.longitudinal_stiffness * ctx.slip_ratio).clamp(-most, most),
                ..TyreForces::default()
            }
        }
        fn name(&self) -> &'static str {
            "blunt"
        }
    }
    let params = TyreParams::default();
    let lookup = LookupTyre::bake(&Blunt, &params);
    let ctx = at(&params, 0.5, 0.0);
    let (exact, table) = (Blunt.forces(&params, &ctx), lookup.forces(&params, &ctx));
    assert!(near(exact.fx, table.fx, 1.0), "{} {}", exact.fx, table.fx);
}

#[test]
fn the_setting_names_the_models() {
    for kind in TyreModelKind::ALL {
        assert_eq!(TyreModelKind::from_key(kind.key()), Some(kind));
        assert_eq!(kind.model().name(), kind.key());
    }
    assert_eq!(TyreModelKind::from_key("brush"), Some(TyreModelKind::Brush));
    assert_eq!(
        TyreModelKind::from_key("magic_formula"),
        Some(TyreModelKind::MagicFormula)
    );
    assert_eq!(TyreModelKind::from_key("lookup"), None);
}

#[test]
fn a_shape_out_of_range_is_refused() {
    for (field, set) in [
        (
            "longitudinal_shape",
            (|m, v| m.longitudinal_shape = v) as fn(&mut MagicFormulaParams, f32),
        ),
        ("lateral_shape", |m, v| m.lateral_shape = v),
        ("longitudinal_curvature", |m, v| {
            m.longitudinal_curvature = v
        }),
        ("lateral_curvature", |m, v| m.lateral_curvature = v),
    ] {
        let mut desc = examples::car().unwrap();
        set(&mut desc.axles[1].wheel.tyre.magic_formula, 2.5);
        let Err(VehicleError::InvalidDesc(text)) = desc.validate() else {
            panic!("{field} of 2.5 must be refused");
        };
        assert!(
            text.contains(&format!("axles[1].wheel.tyre.magic_formula.{field}")),
            "{text}"
        );
    }
}

/// Prints what each model costs, for the build spec; no threshold, so it proves nothing alone.
/// `cargo test --release -p euc_vehicles --test tyre -- --ignored --nocapture cost`
#[test]
#[ignore = "a measurement, run in release"]
fn cost_of_each_model() {
    let _alone = euc_verify_harness::bench::exclusive();
    let params = TyreParams::default();
    let lookup = LookupTyre::bake(&BrushTyre, &params);
    let contexts: Vec<TyreContext> = (0..4096)
        .map(|i| at(&params, (i % 64) as f32 / 200.0, (i / 64) as f32 / 200.0))
        .collect();
    for model in [&BrushTyre as &dyn TyreModel, &MagicFormulaTyre, &lookup] {
        let samples = euc_verify_harness::bench::measure(model.name(), || {
            contexts
                .iter()
                .map(|ctx| model.forces(&params, ctx).fy)
                .sum::<f32>()
        });
        let best = samples.iter().copied().fold(f64::INFINITY, f64::min);
        println!("{}: best {best} for {}", model.name(), contexts.len());
    }
}
