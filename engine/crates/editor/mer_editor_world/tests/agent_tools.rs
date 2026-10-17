//! Contract tests for the `world_editor.*` agent tools, served by the shell's `EditorSurface`
//! through a `mer_agent_surface::Registry`, on the sample level held in memory (nothing is
//! saved). Each tool's name, schema, permission, result and undo are checked; capture returns
//! early without a GPU adapter.

use std::path::Path;
use std::sync::{Arc, Mutex};

use mer_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use mer_editor_core::surface::command_tool;
use mer_editor_core::{DocumentId, EditorCore, EditorSession, EditorSurface};
use mer_editor_world::actor::Actor;
use mer_editor_world::agent::{self, COMMANDS};
use mer_editor_world::component::{MeshShape, StaticMesh, Transform, STATIC_MESH};
use mer_editor_world::sample::sample_path;
use mer_editor_world::{guid_text, ComponentRegistry, Vec3d, WorldDocument, WorldEdit};
use serde_json::{json, Value as Json};

type Session = Arc<Mutex<EditorSession<WorldDocument>>>;

fn project() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(4)
        .unwrap()
}

fn setup(grants: Grants) -> (Registry, Session) {
    let doc = WorldDocument::load(
        project(),
        sample_path(project()),
        ComponentRegistry::with_builtins(),
    )
    .unwrap();
    let mut core = EditorCore::new();
    core.dispatcher.register::<WorldEdit>().unwrap();
    agent::register(&mut core.dispatcher).unwrap();
    let session = Arc::new(Mutex::new(EditorSession::new(
        core,
        doc,
        DocumentId::new("level:sample/main"),
    )));
    let mut registry = Registry::new(Grants::all());
    registry
        .register(EditorSurface::new(Arc::clone(&session), grants))
        .unwrap();
    (registry, session)
}

fn call(registry: &mut Registry, id: &str, args: Json) -> Result<Json, ToolError> {
    registry
        .call(&command_tool(id), &args, &CallContext::new("claude-code"))
        .map(|out| out.value)
}

fn guid_of(session: &Session, name: &str) -> u64 {
    let session = session.lock().unwrap();
    let guid = session
        .store
        .actors()
        .find(|a| a.name == name)
        .unwrap()
        .guid;
    guid
}

fn hash(session: &Session) -> u64 {
    session.lock().unwrap().store.snapshot().hash
}

/// Takes back the agent's newest staged change, as the agent: by its group.
fn undo(registry: &mut Registry) {
    let agent = CallContext::new("claude-code");
    let staged = registry
        .call("editor_stage_list", &json!({}), &agent)
        .unwrap();
    let group = staged
        .value
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|g| g["group_id"].as_u64())
        .max()
        .expect("a staged group");
    registry
        .call("editor_undo", &json!({"group": group}), &agent)
        .unwrap();
}

#[test]
fn every_world_editor_tool_is_served_with_its_permission() {
    let (registry, _) = setup(Grants::all());
    let mut seen = Vec::new();
    for id in COMMANDS {
        let tool = registry
            .tool(&command_tool(id))
            .unwrap_or_else(|| panic!("no tool for {id}"));
        assert!(tool.input.is_object(), "{id} has an input schema");
        seen.push(tool.name);
    }
    assert_eq!(
        seen,
        [
            "editor_cmd_world_editor_find",
            "editor_cmd_world_editor_place",
            "editor_cmd_world_editor_transform",
            "editor_cmd_world_editor_align",
            "editor_cmd_world_editor_capture",
            "editor_cmd_world_editor_measure",
            "editor_cmd_world_editor_validate",
        ]
    );
    // Reads need world.read: a surface that may only drive the editor cannot find.
    let (mut registry, _) = setup(Grants::only([Permission::EditorDrive]));
    let denied = call(&mut registry, "world_editor.find", json!({}));
    assert!(
        matches!(denied, Err(ToolError::PermissionDenied { .. })),
        "{denied:?}"
    );
    assert!(call(
        &mut registry,
        "world_editor.place",
        json!({"asset": "box", "transforms": [{"position": [0, 1, 0]}]})
    )
    .is_ok());
}

#[test]
fn find_reads_the_outliner_search() {
    let (mut registry, _) = setup(Grants::all());
    let out = call(
        &mut registry,
        "world_editor.find",
        json!({"query": "type:light"}),
    )
    .unwrap();
    let result = &out["result"];
    assert_eq!(result["matches"], 2);
    let names: Vec<&str> = result["actors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 2);
    assert!(names.contains(&"Lamp") && names.contains(&"Sun"));
    let all = call(&mut registry, "world_editor.find", json!({"limit": 3})).unwrap();
    assert_eq!(all["result"]["matches"], 9);
    assert_eq!(all["result"]["actors"].as_array().unwrap().len(), 3);
    let first = &all["result"]["actors"][0];
    for key in ["guid", "name", "type", "cell", "position"] {
        assert!(!first[key].is_null(), "{key} in {first}");
    }
    assert!(out["tx_id"].is_null(), "a read makes no transaction");
    assert!(
        first.get("components").is_none(),
        "components only when asked"
    );
}

#[test]
fn find_returns_components_that_world_edit_takes_back() {
    let (mut registry, session) = setup(Grants::all());
    let lamp = |registry: &mut Registry| {
        call(
            registry,
            "world_editor.find",
            json!({"query": "name:Lamp", "components": true}),
        )
        .unwrap()["result"]["actors"][0]
            .clone()
    };
    let found = lamp(&mut registry);
    let mut light = found["components"]["Light"].clone();
    assert!(light["intensity"].is_number(), "{found}");
    light["intensity"] = json!(1234.0);
    call(
        &mut registry,
        "world.edit",
        json!({"set": [{"guid": found["guid"], "component": "Light", "value": light}]}),
    )
    .unwrap();
    assert_eq!(
        lamp(&mut registry)["components"]["Light"]["intensity"],
        1234.0
    );
    undo(&mut registry);
    assert_eq!(
        lamp(&mut registry)["components"]["Light"]["intensity"],
        found["components"]["Light"]["intensity"]
    );
    drop(session);
}

#[test]
fn place_rests_on_the_floor_and_is_one_staged_undo_step() {
    let (mut registry, session) = setup(Grants::all());
    let before = hash(&session);
    let count = session.lock().unwrap().store.len();
    let out = call(
        &mut registry,
        "world_editor.place",
        json!({
            "asset": "box",
            "transforms": [{"position": [6, 5, 6]}, {"position": [7, 5, 6], "rotation": [0, 45, 0]}],
            "mode": "surface"
        }),
    )
    .unwrap();
    assert_eq!(out["staged"], true, "an agent's change waits for review");
    let placed: Vec<u64> = out["result"]["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| u64::from_str_radix(g.as_str().unwrap(), 16).unwrap())
        .collect();
    assert_eq!(placed.len(), 2);
    {
        let session = session.lock().unwrap();
        assert_eq!(session.store.len(), count + 2);
        let y = session.store.world_xform(placed[0]).position.y;
        assert!((y - 0.5).abs() < 1e-6, "a unit box rests on the floor: {y}");
    }
    undo(&mut registry);
    assert_eq!(hash(&session), before, "one undo takes both back");

    // A person through the surface is not staged and gets plain undo.
    let studio = CallContext::new("studio");
    let out = registry
        .call(
            &command_tool("world_editor.place"),
            &json!({"asset": "point_light", "transforms": [{"position": [0, 3, 0]}]}),
            &studio,
        )
        .unwrap();
    assert_eq!(out.value["staged"], false);
    assert_eq!(session.lock().unwrap().store.len(), count + 1);
    registry.call("editor_undo", &json!({}), &studio).unwrap();
    assert_eq!(hash(&session), before);

    let bad = call(
        &mut registry,
        "world_editor.place",
        json!({"asset": "nope.gltf", "transforms": [{"position": [0, 0, 0]}]}),
    );
    assert!(bad.is_err(), "a mesh that is not in the project");
    let bad = call(
        &mut registry,
        "world_editor.place",
        json!({"asset": "box", "transforms": []}),
    );
    assert!(bad.is_err(), "nothing to place");
    assert_eq!(hash(&session), before);
}

#[test]
fn transform_align_and_drop_are_one_undo_step_each() {
    let (mut registry, session) = setup(Grants::all());
    let before = hash(&session);
    let box_a = guid_of(&session, "Box A");
    let box_b = guid_of(&session, "Box B");
    let start = session.lock().unwrap().store.world_xform(box_a).position;
    call(
        &mut registry,
        "world_editor.transform",
        json!({"targets": [guid_text(box_a)], "delta": {"position": [8, 2, 0]}}),
    )
    .unwrap();
    let moved = session.lock().unwrap().store.world_xform(box_a).position;
    assert!((moved - (start + Vec3d::new(8.0, 2.0, 0.0))).length() < 1e-9);

    // Up in the air, drop to floor brings it back down onto the floor.
    call(
        &mut registry,
        "world_editor.align",
        json!({"targets": [guid_text(box_a)], "op": "drop_to_floor"}),
    )
    .unwrap();
    let dropped = session.lock().unwrap().store.world_xform(box_a).position;
    assert!(
        (dropped.y - start.y).abs() < 1e-6,
        "{dropped:?} against {start:?}"
    );

    call(
        &mut registry,
        "world_editor.align",
        json!({"targets": [guid_text(box_a), guid_text(box_b)], "op": "align", "axis": "z", "anchor": "max"}),
    )
    .unwrap();
    {
        let session = session.lock().unwrap();
        let (a, b) = (
            session.store.world_xform(box_a).position,
            session.store.world_xform(box_b).position,
        );
        assert!((a.z - b.z).abs() < 1e-9);
    }
    for _ in 0..3 {
        undo(&mut registry);
    }
    assert_eq!(hash(&session), before, "three tools, three undo steps");
    assert!(call(
        &mut registry,
        "world_editor.transform",
        json!({"targets": ["00000000000000ff"], "position": [0, 0, 0]})
    )
    .is_err());
}

#[test]
fn measure_and_validate_read_the_level() {
    let (mut registry, session) = setup(Grants::all());
    let box_a = guid_of(&session, "Box A");
    let out = call(
        &mut registry,
        "world_editor.measure",
        json!({"from": guid_text(box_a), "to": [0, 0.5, 0]}),
    )
    .unwrap();
    let a = session.lock().unwrap().store.world_xform(box_a).position;
    let expected = a.distance(Vec3d::new(0.0, 0.5, 0.0));
    assert!((out["result"]["metres"].as_f64().unwrap() - expected).abs() < 1e-9);
    assert!(call(
        &mut registry,
        "world_editor.measure",
        json!({"from": [0, 0, 0], "to": [1, 0, 0], "mode": "path_on_terrain"})
    )
    .is_err());

    let clean = call(&mut registry, "world_editor.validate", json!({})).unwrap();
    assert_eq!(
        clean["result"]["problems"],
        json!([]),
        "the sample is clean"
    );
    // A mesh file that is not there is reported against its actor.
    let broken = Actor::new(0xbad, "Broken")
        .with_transform(Transform::at([0.0; 3]))
        .with(
            STATIC_MESH,
            StaticMesh {
                shape: MeshShape::Asset,
                size: [1.0; 3],
                asset: "meshes/missing.gltf".into(),
            }
            .to_value(),
        );
    session.lock().unwrap().store.insert(broken);
    let found = call(&mut registry, "world_editor.validate", json!({})).unwrap();
    let problems = found["result"]["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0]["target"], guid_text(0xbad));
    assert!(problems[0]["fix"].is_string());
}

#[test]
fn capture_returns_a_png() {
    let (mut registry, _) = setup(Grants::all());
    let out = call(
        &mut registry,
        "world_editor.capture",
        json!({"size": [96, 64], "view_mode": "unlit"}),
    );
    let out = match out {
        Ok(out) => out,
        Err(error) if error.to_string().contains("GPU adapter") => {
            eprintln!("no GPU adapter; skipped");
            return;
        }
        Err(error) => panic!("{error}"),
    };
    let result = &out["result"];
    assert_eq!(
        (result["width"].as_u64(), result["height"].as_u64()),
        (Some(96), Some(64))
    );
    assert!(
        result["png_base64"]
            .as_str()
            .unwrap()
            .starts_with("iVBORw0KGgo"),
        "PNG signature"
    );
}
