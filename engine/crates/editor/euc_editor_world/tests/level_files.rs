//! Levels on disk: random levels survive save and load bit for bit, unknown components come
//! back unchanged, prefab overrides round trip, and the sample level loads.

use std::path::{Path, PathBuf};

use euc_editor_core::{TxStore, TxTarget};
use euc_editor_world::actor::splitmix64;
use euc_editor_world::component::{tags_value, Marker};
use euc_editor_world::prefab::expand;
use euc_editor_world::{
    find_levels, Actor, Collider, ComponentRegistry, LevelPath, Light, LightKind, MaterialTint,
    MeshShape, Prefab, StaticMesh, Transform, WorldDocument, COLLIDER, LIGHT, MARKER,
    MATERIAL_TINT, STATIC_MESH, TAGS, TRANSFORM,
};
use euc_reflect::Value;

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = splitmix64(self.0);
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    /// Awkward floats: large, tiny, negative zero and plain.
    fn float(&mut self) -> f64 {
        let raw = (self.next() >> 11) as f64 / (1u64 << 53) as f64;
        match self.below(5) {
            0 => raw * 1.0e7 - 5.0e6,
            1 => raw * 1.0e-9,
            2 => -0.0,
            3 => (raw * 100.0).round() / 10.0,
            _ => raw * 2.0 - 1.0,
        }
    }
    fn vec(&mut self) -> [f64; 3] {
        [self.float(), self.float(), self.float()]
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "euc_world_level_{name}_{}_{}",
        std::process::id(),
        euc_editor_world::fresh_guid()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A component no registry knows, as a game might save it.
fn unknown(d: &mut Dice) -> Value {
    Value::Struct {
        name: "Spinner".into(),
        fields: vec![
            ("speed".into(), Value::F64(d.float())),
            ("count".into(), Value::I64(d.next() as i64)),
            (
                "mode".into(),
                Value::Enum {
                    variant: "Fast".into(),
                    payload: Box::new(Value::Unit),
                },
            ),
            (
                "path".into(),
                Value::List(vec![Value::Str("a\"b".into()), Value::Bool(true)]),
            ),
        ],
    }
}

fn random_level(d: &mut Dice, doc: &mut WorldDocument) {
    let count = 1 + d.below(24);
    let mut guids: Vec<u64> = Vec::new();
    for i in 0..count {
        let guid = d.next() | 1;
        let names = ["Crate", "Ramp ✓", "Lamp \"warm\"", "", "Tab\tName"];
        let mut actor = Actor::new(guid, format!("{} {i}", names[d.below(5) as usize]));
        if !guids.is_empty() && d.below(3) == 0 {
            actor.parent = Some(guids[d.below(guids.len() as u64) as usize]);
        }
        if d.below(4) == 0 {
            actor.folder = "Props/Small".into();
        }
        let transform = Transform {
            position: d.vec(),
            rotation_deg: [d.float(), d.float(), d.float()],
            scale: [1.0 + d.float().abs().min(3.0), 1.0, 0.5],
        };
        actor = actor.with_transform(transform);
        match d.below(6) {
            0 => {
                actor = actor
                    .with(
                        STATIC_MESH,
                        StaticMesh::primitive(MeshShape::Box, d.vec()).to_value(),
                    )
                    .with(
                        MATERIAL_TINT,
                        MaterialTint::color([0.5, d.float(), 0.25]).to_value(),
                    )
            }
            1 => {
                actor = actor.with(
                    COLLIDER,
                    Collider::boxed([1.0, 2.0, d.float()], "stone").to_value(),
                )
            }
            2 => {
                let mut light = Light::sun();
                light.kind = LightKind::Spot;
                light.intensity = d.float();
                actor = actor.with(LIGHT, light.to_value());
            }
            3 => actor = actor.with(MARKER, Marker::new("spawn").to_value()),
            4 => actor = actor.with(TAGS, tags_value(&["blue", "tall"])),
            _ => actor = actor.with("Game.Spinner", unknown(d)),
        }
        guids.push(guid);
        doc.insert(actor);
    }
}

#[test]
fn random_levels_save_and_load_bit_for_bit() {
    let root = scratch("random");
    let mut d = Dice(0x5eed);
    for round in 0..24 {
        let path = LevelPath::new(&root, "rand", &format!("level{round}"));
        let mut doc = WorldDocument::create(&root, path.clone());
        random_level(&mut d, &mut doc);
        let before = doc.snapshot();
        doc.save().unwrap();
        let loaded = WorldDocument::load(&root, path, ComponentRegistry::with_builtins()).unwrap();
        assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
        let after = loaded.snapshot();
        assert_eq!(after.actors.len(), before.actors.len());
        for ((ga, a), (gb, b)) in before.actors.iter().zip(&after.actors) {
            assert_eq!(ga, gb);
            assert!(euc_reflect::patch::same(a, b), "{a:?}\n{b:?}");
        }
        assert_eq!(after.hash, before.hash, "round {round}");
        // A second save of an unchanged level writes nothing.
        let mut again = loaded;
        for actor in before.actors.iter().map(|(g, _)| *g) {
            let t = TxTarget::Entity {
                entity: actor,
                component: "Game.Missing".into(),
            };
            assert_eq!(again.read(&t).unwrap(), Value::Unit);
        }
        assert!(again.save().unwrap().written.is_empty());
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unknown_components_keep_their_text() {
    let root = scratch("unknown");
    let path = LevelPath::new(&root, "w", "l");
    let mut doc = WorldDocument::create(&root, path.clone());
    let mut d = Dice(7);
    doc.insert(Actor::new(0xfeed, "Thing").with("Game.Spinner", unknown(&mut d)));
    doc.save().unwrap();
    let file = path.dir().join("0_0/actors/000000000000feed.ron");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("Game.Spinner: Spinner("), "{text}");
    // The text survives a load and save of another actor untouched.
    let mut loaded = WorldDocument::load(&root, path, ComponentRegistry::with_builtins()).unwrap();
    loaded.insert(Actor::new(0xbeef, "Other"));
    loaded.save().unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn prefab_overrides_survive_save_and_load() {
    let root = scratch("prefab");
    let mut top = Actor::new(2, "Top").with_transform(Transform::at([0.0, 1.0, 0.0]));
    top.parent = Some(1);
    let prefab = Prefab {
        name: "Stack".into(),
        actors: vec![
            Actor::new(1, "Bottom")
                .with_transform(Transform::at([0.0, 0.5, 0.0]))
                .with(
                    STATIC_MESH,
                    StaticMesh::primitive(MeshShape::Box, [1.0; 3]).to_value(),
                ),
            top,
        ],
    };
    std::fs::create_dir_all(root.join("prefabs")).unwrap();
    std::fs::write(root.join("prefabs/stack.prefab.ron"), prefab.write()).unwrap();
    let path = LevelPath::new(&root, "w", "l");
    let mut doc = WorldDocument::create(&root, path.clone());
    let instance = Actor::new(0x77, "Stack")
        .with_transform(Transform::at([10.0, 0.0, 0.0]))
        .with_prefab("prefabs/stack.prefab.ron");
    doc.insert(instance);
    let loaded_prefab = doc.prefab("prefabs/stack.prefab.ron").unwrap();
    let (parts, problems) = expand(&loaded_prefab, 0x77, &[], &doc.registry);
    assert!(problems.is_empty());
    for part in parts {
        doc.insert(part);
    }
    // Override the top part's position and name.
    let top_guid = doc
        .actors()
        .find(|a| a.name == "Top")
        .map(|a| a.guid)
        .unwrap();
    let t = TxTarget::Entity {
        entity: top_guid,
        component: TRANSFORM.into(),
    };
    doc.write(&t, Transform::at([0.5, 1.0, 0.0]).to_value())
        .unwrap();
    let before = doc.snapshot();
    let report = doc.save().unwrap();
    // Only the instance root has a file.
    assert_eq!(
        report
            .written
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "ron") && !p.ends_with("cell.ron"))
            .count(),
        1
    );
    let file = std::fs::read_to_string(path.dir().join("0_0/actors/0000000000000077.ron")).unwrap();
    assert!(file.contains("Override("), "{file}");
    let loaded = WorldDocument::load(&root, path, ComponentRegistry::with_builtins()).unwrap();
    assert!(loaded.problems.is_empty(), "{:?}", loaded.problems);
    assert_eq!(loaded.snapshot().hash, before.hash);
    assert_eq!(loaded.world_xform(top_guid).position.x, 10.5);
    let _ = std::fs::remove_dir_all(&root);
}

fn engine_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap()
}

#[test]
fn the_sample_level_loads_cleanly() {
    let project = engine_dir().parent().unwrap();
    let levels = find_levels(project);
    let sample = levels
        .iter()
        .find(|l| l.world == "sample" && l.level == "main")
        .cloned()
        .expect("engine/content/world/sample/cells/main");
    let doc = WorldDocument::load(project, sample, ComponentRegistry::with_builtins()).unwrap();
    assert!(doc.problems.is_empty(), "{:?}", doc.problems);
    assert!(doc.len() >= 7);
    let lights = doc
        .actors()
        .filter(|a| a.component(LIGHT).is_some())
        .count();
    assert_eq!(lights, 2);
    assert!(doc.actors().any(|a| a.component(MARKER).is_some()));
    // Every file is written the way the editor writes it.
    for actor in doc.actors() {
        let text = doc.file_text(actor.guid).unwrap();
        let cell = doc.cell_of(actor.guid).folder();
        let path = doc
            .path
            .as_ref()
            .unwrap()
            .dir()
            .join(cell)
            .join("actors")
            .join(format!("{}.ron", euc_editor_world::guid_text(actor.guid)));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text,
            "{}",
            path.display()
        );
    }
}
