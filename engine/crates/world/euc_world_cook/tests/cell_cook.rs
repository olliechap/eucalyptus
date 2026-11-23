//! WPART-26: a cell's entity payload is cooked through the derived-data cache keyed by the
//! reflected layouts of its components. A component that gains a required field cooks the cell
//! again; it is never served stale and refused at activation.

use std::path::PathBuf;
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_ecs::{EntityGuid, World, WorldDesc};
use euc_reflect::{Reflect, TypeRegistry};
use euc_world::{
    component_layout_hash, payload_kind_hash, Activation, CellId, CellState, CellStreamer,
    EntityPayload, GridDesc, PartitionRole, PayloadRecord, ScriptedIo, StreamConfig, WorldManifest,
    ENTITIES_KIND, LAYOUT_UNRECORDED,
};
use euc_world_cook::{
    CellCookError, CellEntityCooker, EntityPayloadBuilder, EntityPayloadError, ManifestBuilder,
};

/// The component as the game first wrote it.
mod before {
    use euc_ecs::Component;
    use euc_reflect::Reflect;

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(path = "fixture::Crate")]
    pub struct Crate {
        pub hp: i32,
    }

    impl Component for Crate {}
}

/// The same component after it gained a required field.
mod after {
    use euc_ecs::Component;
    use euc_reflect::Reflect;

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(path = "fixture::Crate")]
    pub struct Crate {
        pub hp: i32,
        pub owner: i32,
    }

    impl Component for Crate {}
}

/// The same component after it gained a field with a default.
mod defaulted {
    use euc_reflect::Reflect;

    #[derive(Clone, Debug, PartialEq, Reflect)]
    #[reflect(path = "fixture::Crate")]
    pub struct Crate {
        pub hp: i32,
        #[reflect(default)]
        pub owner: i32,
    }
}

const PATH: &str = "fixture::Crate";

/// A scratch folder that is removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-cell-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn runner(&self) -> StepRunner {
        StepRunner::new(Arc::new(DerivedDataCache::open(&self.0, 1 << 30).unwrap()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn registry<T: Reflect>() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register::<T>();
    registry
}

fn cell() -> CellId {
    CellId::new(0, 3, 4, 0).unwrap()
}

/// The cell's authored entities: `count` crates, each value from `value(i)`.
fn crates<T: Reflect>(count: u64, value: impl Fn(i32) -> T) -> EntityPayloadBuilder {
    let mut builder = EntityPayloadBuilder::new();
    for i in 0..count {
        builder.add_value(100 + i, PATH, &value(i as i32).to_value());
    }
    builder
}

/// Streams `payload` as the only content of `cell()` into a world with `register`'s
/// components, and returns the world, or why the cell failed.
fn activate(payload: Vec<u8>, register: impl Fn(&mut World)) -> Result<World, String> {
    let c = cell();
    let mut builder = ManifestBuilder::new(GridDesc::default());
    let asset = euc_asset_db::AssetId(0xCE11);
    builder.add_payload(
        c,
        PayloadRecord {
            kind: payload_kind_hash(ENTITIES_KIND),
            layer: None,
            asset,
            level: 0,
            stored_bytes: payload.len() as u32,
            raw_bytes: payload.len() as u32,
        },
    );
    let mut io = ScriptedIo::new(1);
    io.insert(asset, 0, payload);
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    let mut streamer = CellStreamer::new(manifest, StreamConfig::default());
    let mut activation = Activation::new(PartitionRole::Client);
    let mut world = World::new(WorldDesc::default());
    register(&mut world);
    streamer.set_wanted(c, true, None);
    for tick in 1..=40 {
        io.set_tick(tick);
        let mut activator = activation.with_world(&mut world);
        streamer.update(tick, &mut io, &mut activator);
        if streamer.state(c) == CellState::Active {
            return Ok(world);
        }
        if let Some(why) = streamer.failure(c) {
            assert_eq!(world.alive_count(), 0, "a refused cell spawns nothing");
            return Err(why.to_string());
        }
    }
    Err("the cell never came up".to_string())
}

#[test]
fn a_component_that_gains_a_required_field_cooks_the_cell_again() {
    let scratch = Scratch::new("required");
    let runner = scratch.runner();
    let old_types = registry::<before::Crate>();
    let new_types = registry::<after::Crate>();
    let old_source = crates(5, |i| before::Crate { hp: 10 + i });

    // Cooked once, then answered from the cache.
    let old = CellEntityCooker {
        registry: &old_types,
        runner: &runner,
    };
    let first = old.cook(cell(), &old_source).unwrap();
    assert!(!first.cache_hit);
    let again = old.cook(cell(), &old_source).unwrap();
    assert!(again.cache_hit);
    assert_eq!(again.bytes, first.bytes);
    let payload = EntityPayload::parse(&first.bytes).unwrap();
    let layouts: Vec<_> = payload.type_layouts().collect();
    assert_eq!(
        layouts,
        vec![(PATH, component_layout_hash(before::Crate::type_info()))]
    );

    // The build's component gained `owner`. The same source is not served from the cache:
    // the step runs again and refuses it at cook time, naming the field.
    let new = CellEntityCooker {
        registry: &new_types,
        runner: &runner,
    };
    match new.cook(cell(), &old_source) {
        Err(CellCookError::Step { cell: c, reason }) => {
            assert_eq!(c, cell());
            assert!(reason.contains("owner"), "{reason}");
            assert!(reason.contains(PATH), "{reason}");
        }
        other => panic!("{other:?}"),
    }

    // The source as the authoring side migrates it: cooked afresh, and it activates.
    let new_source = crates(5, |i| after::Crate {
        hp: 10 + i,
        owner: 7,
    });
    let cooked = new.cook(cell(), &new_source).unwrap();
    assert!(!cooked.cache_hit);
    let world = activate(cooked.bytes, |w| w.register_reflect::<after::Crate>()).unwrap();
    for i in 0..5 {
        let entity = world.guid_entity(EntityGuid(100 + i)).unwrap();
        assert_eq!(
            world.get::<after::Crate>(entity),
            Some(&after::Crate {
                hp: 10 + i as i32,
                owner: 7
            })
        );
    }

    // And the old build still reads its own cook.
    let world = activate(first.bytes.clone(), |w| {
        w.register_reflect::<before::Crate>()
    })
    .unwrap();
    assert!(world.guid_entity(EntityGuid(100)).is_some());
}

#[test]
fn a_payload_cooked_for_another_layout_is_refused_before_anything_spawns() {
    let scratch = Scratch::new("stale");
    let runner = scratch.runner();
    let old_types = registry::<before::Crate>();
    let stale = CellEntityCooker {
        registry: &old_types,
        runner: &runner,
    }
    .cook(cell(), &crates(3, |i| before::Crate { hp: i }))
    .unwrap();
    let Err(reason) = activate(stale.bytes, |w| w.register_reflect::<after::Crate>()) else {
        panic!("a payload cooked for the old layout came up");
    };
    assert!(reason.contains("another layout"), "{reason}");
    assert!(reason.contains(PATH), "{reason}");
}

#[test]
fn layout_hashes_follow_the_shape_of_the_component() {
    let before = component_layout_hash(before::Crate::type_info());
    let after = component_layout_hash(after::Crate::type_info());
    let defaulted = component_layout_hash(defaulted::Crate::type_info());
    assert_ne!(before, LAYOUT_UNRECORDED);
    assert_eq!(before, component_layout_hash(before::Crate::type_info()));
    // A required field, and a field with a default, are both new shapes: the cook keys and
    // the payload record them.
    assert_ne!(before, after);
    assert_ne!(before, defaulted);
    assert_ne!(after, defaulted);
}

#[test]
fn an_unregistered_component_cannot_be_cooked_with_layouts() {
    let scratch = Scratch::new("unregistered");
    let runner = scratch.runner();
    let empty = TypeRegistry::new();
    let source = crates(1, |i| before::Crate { hp: i });
    assert_eq!(
        source.finish_with_layouts(&empty),
        Err(EntityPayloadError::UnregisteredType(PATH.to_string()))
    );
    assert!(matches!(
        CellEntityCooker {
            registry: &empty,
            runner: &runner,
        }
        .cook(cell(), &source),
        Err(CellCookError::Payload {
            source: EntityPayloadError::UnregisteredType(_),
            ..
        })
    ));
    // Written without layouts, nothing is checked at activation, as before.
    let unchecked = EntityPayload::parse(&source.finish().unwrap())
        .unwrap()
        .type_layouts()
        .map(|(_, layout)| layout)
        .collect::<Vec<_>>();
    assert_eq!(unchecked, vec![LAYOUT_UNRECORDED]);
}
