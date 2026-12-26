//! VEH-01: the `VehicleDesc` schema, its examples and its validation.

use std::path::Path;

use euc_math::{Rng, StreamId};
use euc_reflect::{FromReflect, Reflect, TypeKind, TypeRegistry, Value};
use euc_vehicles::{
    examples, register_types, sample_curve, schema_json, AssistMask, AxleDesc, CurvePoint,
    DamageComponentDesc, DamagePart, DiffDesc, DiffLocation, EngineDesc, Fidelity, GearRequest,
    GearboxDesc, HullDesc, RotorDesc, SeatDesc, SeatRole, VehicleClass, VehicleDesc, VehicleError,
    VehicleInput, WingSurfaceDesc, MAX_AXLES, MAX_CURVE_POINTS, SCHEMA_TYPES,
};

fn car() -> VehicleDesc {
    examples::car().expect("the example car is valid")
}

/// The message of the error `desc` is refused with.
fn refusal(desc: &VehicleDesc) -> String {
    match desc.validate() {
        Err(VehicleError::InvalidDesc(text)) => text,
        other => panic!("expected InvalidDesc, got {other:?}"),
    }
}

/// The schema document as the checked-in file holds it.
fn schema_text() -> String {
    let mut text = serde_json::to_string_pretty(&schema_json()).unwrap();
    text.push('\n');
    text
}

#[test]
fn schema_export_matches_checked_in_file() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("schema/vehicles.schema.json");
    let now = schema_text();
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        std::fs::write(&path, &now).unwrap();
    }
    let kept = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        kept == now,
        "the vehicle schema changed. Review the change to the description's shape and run this \
         test with EUC_BLESS=1 to rewrite schema/vehicles.schema.json"
    );
}

#[test]
fn schema_export_is_stable_and_complete() {
    assert_eq!(schema_text(), schema_text());
    let schema = schema_json();
    assert_eq!(schema["root"], "euc_vehicles::VehicleDesc");
    let types = schema["types"].as_object().unwrap();
    assert_eq!(types.len(), SCHEMA_TYPES);

    // Every field of the root is listed with its type and, where the source has one, its doc.
    let root = &types["euc_vehicles::VehicleDesc"];
    assert_eq!(root["kind"], "struct");
    let fields: Vec<&str> = root["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        fields,
        [
            "name",
            "class",
            "chassis",
            "axles",
            "engine",
            "gearbox",
            "differentials",
            "aero",
            "hull",
            "rotor",
            "wings",
            "assists",
            "lean",
            "damage",
            "seats",
            "lod"
        ]
    );
    let mass = types["euc_vehicles::ChassisDesc"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|field| field["name"] == "mass_kg")
        .unwrap();
    assert_eq!(mass["type"], "f32");
    assert_eq!(mass["unit"], "kg");
    assert!(mass["doc"].as_str().unwrap().contains("Mass"));
    let throttle = &types["euc_vehicles::VehicleInput"]["fields"][0];
    assert_eq!(throttle["name"], "throttle");
    assert_eq!(throttle["min"], 0.0);
    assert_eq!(throttle["max"], 1.0);

    // Enums list their variants, with the payload of those that have one.
    let class = &types["euc_vehicles::VehicleClass"];
    assert_eq!(class["kind"], "enum");
    let variants: Vec<&str> = class["variants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|variant| variant["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        variants,
        VehicleClass::ALL.map(|class| match class {
            VehicleClass::Car => "Car",
            VehicleClass::Truck => "Truck",
            VehicleClass::Motorbike => "Motorbike",
            VehicleClass::Bicycle => "Bicycle",
            VehicleClass::Boat => "Boat",
            VehicleClass::Helicopter => "Helicopter",
            VehicleClass::FixedWing => "FixedWing",
            VehicleClass::Mount => "Mount",
        })
    );
    let part = &types["euc_vehicles::DamagePart"]["variants"];
    let wheel = part
        .as_array()
        .unwrap()
        .iter()
        .find(|variant| variant["name"] == "Wheel")
        .unwrap();
    assert_eq!(wheel["fields"][0]["type"], "u8");
}

/// Every type a registered struct or enum names in a field is itself registered, so the
/// schema has no dangling type: a new sub-description cannot be left out of `register_types`.
#[test]
fn schema_has_no_dangling_types() {
    let mut registry = TypeRegistry::new();
    register_types(&mut registry);
    assert_eq!(registry.len(), SCHEMA_TYPES);
    let known = [
        "f32", "bool", "u8", "u32", "i32", "String", "AssetId", "Vec", "Option", "[", "]", "<",
        ">", ";", " ", "3",
    ];
    for info in registry.iter() {
        assert!(
            info.path.starts_with("euc_vehicles::") && info.path.matches("::").count() == 1,
            "{} is not pinned to the crate root",
            info.path
        );
        assert!(matches!(info.kind, TypeKind::Struct | TypeKind::Enum));
        let fields = info
            .fields
            .iter()
            .chain(info.variants.iter().flat_map(|variant| variant.fields));
        for field in fields {
            // What is left of the type as written once the built-in names are taken out is
            // one of this crate's types.
            let mut rest = field.type_name.to_string();
            for name in known {
                rest = rest.replace(name, "");
            }
            if rest.is_empty() {
                continue;
            }
            assert!(
                registry.get(&format!("euc_vehicles::{rest}")).is_some(),
                "{}.{} has type {}, and {rest} is not in register_types",
                info.path,
                field.name,
                field.type_name
            );
        }
    }
}

#[test]
fn examples_parse_and_validate() {
    let mut names = Vec::new();
    for (stem, text) in examples::ALL {
        let desc = VehicleDesc::from_ron(text).unwrap_or_else(|err| panic!("{stem}: {err}"));
        assert_eq!(desc.name, format!("example_{stem}"));
        names.push(stem);
    }
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted, "examples::ALL is in name order");

    let car = examples::car().unwrap();
    assert_eq!(car.class, VehicleClass::Car);
    assert_eq!(car.wheel_count(), 4);
    assert_eq!(car.gearbox.as_ref().unwrap().ratios.len(), 6);
    assert_eq!(car.differentials[0].location, DiffLocation::Axle(1));
    // A field the file leaves out takes the documented default.
    let (wheel, usual) = (&car.axles[0].wheel, AxleDesc::default().wheel);
    assert_eq!(wheel.suspension, usual.suspension);
    assert_eq!(
        wheel.tyre.relaxation_length_m,
        usual.tyre.relaxation_length_m
    );
    assert_eq!(car.seats[0].role, SeatRole::Driver);
    assert_eq!(car.seats[1].role, SeatRole::Passenger);

    let bike = examples::motorbike().unwrap();
    assert_eq!(bike.class, VehicleClass::Motorbike);
    assert_eq!(bike.wheel_count(), 2);

    let cart = examples::gravity_cart().unwrap();
    assert!(cart.engine.is_none() && cart.gearbox.is_none());
    assert!(cart.axles.iter().all(|axle| axle.drive_share == 0.0));

    // What each of the launch list is there to show (VEH-25).
    let shares = |desc: VehicleDesc| desc.axles.iter().map(|a| a.drive_share).collect::<Vec<_>>();
    assert_eq!(shares(examples::hatchback().unwrap()), [1.0, 0.0]);
    assert_eq!(shares(examples::sports_car().unwrap()), [0.0, 1.0]);
    assert_eq!(shares(examples::suv().unwrap()), [0.4, 0.6]);
    let truck = examples::truck().unwrap();
    assert_eq!((truck.class, truck.wheel_count()), (VehicleClass::Truck, 6));
    assert_eq!(shares(truck), [0.0, 0.5, 0.5]);

    let boat = examples::boat().unwrap();
    assert_eq!(boat.hull.as_ref().unwrap().buoyancy_points.len(), 8);
    assert!(boat.axles.is_empty());

    // Legs that pull from rest, over gears (VEH-27).
    let bicycle = examples::bicycle().unwrap();
    assert_eq!(bicycle.class, VehicleClass::Bicycle);
    assert!(bicycle.engine.as_ref().unwrap().electric);
    assert_eq!(bicycle.gearbox.as_ref().unwrap().ratios.len(), 7);
    // A jet ski has no rudder: its jet steers.
    let area = |desc: VehicleDesc| desc.hull.unwrap().rudder_area_m2;
    assert!(area(examples::speedboat().unwrap()) > 0.0);
    assert_eq!(area(examples::jet_ski().unwrap()), 0.0);
}

/// The front of every example is −Z, the engine's forward (VEH-02).
#[test]
fn examples_face_the_engines_forward() {
    for desc in [
        examples::car(),
        examples::motorbike(),
        examples::gravity_cart(),
        examples::hatchback(),
        examples::sports_car(),
        examples::suv(),
        examples::truck(),
        examples::bicycle(),
    ] {
        let desc = desc.unwrap();
        assert!(desc.axles[0].position[2] < 0.0, "{}", desc.name);
        assert!(desc.axles[1].position[2] > 0.0, "{}", desc.name);
        assert!(desc.axles[0].max_steer_rad > 0.0, "{}", desc.name);
        // The camera looks from behind.
        assert!(desc.seats[0].camera_offset[2] > 0.0, "{}", desc.name);
    }
    for boat in [examples::boat(), examples::speedboat(), examples::jet_ski()] {
        let boat = boat.unwrap();
        let hull = boat.hull.unwrap();
        assert!(hull.propeller_position[2] > 0.0, "{}", boat.name);
        assert!(boat.seats[0].camera_offset[2] > 0.0, "{}", boat.name);
    }
}

#[test]
fn examples_round_trip_through_ron_and_binary() {
    for (stem, text) in examples::ALL {
        let desc = VehicleDesc::from_ron(text).unwrap();
        let ron = desc.to_ron().unwrap();
        assert_eq!(VehicleDesc::from_ron(&ron).unwrap(), desc, "{stem} RON");
        assert!(!ron.contains('\r'));

        let bytes = desc.to_binary();
        assert_eq!(bytes, desc.clone().to_binary(), "{stem} cooks the same");
        assert_eq!(
            VehicleDesc::from_binary(&bytes).unwrap(),
            desc,
            "{stem} binary"
        );
        // Reflection sees the same value serde does.
        assert_eq!(VehicleDesc::from_value(&desc.to_value()).unwrap(), desc);
    }
}

#[test]
fn cooked_bytes_are_refused_when_damaged_or_invalid() {
    let bytes = car().to_binary();
    for cut in [0, 1, bytes.len() / 2, bytes.len() - 1] {
        assert!(
            matches!(
                VehicleDesc::from_binary(&bytes[..cut]),
                Err(VehicleError::InvalidDesc(_))
            ),
            "cut at {cut}"
        );
    }
    // A cooked description that parses but cannot be simulated is refused on load too.
    let mut bad = car();
    bad.chassis.mass_kg = 0.0;
    assert!(matches!(
        VehicleDesc::from_binary(&bad.to_binary()),
        Err(VehicleError::InvalidDesc(text)) if text.contains("chassis.mass_kg")
    ));
    assert!(matches!(
        VehicleDesc::from_ron("(name: \"x\", clas: Car)"),
        Err(VehicleError::InvalidDesc(_))
    ));
}

#[test]
fn default_desc_is_refused_until_named() {
    let mut desc = VehicleDesc::default();
    assert!(refusal(&desc).contains("name is empty"));
    desc.name = "bare".to_string();
    // A car with no axles.
    assert!(refusal(&desc).contains("needs at least one axle"));
    desc.axles = vec![AxleDesc::default(), AxleDesc::default()];
    desc.validate().unwrap();
}

#[test]
fn non_finite_numbers_are_refused_by_path() {
    let mut desc = car();
    desc.axles[1].wheel.suspension.spring_n_per_m = f32::NAN;
    assert_eq!(
        refusal(&desc),
        "axles[1].wheel.suspension.spring_n_per_m is not a finite number"
    );

    let mut desc = car();
    desc.chassis.inertia[2] = f32::INFINITY;
    assert_eq!(refusal(&desc), "chassis.inertia[2] is not a finite number");

    let mut desc = car();
    desc.engine.as_mut().unwrap().torque_curve[3].y = f32::NEG_INFINITY;
    assert!(refusal(&desc).ends_with("is not a finite number"));
    assert!(refusal(&desc).contains("torque_curve[3]"));

    let mut desc = car();
    desc.lod.full_distance_m = Some(f32::NAN);
    assert!(refusal(&desc).contains("lod.full_distance_m"));
}

/// One change to the example car and a word the refusal must hold.
type Case = (&'static str, fn(&mut VehicleDesc));

#[test]
fn validate_refuses_a_rider_that_cannot_ride() {
    let motorbike = examples::motorbike().unwrap();
    let cases: &[Case] = &[
        ("axles[0].position[2]", |d| {
            let [front, rear] = [0, 1].map(|k| d.axles[k].position);
            (d.axles[0].position, d.axles[1].position) = (rear, front);
        }),
        ("lean.slip_share", |d| d.lean.slip_share = 1.0),
        ("lean.slip_share", |d| d.lean.slip_share = 0.0),
        ("lean.coast_share", |d| d.lean.coast_share = 1.1),
        ("lean.fallen_rad", |d| d.lean.fallen_rad = 0.5),
    ];
    for (names, spoil) in cases {
        let mut desc = motorbike.clone();
        spoil(&mut desc);
        let refused = desc.validate().unwrap_err().to_string();
        assert!(refused.contains(names), "{refused}");
    }
}

#[test]
fn validate_names_the_field_it_refuses() {
    let cases: &[Case] = &[
        ("chassis.mass_kg", |d| d.chassis.mass_kg = -1.0),
        ("chassis.inertia[1]", |d| d.chassis.inertia[1] = 0.0),
        ("chassis.half_extents_m[0]", |d| {
            d.chassis.half_extents_m[0] = 0.0
        }),
        ("axles has 9 entries", |d| {
            d.axles = vec![
                AxleDesc {
                    half_track_m: 0.0,
                    ..AxleDesc::default()
                };
                MAX_AXLES + 1
            ];
            d.differentials.clear();
            d.damage.components.clear();
            d.engine = None;
            d.gearbox = None;
        }),
        ("axles[0].wheel.runs_down_rad_s2", |d| {
            d.axles[0].wheel.runs_down_rad_s2 = -0.1
        }),
        ("axles[0].wheel.radius_m", |d| {
            d.axles[0].wheel.radius_m = 0.0
        }),
        ("axles[1].wheel.inertia", |d| d.axles[1].wheel.inertia = 0.0),
        ("axles[0].half_track_m", |d| d.axles[0].half_track_m = -0.5),
        ("axles[0].max_steer_rad", |d| d.axles[0].max_steer_rad = 2.0),
        ("axles[1].drive_share", |d| d.axles[1].drive_share = 1.5),
        ("add up to 0.5", |d| d.axles[1].drive_share = 0.5),
        ("suspension.travel_m is", |d| {
            d.axles[0].wheel.suspension.travel_m = 0.5
        }),
        ("suspension.spring_n_per_m", |d| {
            d.axles[0].wheel.suspension.spring_n_per_m = 0.0
        }),
        ("tyre.peak_mu", |d| d.axles[0].wheel.tyre.peak_mu = 0.0),
        ("tyre.load_sensitivity", |d| {
            d.axles[0].wheel.tyre.load_sensitivity = 1.5
        }),
        ("there is no engine", |d| {
            d.engine = None;
            d.gearbox = None;
            d.damage.components.clear();
        }),
        ("gearbox but no engine", |d| {
            d.engine = None;
            d.axles[1].drive_share = 0.0;
            d.damage.components.clear();
        }),
        ("engine.torque_curve is empty", |d| {
            d.engine.as_mut().unwrap().torque_curve.clear()
        }),
        ("engine.torque_curve[2].x", |d| {
            d.engine.as_mut().unwrap().torque_curve[2].x = 2000.0
        }),
        ("engine.torque_curve[0].x", |d| {
            d.engine.as_mut().unwrap().torque_curve[0].x = -5.0
        }),
        ("engine.torque_curve has 65 entries", |d| {
            d.engine.as_mut().unwrap().torque_curve = (0..=MAX_CURVE_POINTS)
                .map(|i| CurvePoint {
                    x: i as f32,
                    y: 1.0,
                })
                .collect()
        }),
        ("engine.redline_rpm", |d| {
            d.engine.as_mut().unwrap().redline_rpm = 500.0
        }),
        ("engine.inertia", |d| {
            d.engine.as_mut().unwrap().inertia = 0.0
        }),
        ("gearbox.ratios is empty", |d| {
            d.gearbox.as_mut().unwrap().ratios.clear()
        }),
        ("gearbox.ratios[1]", |d| {
            d.gearbox.as_mut().unwrap().ratios[1] = 0.0
        }),
        ("gearbox.final_drive", |d| {
            d.gearbox.as_mut().unwrap().final_drive = 0.0
        }),
        ("hunt between gears", |d| {
            d.gearbox.as_mut().unwrap().upshift_rpm = 1000.0
        }),
        ("gearbox.shift_gap", |d| {
            d.gearbox.as_mut().unwrap().shift_gap = 1.0
        }),
        ("names axle 5", |d| {
            d.differentials[0].location = DiffLocation::Axle(5)
        }),
        ("second differential on axle 1", |d| {
            d.differentials.push(DiffDesc {
                location: DiffLocation::Axle(1),
                ..DiffDesc::default()
            })
        }),
        ("second centre differential", |d| {
            d.differentials = vec![DiffDesc::default(), DiffDesc::default()]
        }),
        ("differentials[0].lock_ratio", |d| {
            d.differentials[0].lock_ratio = 2.0
        }),
        ("aero.drag_coefficient", |d| d.aero.drag_coefficient = -0.1),
        ("aero.lift_by_speed[1].x", |d| {
            d.aero.lift_by_speed[1].x = 0.0
        }),
        ("hull.buoyancy_points is empty", |d| {
            d.hull = Some(HullDesc::default())
        }),
        ("class Boat needs a hull", |d| d.class = VehicleClass::Boat),
        ("class Helicopter needs a rotor", |d| {
            d.class = VehicleClass::Helicopter
        }),
        ("rotor.radius_m", |d| {
            d.rotor = Some(RotorDesc {
                radius_m: 0.0,
                ..RotorDesc::default()
            })
        }),
        ("class FixedWing needs at least one wing", |d| {
            d.class = VehicleClass::FixedWing
        }),
        ("wings[0].normal has no length", |d| {
            d.wings = vec![WingSurfaceDesc {
                normal: [0.0; 3],
                ..WingSurfaceDesc::default()
            }]
        }),
        ("wings[0].lift_curve is empty", |d| {
            d.wings = vec![WingSurfaceDesc {
                lift_curve: Vec::new(),
                ..WingSurfaceDesc::default()
            }]
        }),
        ("class Motorbike needs exactly two axles", |d| {
            d.class = VehicleClass::Motorbike;
            d.axles.push(AxleDesc::default());
        }),
        ("class Bicycle has single wheels", |d| {
            d.class = VehicleClass::Bicycle
        }),
        ("assists.balance", |d| d.assists.balance = 1.5),
        ("damage.components[1].part names wheel 9", |d| {
            d.damage.components[1].part = DamagePart::Tyre(9)
        }),
        ("an earlier component has", |d| {
            d.damage.components[2].name = "engine".to_string()
        }),
        ("damage.components[0].name is empty", |d| {
            d.damage.components[0].name.clear()
        }),
        ("part is Rotor but there is no rotor", |d| {
            d.damage.components.push(DamageComponentDesc {
                name: "rotor".to_string(),
                part: DamagePart::Rotor,
                ..DamageComponentDesc::default()
            })
        }),
        ("damage.components[0].max_health", |d| {
            d.damage.components[0].max_health = 0.0
        }),
        ("damage.components has 33 entries", |d| {
            d.damage.components = (0..33)
                .map(|i| DamageComponentDesc {
                    name: format!("part_{i}"),
                    part: DamagePart::Steering,
                    ..DamageComponentDesc::default()
                })
                .collect()
        }),
        ("2 seats have the Driver role", |d| {
            d.seats[1].role = SeatRole::Driver
        }),
        ("seats has 33 entries", |d| {
            d.seats = vec![SeatDesc::default(); 33]
        }),
        ("below lod.full_distance_m", |d| {
            d.lod.full_distance_m = Some(200.0);
            d.lod.reduced_distance_m = Some(100.0);
        }),
        ("lod.hysteresis_m", |d| d.lod.hysteresis_m = -1.0),
    ];
    for (expected, change) in cases {
        let mut desc = car();
        change(&mut desc);
        let text = refusal(&desc);
        assert!(
            text.contains(expected),
            "expected a refusal holding {expected:?}, got {text:?}"
        );
    }
}

#[test]
fn each_class_accepts_its_minimum() {
    let named = |name: &str, class| VehicleDesc {
        name: name.to_string(),
        class,
        ..VehicleDesc::default()
    };
    let single = AxleDesc {
        half_track_m: 0.0,
        ..AxleDesc::default()
    };
    for class in VehicleClass::ALL {
        let mut desc = named("minimum", class);
        match class {
            VehicleClass::Car | VehicleClass::Truck => desc.axles = vec![AxleDesc::default()],
            VehicleClass::Motorbike | VehicleClass::Bicycle => {
                desc.axles = vec![single.clone(), single.clone()];
                // The front wheel is ahead.
                desc.axles[1].position[2] = 1.0;
            }
            VehicleClass::Boat => {
                desc.hull = Some(HullDesc {
                    buoyancy_points: vec![euc_vehicles::BuoyancyPoint {
                        position: [0.0; 3],
                        volume_m3: 1.0,
                        ..Default::default()
                    }],
                    ..HullDesc::default()
                })
            }
            VehicleClass::Helicopter => desc.rotor = Some(RotorDesc::default()),
            VehicleClass::FixedWing => desc.wings = vec![WingSurfaceDesc::default()],
            VehicleClass::Mount => {}
        }
        desc.validate()
            .unwrap_or_else(|err| panic!("{class:?}: {err}"));
        assert_eq!(class.is_wheeled(), !desc.axles.is_empty());
    }
    // An electric single-speed drive: an engine, one ratio, all-wheel drive split over a
    // centre differential.
    let mut ev = named("ev", VehicleClass::Car);
    ev.axles = vec![
        AxleDesc {
            drive_share: 0.4,
            ..AxleDesc::default()
        },
        AxleDesc {
            drive_share: 0.6,
            ..AxleDesc::default()
        },
    ];
    ev.engine = Some(EngineDesc {
        electric: true,
        idle_rpm: 0.0,
        ..EngineDesc::default()
    });
    ev.gearbox = Some(GearboxDesc {
        ratios: vec![9.0],
        automatic: false,
        ..GearboxDesc::default()
    });
    ev.differentials = vec![DiffDesc::default()];
    ev.validate().unwrap();
}

/// Sets one number, chosen by `pick`, somewhere in a reflected value to `to`.
fn poke(value: &mut Value, pick: &mut u32, to: f32) -> bool {
    match value {
        Value::F32(v) => {
            if *pick == 0 {
                *v = to;
                return true;
            }
            *pick -= 1;
            false
        }
        Value::List(items) => items.iter_mut().any(|item| poke(item, pick, to)),
        Value::Struct { fields, .. } => fields.iter_mut().any(|(_, field)| poke(field, pick, to)),
        Value::Enum { payload, .. } => poke(payload, pick, to),
        _ => false,
    }
}

fn count_numbers(value: &Value) -> u32 {
    match value {
        Value::F32(_) => 1,
        Value::List(items) => items.iter().map(count_numbers).sum(),
        Value::Struct { fields, .. } => fields.iter().map(|(_, field)| count_numbers(field)).sum(),
        Value::Enum { payload, .. } => count_numbers(payload),
        _ => 0,
    }
}

/// Property: whatever one number of a valid description is replaced with, `validate` either
/// accepts a description in which every number is finite, or refuses it with a message. It
/// never panics and never lets a NaN or an infinity through (module invariant 6).
#[test]
fn validate_never_passes_a_non_finite_number() {
    let mut rng = Rng::stream(0x7665_6831, StreamId(1));
    let specials = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -0.0,
        -1.0,
        f32::MAX,
        f32::MIN_POSITIVE,
        1e-30,
        1e30,
    ];
    let mut refused = 0;
    let mut accepted = 0;
    for round in 0..4_000 {
        let (_, text) = examples::ALL[round % examples::ALL.len()];
        let mut value = VehicleDesc::from_ron(text).unwrap().to_value();
        let numbers = count_numbers(&value);
        // One to three numbers replaced.
        for _ in 0..rng.range_u32(1..4) {
            let to = if rng.range_u32(0..3) == 0 {
                f32::from_bits(rng.next_u32())
            } else {
                specials[rng.range_u32(0..specials.len() as u32) as usize]
            };
            let mut pick = rng.range_u32(0..numbers);
            assert!(poke(&mut value, &mut pick, to));
        }
        let desc = VehicleDesc::from_value(&value).unwrap();
        match desc.validate() {
            Ok(()) => {
                accepted += 1;
                let mut all_finite = true;
                walk(&desc.to_value(), &mut |v| all_finite &= v.is_finite());
                assert!(all_finite, "round {round} passed a non-finite number");
                // What validates survives its cooked form.
                assert_eq!(VehicleDesc::from_binary(&desc.to_binary()).unwrap(), desc);
            }
            Err(VehicleError::InvalidDesc(text)) => {
                refused += 1;
                assert!(!text.is_empty());
            }
            Err(other) => panic!("round {round}: {other:?}"),
        }
    }
    // The property is not vacuous: both outcomes happen.
    assert!(refused > 500, "{refused} refused");
    assert!(accepted > 100, "{accepted} accepted");
}

fn walk(value: &Value, visit: &mut impl FnMut(f32)) {
    match value {
        Value::F32(v) => visit(*v),
        Value::List(items) => items.iter().for_each(|item| walk(item, visit)),
        Value::Struct { fields, .. } => fields.iter().for_each(|(_, field)| walk(field, visit)),
        Value::Enum { payload, .. } => walk(payload, visit),
        _ => {}
    }
}

#[test]
fn curves_sample_linearly_and_hold_their_ends() {
    let points = [
        CurvePoint { x: 1.0, y: 10.0 },
        CurvePoint { x: 3.0, y: 30.0 },
        CurvePoint { x: 4.0, y: 0.0 },
    ];
    assert_eq!(sample_curve(&[], 2.0), 0.0);
    assert_eq!(sample_curve(&points[..1], -5.0), 10.0);
    assert_eq!(sample_curve(&points[..1], 5.0), 10.0);
    assert_eq!(sample_curve(&points, 0.0), 10.0);
    assert_eq!(sample_curve(&points, 1.0), 10.0);
    assert_eq!(sample_curve(&points, 2.0), 20.0);
    assert_eq!(sample_curve(&points, 3.0), 30.0);
    assert_eq!(sample_curve(&points, 3.5), 15.0);
    assert_eq!(sample_curve(&points, 4.0), 0.0);
    assert_eq!(sample_curve(&points, 99.0), 0.0);
    assert_eq!(sample_curve(&points, f32::NAN), 10.0);
    assert_eq!(sample_curve(&points, f32::INFINITY), 0.0);
    assert_eq!(sample_curve(&points, f32::NEG_INFINITY), 10.0);
    // The engine of the example car: between two authored points.
    let car = car();
    let torque = sample_curve(&car.engine.as_ref().unwrap().torque_curve, 3500.0);
    assert!((torque - 235.0).abs() < 1e-3, "{torque}");
}

#[test]
fn input_defaults_to_nothing_and_sanitises() {
    let idle = VehicleInput::default();
    assert_eq!(idle.throttle, 0.0);
    assert_eq!(idle.gear_request, GearRequest::None);
    assert_eq!(idle.assists_override, None);
    assert_eq!(idle.sanitised(), idle);

    let wild = VehicleInput {
        throttle: 7.0,
        brake: f32::NAN,
        steer: -3.0,
        handbrake: true,
        clutch: -1.0,
        gear_request: GearRequest::Set(-1),
        collective: f32::INFINITY,
        pitch: 0.25,
        roll: f32::NEG_INFINITY,
        yaw: 2.0,
        assists_override: Some(AssistMask::NONE),
    };
    let clean = wild.sanitised();
    assert_eq!(
        clean,
        VehicleInput {
            throttle: 1.0,
            brake: 0.0,
            steer: -1.0,
            handbrake: true,
            clutch: 0.0,
            gear_request: GearRequest::Set(-1),
            collective: 0.0,
            pitch: 0.25,
            roll: 0.0,
            yaw: 1.0,
            assists_override: Some(AssistMask::NONE),
        }
    );
    assert_eq!(clean.sanitised(), clean);

    // The input round-trips through reflection, which is how tools and recordings carry it.
    assert_eq!(
        VehicleInput::from_value(&wild.sanitised().to_value()).unwrap(),
        clean
    );
    let text = euc_reflect::to_ron(&clean).unwrap();
    assert_eq!(euc_reflect::from_ron::<VehicleInput>(&text).unwrap(), clean);
    assert_ne!(AssistMask::ALL, AssistMask::NONE);
    assert_eq!(AssistMask::default(), AssistMask::NONE);
}

#[test]
fn input_is_a_component_and_fidelity_orders_by_cost() {
    let mut world = euc_ecs::World::new(euc_ecs::WorldDesc::default());
    let entity = world.spawn();
    world.insert(entity, VehicleInput::default()).unwrap();
    world.get_mut::<VehicleInput>(entity).unwrap().throttle = 1.0;
    assert_eq!(world.get::<VehicleInput>(entity).unwrap().throttle, 1.0);

    assert!(Fidelity::Full < Fidelity::Reduced && Fidelity::Reduced < Fidelity::Kinematic);
    assert_eq!(Fidelity::default(), Fidelity::Full);
    assert_eq!(Fidelity::type_info().path, "euc_vehicles::Fidelity");
}

/// A tyre model is an object-safe, thread-safe seam: a stand-in can be boxed and called.
#[test]
fn tyre_model_is_object_safe() {
    use euc_vehicles::{TyreContext, TyreForces, TyreModel, TyreParams};
    struct Linear;
    impl TyreModel for Linear {
        fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces {
            TyreForces {
                fx: params.longitudinal_stiffness * ctx.slip_ratio,
                fy: -params.cornering_stiffness * ctx.slip_angle,
                mz: 0.0,
            }
        }
        fn name(&self) -> &'static str {
            "linear"
        }
    }
    let model: Box<dyn TyreModel> = Box::new(Linear);
    let forces = model.forces(
        &TyreParams::default(),
        &TyreContext {
            load_n: 3_500.0,
            slip_ratio: 0.01,
            slip_angle: 0.0,
            surface_grip: 1.0,
            camber: 0.0,
            speed_mps: 10.0,
        },
    );
    assert_eq!(model.name(), "linear");
    assert_eq!(forces.fx, 600.0);
    assert_eq!(forces.fy, 0.0);
}
