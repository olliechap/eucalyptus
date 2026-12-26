//! The `vehicles_*` surface over this server's sessions (VEH-11).

use std::sync::Arc;

use euc_agent_surface::session::SessionAccess;
use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_ecs::{Entity, World};
use euc_engine_mcp::{PhysicsSurface, SessionSurface, Sessions, SharedSessions, VehiclesSurface};
use euc_vehicles::{examples, ExternalVehicle, VehicleDesc};
use serde_json::{json, Value};

fn registry() -> Registry {
    registry_of(Sessions::sandbox())
}

fn registry_of(sessions: SharedSessions) -> Registry {
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry
        .register(PhysicsSurface::new(sessions.clone()))
        .unwrap();
    registry.register(VehiclesSurface::new(sessions)).unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

/// One session with a floor, driven through its tools.
struct Session(Registry);

impl Session {
    fn new() -> Self {
        let mut registry = registry();
        call(&mut registry, "session_open", json!({})).unwrap();
        let mut session = Self(registry);
        session.floor();
        session
    }

    fn floor(&mut self) {
        self.ok(
            "physics_spawn_test_body",
            json!({ "shape": "box", "size": [200.0, 0.5, 200.0], "at": [0.0, -0.5, 0.0], "kind": "static" }),
        );
    }

    fn try_call(&mut self, tool: &str, mut args: Value) -> Result<Value, ToolError> {
        args["session"] = "s1".into();
        call(&mut self.0, tool, args)
    }

    fn ok(&mut self, tool: &str, args: Value) -> Value {
        self.try_call(tool, args)
            .unwrap_or_else(|err| panic!("{tool}: {err}"))
    }

    fn err(&mut self, tool: &str, args: Value) -> String {
        match self.try_call(tool, args.clone()) {
            Ok(out) => panic!("{tool} took {args}: {out}"),
            Err(err) => err.to_string(),
        }
    }

    /// Steps, and gives the state's hash.
    fn step(&mut self, ticks: u64) -> String {
        let out = self.ok("session_step", json!({ "ticks": ticks }));
        out["hash"].as_str().unwrap().to_string()
    }

    fn spawn(&mut self, desc: &str, at: [f64; 3], speed: f64) -> String {
        let out = self.ok(
            "vehicles_spawn",
            json!({ "desc": desc, "at": at, "speed_mps": speed }),
        );
        out["entity"].as_str().unwrap().to_string()
    }

    fn speed(&mut self, car: &str) -> f64 {
        let out = self.ok("vehicles_telemetry", json!({ "entity": car }));
        out["now"]["speed_mps"].as_f64().unwrap()
    }
}

fn metric(out: &Value, name: &str) -> f64 {
    out[name]
        .as_f64()
        .unwrap_or_else(|| panic!("{name}: {out}"))
}

#[test]
fn a_car_is_spawned_driven_and_read() {
    let mut s = Session::new();
    assert_eq!(s.ok("vehicles_list", json!({}))["vehicles"], json!([]));
    let spawned = s.ok(
        "vehicles_spawn",
        json!({ "desc": "car", "at": [0.0, 1.0, 0.0], "heading_deg": 90.0 }),
    );
    let car = spawned["entity"].as_str().unwrap().to_string();
    s.step(180);
    let listed = s.ok("vehicles_list", json!({}));
    let row = &listed["vehicles"][0];
    assert_eq!(row["entity"], car.as_str());
    assert_eq!(row["desc"], spawned["desc"]);
    assert_eq!(row["fidelity"], "full");
    let height = row["position"][1].as_f64().unwrap();
    let ride = spawned["ride_height_m"].as_f64().unwrap();
    assert!((height - ride).abs() < 0.01, "{height} against {ride}");

    // Held for a second, then neutral.
    let set = json!({ "entity": car, "input": { "throttle": 1.0 }, "ticks": 60 });
    s.ok("vehicles_set_input", set);
    s.step(59);
    let telemetry = |s: &mut Session| s.ok("vehicles_telemetry", json!({ "entity": car }));
    assert_eq!(telemetry(&mut s)["now"]["throttle"], 1.0);
    assert_eq!(
        s.ok("vehicles_list", json!({}))["vehicles"][0]["held_ticks"],
        1
    );
    s.step(1);
    assert_eq!(telemetry(&mut s)["now"]["throttle"], 1.0);
    s.step(1);
    assert_eq!(telemetry(&mut s)["now"]["throttle"], 0.0);
    assert!(s.speed(&car) > 3.0);
    // It was turned to the right, so it went along +X.
    let listed = s.ok("vehicles_list", json!({}));
    let at = listed["vehicles"][0]["position"].clone();
    assert!(at[0].as_f64().unwrap() > 1.0 && at[2].as_f64().unwrap().abs() < 0.2);

    let history = s.ok("vehicles_telemetry", json!({ "entity": car, "ticks": 30 }));
    assert_eq!(history["recorded"], 61);
    let rows = history["ticks"].as_array().unwrap();
    assert_eq!(rows.len(), 30);
    assert_eq!(rows[29]["speed_mps"], history["now"]["speed_mps"]);
    assert!(rows[0]["speed_mps"].as_f64() < rows[20]["speed_mps"].as_f64());
    assert!(rows[0].get("wheels").is_none());
    let args = json!({ "entity": car, "ticks": 1, "wheels": true });
    let wheels = s.ok("vehicles_telemetry", args);
    assert!(wheels["ticks"][0]["wheels"].as_array().unwrap().len() >= 4);

    let near = |s: &mut Session, near: [f64; 3]| {
        let args = json!({ "near": near, "radius": 20.0 });
        s.ok("vehicles_list", args)["vehicles"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(
        (near(&mut s, [0.0; 3]), near(&mut s, [500.0, 0.0, 0.0])),
        (1, 0)
    );
}

/// Reading changes nothing, the recording included, and two sessions drive the same whether they
/// are read or not.
#[test]
fn tools_that_only_read_leave_the_state_as_it_was() {
    let run = |read: bool| {
        let mut s = Session::new();
        let car = s.spawn("car", [0.0, 0.6, 0.0], 15.0);
        let mut hash = s.step(30);
        for _ in 0..4 {
            if read {
                for (tool, args) in [
                    ("vehicles_list", json!({})),
                    ("vehicles_telemetry", json!({ "entity": car, "ticks": 600 })),
                    ("vehicles_capabilities", json!({ "entity": car })),
                    (
                        "vehicles_predict_path",
                        json!({ "entity": car, "inputs": [{ "steer": 1.0 }, { "brake": 1.0 }] }),
                    ),
                ] {
                    s.ok(tool, args);
                    let snapshot = s.ok("session_snapshot", json!({}));
                    let args = json!({ "snapshot": snapshot["snapshot"] });
                    let now = s.ok("session_restore", args);
                    assert_eq!(now["hash"], hash.as_str(), "{tool}");
                }
            }
            hash = s.step(10);
        }
        hash
    };
    // A restore of the moment itself is in the one that reads.
    assert_eq!(run(true), run(false));
}

#[test]
fn a_restore_while_an_input_is_held_drives_the_same_again() {
    let mut s = Session::new();
    let car = s.spawn("car", [0.0, 0.6, 0.0], 10.0);
    let before_any = s.step(20);
    let first = s.ok("session_snapshot", json!({}))["snapshot"].clone();
    let input = json!({ "throttle": 0.6, "steer": 0.3, "gear_request": "Up" });
    s.ok(
        "vehicles_set_input",
        json!({ "entity": car, "input": input, "ticks": 50 }),
    );
    s.step(20);
    let snapshot = s.ok("session_snapshot", json!({}))["snapshot"].clone();
    let straight: Vec<String> = (0..5).map(|_| s.step(10)).collect();
    // What came after the snapshot goes again, and leaves nothing behind.
    s.spawn("gravity_cart", [0.0, 0.5, -20.0], 0.0);
    s.step(5);
    s.ok("session_restore", json!({ "snapshot": snapshot }));
    let again: Vec<String> = (0..5).map(|_| s.step(10)).collect();
    assert_eq!(straight, again);
    // Before any was held, too.
    let back = s.ok("session_restore", json!({ "snapshot": first }));
    assert_eq!(back["hash"], before_any.as_str());
}

/// Before there was physics there was no body, and what is spawned again gets one of its own.
#[test]
fn a_restore_to_before_physics_leaves_no_body_behind() {
    let mut registry = registry();
    call(&mut registry, "session_open", json!({})).unwrap();
    let mut s = Session(registry);
    let snapshot = s.ok("session_snapshot", json!({}))["snapshot"].clone();
    let drive = |s: &mut Session| -> Vec<String> {
        s.floor();
        let car = s.spawn("car", [0.0, 0.6, 0.0], 10.0);
        s.ok(
            "vehicles_set_input",
            json!({ "entity": car, "input": { "throttle": 0.6, "steer": 0.3 }, "ticks": 20 }),
        );
        let hashes = [1, 9, 50].map(|ticks| s.step(ticks)).to_vec();
        assert!(s.speed(&car) > 5.0);
        hashes
    };
    let first = drive(&mut s);
    s.ok("session_restore", json!({ "snapshot": snapshot }));
    assert_eq!(drive(&mut s), first);
}

#[test]
fn a_predicted_path_is_where_the_car_goes() {
    let mut s = Session::new();
    let car = s.spawn("car", [0.0, 0.6, 0.0], 15.0);
    s.step(60);
    let input = json!({ "steer": 0.1, "throttle": 0.3 });
    let args = json!({ "entity": car, "inputs": vec![input.clone(); 60], "ticks_per_input": 2 });
    let path = s.ok("vehicles_predict_path", args)["path"].clone();
    assert_eq!(path.as_array().unwrap().len(), 60);
    s.ok(
        "vehicles_set_input",
        json!({ "entity": car, "input": input, "ticks": 120 }),
    );
    s.step(120);
    let at = s.ok("vehicles_list", json!({}))["vehicles"][0]["position"].clone();
    let off = (0..3)
        .map(|i| (at[i].as_f64().unwrap() - path[59]["position"][i].as_f64().unwrap()).powi(2))
        .sum::<f64>()
        .sqrt();
    assert!(off < 1.0, "{off} m off");
}

#[test]
fn damage_and_fidelity_are_felt() {
    let mut s = Session::new();
    let car = s.spawn("car", [0.0, 0.6, 0.0], 0.0);
    let hit = |amount: f64| json!({ "entity": car, "component": "engine", "amount": amount });
    assert!(s.err("vehicles_damage", hit(1.0)).contains("session_step"));
    s.step(1);
    let can = |s: &mut Session| s.ok("vehicles_capabilities", json!({ "entity": car }));
    let whole = can(&mut s);
    assert!((40.0..90.0).contains(&metric(&whole, "max_speed_mps")));
    let out = s.ok("vehicles_damage", hit(1.0));
    let most = metric(&out, "max_health");
    assert_eq!(metric(&out, "health"), most - 1.0);
    let out = s.ok("vehicles_damage", hit(1.0e9));
    assert_eq!(metric(&out, "health"), 0.0);
    assert!(metric(&can(&mut s), "max_speed_mps") < 0.9 * metric(&whole, "max_speed_mps"));
    let none = json!({ "entity": car, "component": "wings", "amount": 1.0 });
    assert!(s.err("vehicles_damage", none).contains("engine"));

    for fidelity in ["reduced", "kinematic", "full"] {
        let args = json!({ "entity": car, "fidelity": fidelity });
        s.ok("vehicles_set_fidelity", args);
        s.step(5);
        let listed = s.ok("vehicles_list", json!({}));
        assert_eq!(listed["vehicles"][0]["fidelity"], fidelity);
        let args = json!({ "entity": car, "inputs": [{}] });
        let predicted = s.try_call("vehicles_predict_path", args);
        assert_eq!(predicted.is_ok(), fidelity != "kinematic");
    }
}

#[test]
fn a_patch_tunes_every_vehicle_of_the_model_and_its_inverse_undoes_it() {
    let mut s = Session::new();
    let [a, b] = [0.0, 10.0].map(|x| s.spawn("car", [x, 0.6, 0.0], 0.0));
    s.step(1);
    let model = |s: &mut Session| s.ok("vehicles_list", json!({}))["vehicles"][0]["desc"].clone();
    let before = model(&mut s);
    // By field, by number in a list, by a variant, by taking out, and a whole list.
    let patch = json!({
        "name": "tuned",
        "chassis": { "mass_kg": 1000.1 },
        "axles": { "0": { "max_steer_rad": 0.4, "wheel": { "tyre": { "peak_mu": 1.3 } } } },
        "lod": { "full_distance_m": 77.7 },
        "seats": []
    });
    let out = s.ok("vehicles_tune", json!({ "entity": a, "patch": patch }));
    assert_eq!(
        (&out["vehicles"], &out["damage_reset"]),
        (&json!(2), &json!(false))
    );
    assert_eq!(out["desc"], before);
    s.step(2);
    let loose = s.ok("vehicles_capabilities", json!({ "entity": b }));
    let inverse = out["inverse"].clone();
    // The car of a spawn is the one that is written, whatever became of the first.
    let third = s.spawn("car", [20.0, 0.6, 0.0], 0.0);
    s.step(1);
    let listed = s.ok("vehicles_list", json!({}))["vehicles"].clone();
    assert_ne!(listed[2]["desc"], listed[0]["desc"]);
    let plain = s.ok("vehicles_capabilities", json!({ "entity": third }));
    assert!(metric(&loose, "max_lateral_g") > metric(&plain, "max_lateral_g"));

    let back = s.ok("vehicles_tune", json!({ "entity": b, "patch": inverse }));
    // What undoes the undoing is the patch, but for how it names the empty list.
    assert_eq!(back["inverse"]["name"], "tuned");
    s.step(1);
    assert_eq!(s.ok("vehicles_capabilities", json!({ "entity": b })), {
        let mut plain = plain;
        plain["entity"] = b.as_str().into();
        plain
    });
    // Exactly the car: a spawn of it finds the model again.
    let fourth = s.ok(
        "vehicles_spawn",
        json!({ "desc": "car", "at": [30.0, 0.6, 0.0] }),
    );
    assert_eq!(fourth["desc"], before);

    let out = s.ok(
        "vehicles_tune",
        json!({ "entity": a, "patch": { "damage": { "components": [] } } }),
    );
    assert_eq!(out["damage_reset"], true);
}

/// What a client's vehicle does is its server's and its driver's to say.
#[test]
fn a_vehicle_that_something_else_moves_takes_no_input() {
    let sessions = Sessions::sandbox();
    let mut registry = registry_of(sessions.clone());
    call(&mut registry, "session_open", json!({})).unwrap();
    let mut s = Session(registry);
    s.floor();
    let car = s.spawn("car", [0.0, 0.6, 0.0], 0.0);
    s.step(1);
    let access: Arc<dyn SessionAccess> = sessions;
    for external in [ExternalVehicle::Followed, ExternalVehicle::Stepped] {
        access
            .with_session("s1", |session| {
                let world = session.get_mut::<World>().unwrap();
                let entity = Entity::from_agent_id(&car).unwrap();
                world.insert(entity, external).unwrap();
                Ok(())
            })
            .unwrap();
        for (tool, args) in [
            (
                "vehicles_set_input",
                json!({ "entity": car, "input": { "throttle": 1.0 }, "ticks": 10 }),
            ),
            (
                "vehicles_set_fidelity",
                json!({ "entity": car, "fidelity": "kinematic" }),
            ),
        ] {
            let refused = s.err(tool, args);
            assert!(refused.contains("a client's"), "{refused}");
        }
        assert_eq!(
            s.ok("vehicles_list", json!({}))["vehicles"][0]["held_ticks"],
            0
        );
    }
}

/// Every example, taken apart and put back.
#[test]
fn every_inverse_restores_the_description_exactly() {
    for (name, ron) in examples::ALL {
        let mut s = Session::new();
        let vehicle = s.spawn(name, [0.0, 2.0, 0.0], 0.0);
        let desc = VehicleDesc::from_ron(ron).unwrap();
        let first = s.ok("vehicles_list", json!({}))["vehicles"][0]["desc"].clone();
        let mut patches = vec![json!({}), json!({ "name": "other", "seats": [] })];
        if desc.engine.is_some() && desc.class.is_wheeled() {
            let axles: serde_json::Map<String, Value> = (0..desc.axles.len())
                .map(|axle| (axle.to_string(), json!({ "drive_share": 0.0 })))
                .collect();
            patches.push(json!({
                "engine": null, "gearbox": null, "differentials": [], "damage": { "components": [] },
                "axles": axles
            }));
        }
        if !desc.differentials.is_empty() {
            patches.push(json!({ "differentials": { "0": { "kind": "Open" } } }));
        }
        for patch in patches {
            let args = json!({ "entity": vehicle, "patch": patch });
            let out = s.ok("vehicles_tune", args);
            let args = json!({ "entity": vehicle, "patch": out["inverse"] });
            s.ok("vehicles_tune", args);
            let again = s.ok(
                "vehicles_spawn",
                json!({ "desc": name, "at": [9.0, 2.0, 0.0] }),
            );
            assert_eq!(again["desc"], first, "{name} after {patch}");
        }
    }
}

#[test]
fn a_manoeuvre_compares_a_tuned_model_with_the_one_it_was() {
    let mut s = Session::new();
    let car = s.spawn("car", [0.0, 0.6, 0.0], 0.0);
    let tuned = s.ok(
        "vehicles_tune",
        json!({ "entity": car, "patch": { "axles": {
            "0": { "wheel": { "tyre": { "peak_mu": 1.5 } } },
            "1": { "wheel": { "tyre": { "peak_mu": 1.5 } } }
        } } }),
    );
    let args = json!({ "desc": tuned["desc"], "manoeuvre": "skidpad", "compare_to": "car" });
    let out = s.ok("vehicles_run_manoeuvre", args.clone());
    let (is, was) = (&out["metrics"], &out["compared"]["metrics"]);
    let more = metric(is, "greatest_lateral_g") - metric(was, "greatest_lateral_g");
    assert!(more > 0.1, "{out}");
    let said = metric(&out["difference"], "greatest_lateral_g");
    assert!((said - more).abs() < 1.0e-5);
    assert_eq!(metric(&out["difference"], "radius_m"), 0.0);
    assert!((100..=200).contains(&out["trajectory"].as_array().unwrap().len()));
    assert_eq!(out, s.ok("vehicles_run_manoeuvre", args.clone()));
    // Without a session there are no loaded models.
    let err = call(&mut s.0, "vehicles_run_manoeuvre", args).unwrap_err();
    assert!(err.to_string().contains("/session"), "{err}");
    // A manoeuvre needs no session otherwise, and says what never came about.
    let args = json!({ "desc": "car", "manoeuvre": "launch", "grip": 0.05 });
    let out = call(&mut registry(), "vehicles_run_manoeuvre", args).unwrap();
    assert_eq!(out["metrics"]["to_100_kmh_s"], Value::Null);
    // A two-wheeler is ridden, and what means nothing of it is null.
    let args = json!({ "desc": "motorbike", "manoeuvre": "circle" });
    let out = call(&mut registry(), "vehicles_run_manoeuvre", args).unwrap();
    assert_eq!(out["rolled_over"], false);
    assert_eq!(out["metrics"]["roll_deg_per_g"], Value::Null);
    assert!(metric(&out["metrics"], "steer_at_the_end") > 0.0);
}

#[test]
fn bad_calls_are_refused_and_change_nothing() {
    let mut s = Session::new();
    let car = s.spawn("car", [0.0, 0.6, 0.0], 5.0);
    let ball = s.ok(
        "physics_spawn_test_body",
        json!({ "shape": "sphere", "at": [50.0, 5.0, 0.0] }),
    );
    let ball = ball["entity"].as_str().unwrap().to_string();
    let hash = s.step(5);
    let on = |more: Value| {
        let mut args = json!({ "entity": car });
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        args
    };
    let huge = format!("({})", " ".repeat(70_000));
    let bad: Vec<(&str, Value, &str)> = vec![
        (
            "vehicles_spawn",
            json!({ "desc": "tank", "at": [0, 0, 0] }),
            "gravity_cart",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "(name: 3)", "at": [0, 0, 0] }),
            "/desc",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "(", "at": [0, 0, 0] }),
            "/desc",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "()", "at": [0, 0, 0] }),
            "/desc",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": huge, "at": [0, 0, 0] }),
            "/desc",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "[".repeat(20_000), "at": [0, 0, 0] }),
            "/desc",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "(axles:[".repeat(5_000), "at": [0, 0, 0] }),
            "/desc",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "0".repeat(32), "at": [0, 0, 0] }),
            "vehicle model",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "car", "at": [1.0e300, 0, 0] }),
            "/at",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "car", "at": [0, 0] }),
            "/at",
        ),
        (
            "vehicles_spawn",
            json!({ "desc": "car", "at": [0, 0, 0], "speed_mps": 1.0e9 }),
            "/speed_mps",
        ),
        (
            "vehicles_telemetry",
            json!({ "entity": "nonsense" }),
            "/entity",
        ),
        ("vehicles_telemetry", json!({ "entity": "99v9" }), "99v9"),
        (
            "vehicles_telemetry",
            json!({ "entity": ball }),
            "vehicles_list",
        ),
        ("vehicles_telemetry", on(json!({ "ticks": 601 })), "/ticks"),
        (
            "vehicles_set_input",
            on(json!({ "input": {}, "ticks": 0 })),
            "/ticks",
        ),
        (
            "vehicles_set_input",
            on(json!({ "input": {}, "ticks": 3601 })),
            "/ticks",
        ),
        (
            "vehicles_set_input",
            on(json!({ "input": { "throttle": 2 }, "ticks": 1 })),
            "/input/throttle",
        ),
        (
            "vehicles_set_input",
            on(json!({ "input": { "gas": 1 }, "ticks": 1 })),
            "gas",
        ),
        (
            "vehicles_set_input",
            on(json!({ "input": { "gear_request": "Sideways" }, "ticks": 1 })),
            "/input",
        ),
        (
            "vehicles_set_input",
            on(json!({ "input": { "gear_request": { "Set": 1.0e12 } }, "ticks": 1 })),
            "/input",
        ),
        (
            "vehicles_predict_path",
            on(json!({ "inputs": [] })),
            "/inputs",
        ),
        (
            "vehicles_predict_path",
            on(json!({ "inputs": vec![json!({}); 601] })),
            "/inputs",
        ),
        (
            "vehicles_predict_path",
            on(json!({ "inputs": [{}], "ticks_per_input": 3 })),
            "/ticks_per_input",
        ),
        (
            "vehicles_predict_path",
            on(json!({ "inputs": [{}, { "gear_request": 4 }] })),
            "/inputs/1",
        ),
        (
            "vehicles_set_fidelity",
            on(json!({ "fidelity": "best" })),
            "/fidelity",
        ),
        (
            "vehicles_damage",
            on(json!({ "component": "engine", "amount": -1 })),
            "/amount",
        ),
        ("vehicles_tune", on(json!({ "patch": [] })), "/patch"),
        (
            "vehicles_tune",
            on(json!({ "patch": { "chasis": {} } })),
            "/patch/chasis",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "chassis": { "mass": 3 } } })),
            "/patch/chassis/mass",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "chassis": { "mass_kg": -3 } } })),
            "mass_kg",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "chassis": { "mass_kg": 1.0e300 } } })),
            "mass_kg",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "chassis": { "mass_kg": null } } })),
            "/patch",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "chassis": "light" } })),
            "/patch",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "axles": { "2": {} } } })),
            "/patch/axles/2",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "axles": { "x/y": {} } } })),
            "/patch/axles/x~1y",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "axles": [{ "wheels": 3 }] } })),
            "/patch",
        ),
        (
            "vehicles_tune",
            on(json!({ "patch": { "engine": null } })),
            "/patch",
        ),
        (
            "vehicles_run_manoeuvre",
            json!({ "desc": "car", "manoeuvre": "fly" }),
            "/manoeuvre",
        ),
        (
            "vehicles_run_manoeuvre",
            json!({ "desc": "car", "manoeuvre": "slalom", "grip": 0 }),
            "/grip",
        ),
        (
            "vehicles_run_manoeuvre",
            json!({ "desc": "car", "manoeuvre": "slalom", "speed_kmh": 1.0e9 }),
            "/speed_kmh",
        ),
        (
            "vehicles_run_manoeuvre",
            json!({ "desc": "boat", "manoeuvre": "slalom" }),
            "two axles",
        ),
        (
            "vehicles_run_manoeuvre",
            json!({ "desc": "gravity_cart", "manoeuvre": "launch" }),
            "engine",
        ),
        (
            "vehicles_run_manoeuvre",
            json!({ "desc": "car", "manoeuvre": "launch", "compare_to": "gravity_cart" }),
            "/compare_to",
        ),
    ];
    for (tool, args, says) in bad {
        let shown: String = args.to_string().chars().take(120).collect();
        let err = s.err(tool, args);
        assert!(err.contains(says), "{tool} {shown}: {err}");
    }
    let snapshot = s.ok("session_snapshot", json!({}))["snapshot"].clone();
    let now = s.ok("session_restore", json!({ "snapshot": snapshot }));
    assert_eq!(now["hash"], hash.as_str());
}

/// A session that never had vehicles answers, and the read tools do not add any.
#[test]
fn a_session_without_vehicles_says_so() {
    let mut registry = registry();
    call(&mut registry, "session_open", json!({})).unwrap();
    let list = call(&mut registry, "vehicles_list", json!({ "session": "s1" })).unwrap();
    assert_eq!(list["vehicles"], json!([]));
    let args = json!({ "session": "s1", "entity": "0v1" });
    let err = call(&mut registry, "vehicles_telemetry", args).unwrap_err();
    assert!(err.to_string().contains("vehicles_spawn"), "{err}");
    let stats = call(&mut registry, "physics_stats", json!({ "session": "s1" })).unwrap();
    assert_eq!(stats["enabled"], false);
    let read = call(&mut registry, "vehicles_invariants", json!({})).unwrap();
    assert_eq!(read["invariants"].as_array().unwrap().len(), 7);
}

#[test]
fn only_eight_vehicles_are_recorded() {
    let mut s = Session::new();
    let carts: Vec<String> = (0..9)
        .map(|i| s.spawn("gravity_cart", [4.0 * f64::from(i), 0.5, 0.0], 0.0))
        .collect();
    s.step(1);
    for cart in &carts {
        s.ok("vehicles_telemetry", json!({ "entity": cart }));
    }
    s.step(700);
    let recorded = |s: &mut Session, cart: &str| {
        s.ok(
            "vehicles_telemetry",
            json!({ "entity": cart, "ticks": 600 }),
        )["recorded"]
            .clone()
    };
    assert_eq!(recorded(&mut s, &carts[8]), 600);
    assert_eq!(recorded(&mut s, &carts[1]), 600);
    assert_eq!(recorded(&mut s, &carts[0]), 0);
}

#[test]
fn what_changes_a_session_needs_leave_to() {
    let registry = registry();
    for tool in registry.tools() {
        let needs = match tool.name {
            "vehicles_run_manoeuvre" => Permission::SessionManage,
            "vehicles_spawn"
            | "vehicles_set_input"
            | "vehicles_set_fidelity"
            | "vehicles_damage"
            | "vehicles_tune" => Permission::WorldWrite,
            name if name.starts_with("vehicles_") => Permission::WorldRead,
            _ => continue,
        };
        assert_eq!(tool.permission, needs, "{}", tool.name);
    }
}
