//! The replication registry through its public API: ids, hashes, binding, classes and the
//! exported schema (REPL-02), and RPC registration (REPL-05).

use euc_ecs::{Component, World, WorldDesc};
use euc_reflect::Reflect;
use euc_replication::{
    rpc, NetClassDesc, NetEntity, RegistryError, Replicated, ReplicationError, ReplicationRegistry,
    ReplicationRegistryBuilder, Rpc, RpcDirection, RpcRejectReason, SCHEMA_ENCODING,
};
use euc_transport::NetCodec;
use serde_json::Value;

pub mod a {
    use super::*;

    #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
    #[replicated(stream = snapshot, condition = All, priority = 1.0, max_hz = 60,
                 profile = "pawn")]
    pub struct Health {
        #[net(range = 0..=200)]
        pub value: u16,
    }
    impl Component for Health {}
}

pub mod b {
    use super::*;

    /// `a::Health` again, field for field, in another module.
    #[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
    #[replicated(stream = snapshot, condition = All, priority = 1.0, max_hz = 60,
                 profile = "pawn")]
    pub struct Health {
        #[net(range = 0..=200)]
        pub value: u16,
    }
    impl Component for Health {}
}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(condition = OwnerOnly, profile = "inventory")]
pub struct Ammo {
    #[net(range = 0..=999)]
    pub rounds: u16,
    #[net(bits = 3)]
    pub clips: u8,
}
impl Component for Ammo {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, condition = TeamOnly, priority = 0.25, max_hz = 128,
             profile = "a_b2")]
pub enum Stance {
    Idle,
    Moving(u8),
    Leaning {
        #[net(range = -45..=45)]
        degrees: i32,
        #[net(range = -1.0..=1.0, bits = 10)]
        weight: f32,
    },
}
impl Component for Stance {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(priority = 2)]
pub struct Wide {
    #[net(range = -9_000_000_000_000_000_000..=9_000_000_000_000_000_000)]
    pub v: i64,
    pub pos: f32,
}
impl Component for Wide {}

#[allow(non_camel_case_types)]
#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated]
pub struct r#loop(pub u8);
impl Component for r#loop {}

fn world() -> World {
    World::new(WorldDesc::default())
}

type Register = fn(&mut ReplicationRegistryBuilder);

/// Registers `T`, for building a list of registrations.
fn reg<T: Replicated>(builder: &mut ReplicationRegistryBuilder) {
    builder.register::<T>().unwrap();
}

/// The golden set: every codec, a struct, a tuple struct and an enum, two classes.
pub mod rpcs {
    use super::*;

    #[rpc(to_server, reliable, max_per_second = 4)]
    #[derive(NetCodec, Clone, Debug, PartialEq)]
    pub struct Reload {
        #[net(range = 0..=3)]
        pub slot: u8,
    }

    #[rpc(to_client, unreliable)]
    #[derive(NetCodec, Clone, Debug, PartialEq)]
    pub struct Hint {
        pub text_id: u16,
    }

    #[rpc(multicast, reliable)]
    #[derive(NetCodec, Clone, Debug, PartialEq)]
    pub enum Emote {
        Wave,
        Point(NetEntity),
    }

    /// The function form.
    #[rpc(to_server, unreliable, max_per_second = 30)]
    pub fn aim(#[net(range = -90..=90)] pitch: i16) -> i16 {
        pitch
    }

    /// A hand-written `Rpc`: a `ToServer` RPC with no limit, which `#[rpc]` refuses to write.
    #[derive(NetCodec, Clone, Debug, PartialEq)]
    pub struct Unlimited {
        pub v: u8,
    }
    impl Rpc for Unlimited {
        const NAME: &'static str = "registry::rpcs::Unlimited";
        const DIRECTION: RpcDirection = RpcDirection::ToServer;
        const RELIABLE: bool = true;
        const MAX_PER_SECOND: u16 = 0;
    }

    /// Hand-written with a name that is not a path.
    #[derive(NetCodec, Clone, Debug, PartialEq)]
    pub struct Bare {
        pub v: u8,
    }
    impl Rpc for Bare {
        const NAME: &'static str = "Bare";
        const DIRECTION: RpcDirection = RpcDirection::ToClient;
        const RELIABLE: bool = true;
        const MAX_PER_SECOND: u16 = 0;
    }

    /// Hand-written with `Hint`'s name.
    #[derive(NetCodec, Clone, Debug, PartialEq)]
    pub struct HintAgain {
        pub v: u8,
    }
    impl Rpc for HintAgain {
        const NAME: &'static str = <Hint as Rpc>::NAME;
        const DIRECTION: RpcDirection = RpcDirection::ToClient;
        const RELIABLE: bool = true;
        const MAX_PER_SECOND: u16 = 0;
    }
}

/// Accepts every `Reload`.
fn any_reload(
    _: euc_transport::ConnectionId,
    _: &rpcs::Reload,
    _: &World,
) -> Result<(), RpcRejectReason> {
    Ok(())
}

fn golden_rpcs(builder: &mut ReplicationRegistryBuilder) {
    builder.register_rpc::<rpcs::Emote>().unwrap();
    builder.register_rpc_validated(any_reload).unwrap();
    builder.register_rpc::<rpcs::Hint>().unwrap();
    builder
        .register_rpc_validated::<rpcs::Aim>(|_, aim: &rpcs::Aim, _: &World| {
            if aim.pitch.abs() <= 89 {
                Ok(())
            } else {
                Err(RpcRejectReason::Invalid("pitch"))
            }
        })
        .unwrap();
}

fn golden_registry(world: &mut World) -> ReplicationRegistry {
    let mut builder = ReplicationRegistry::builder();
    golden_rpcs(&mut builder);
    register_golden_components(&mut builder);
    builder.finish(world).unwrap()
}

#[test]
fn rpcs_sort_by_name_and_every_to_server_rpc_has_a_validator_and_a_limit() {
    let registry = golden_registry(&mut world());
    let names: Vec<&str> = registry.rpcs().map(|r| r.name).collect();
    assert_eq!(
        names,
        [
            "registry::rpcs::Aim",
            "registry::rpcs::Emote",
            "registry::rpcs::Hint",
            "registry::rpcs::Reload",
        ]
    );
    for (i, r) in registry.rpcs().enumerate() {
        assert_eq!(usize::from(r.id), i);
    }
    assert_eq!(registry.rpc_id::<rpcs::Aim>(), Some(0));
    assert_eq!(registry.rpc_id::<rpcs::Reload>(), Some(3));
    assert_eq!(registry.rpc_id::<rpcs::Bare>(), None);

    let mut b = ReplicationRegistry::builder();
    // A `ToServer` RPC needs a validator, and only it takes one.
    assert_eq!(
        b.register_rpc::<rpcs::Reload>(),
        Err(RegistryError::RpcNeedsValidator {
            name: "registry::rpcs::Reload"
        })
    );
    assert_eq!(
        b.register_rpc_validated(|_, _: &rpcs::Hint, _: &World| Ok(())),
        Err(RegistryError::RpcValidatorUnused {
            name: "registry::rpcs::Hint"
        })
    );
    // A hand-written `ToServer` RPC with no limit is refused, validator or not.
    assert_eq!(
        b.register_rpc_validated(|_, _: &rpcs::Unlimited, _: &World| Ok(())),
        Err(RegistryError::RpcWithoutLimit {
            name: "registry::rpcs::Unlimited"
        })
    );
    assert_eq!(
        b.register_rpc::<rpcs::Unlimited>(),
        Err(RegistryError::RpcNeedsValidator {
            name: "registry::rpcs::Unlimited"
        })
    );
    assert_eq!(
        b.register_rpc::<rpcs::Bare>(),
        Err(RegistryError::BadRpcName { name: "Bare" })
    );
    // Two RPCs with one name, and one RPC twice.
    b.register_rpc::<rpcs::Hint>().unwrap();
    assert_eq!(
        b.register_rpc::<rpcs::HintAgain>(),
        Err(RegistryError::DuplicateRpc {
            name: "registry::rpcs::Hint"
        })
    );
    assert_eq!(
        b.register_rpc::<rpcs::Hint>(),
        Err(RegistryError::DuplicateRpc {
            name: "registry::rpcs::Hint"
        })
    );
    // Nothing refused was recorded.
    assert_eq!(b.finish(&mut world()).unwrap().rpcs().len(), 1);
}

#[test]
fn the_schema_hash_moves_when_an_rpc_changes() {
    let hash = |rpcs: &dyn Fn(&mut ReplicationRegistryBuilder)| {
        let mut b = ReplicationRegistry::builder();
        register_golden_components(&mut b);
        rpcs(&mut b);
        b.finish(&mut world()).unwrap().schema_hash()
    };
    let base = golden_registry(&mut world()).schema_hash();
    assert_eq!(hash(&golden_rpcs), base);
    // Registration order and validators are not hashed.
    let reordered = hash(&|b| {
        b.register_rpc::<rpcs::Hint>().unwrap();
        b.register_rpc_validated(|_, _: &rpcs::Aim, _: &World| Ok(()))
            .unwrap();
        b.register_rpc_validated(|_, _: &rpcs::Reload, _: &World| {
            Err(RpcRejectReason::Invalid("never"))
        })
        .unwrap();
        b.register_rpc::<rpcs::Emote>().unwrap();
    });
    assert_eq!(reordered, base);
    // `HintAgain` has `Hint`'s name, another reliability and another codec.
    let changed = hash(&|b| {
        b.register_rpc::<rpcs::HintAgain>().unwrap();
        b.register_rpc_validated(any_reload).unwrap();
        b.register_rpc_validated(|_, _: &rpcs::Aim, _: &World| Ok(()))
            .unwrap();
        b.register_rpc::<rpcs::Emote>().unwrap();
    });
    let missing = hash(&|b| {
        b.register_rpc_validated(any_reload).unwrap();
        b.register_rpc_validated(|_, _: &rpcs::Aim, _: &World| Ok(()))
            .unwrap();
        b.register_rpc::<rpcs::Emote>().unwrap();
    });
    let none = hash(&|_| {});
    let all = [base, changed, missing, none];
    for i in 0..all.len() {
        for j in i + 1..all.len() {
            assert_ne!(all[i], all[j], "{i} and {j}");
        }
    }
}

fn register_golden_components(builder: &mut ReplicationRegistryBuilder) {
    builder.register::<Stance>().unwrap();
    builder.register::<a::Health>().unwrap();
    builder.register::<Ammo>().unwrap();
    builder.register::<Wide>().unwrap();
    builder.register::<r#loop>().unwrap();
    builder
        .register_class(NetClassDesc::new("vehicle", 400.0).with_rates(2.0, 30.0))
        .unwrap();
    builder
        .register_class(
            NetClassDesc::new("pawn", 150.0)
                .with_base_priority(1.5)
                .with_dormancy_after_s(0.0)
                .with_always_relevant_to_owner(true),
        )
        .unwrap();
}

#[test]
fn name_is_the_module_path() {
    assert_eq!(
        <a::Health as Replicated>::NAME,
        concat!(module_path!(), "::a::Health")
    );
    assert_eq!(
        <Ammo as Replicated>::NAME,
        concat!(module_path!(), "::Ammo")
    );
    assert_eq!(
        <r#loop as Replicated>::NAME,
        concat!(module_path!(), "::loop")
    );
    assert_eq!(<r#loop as Reflect>::type_info().name, "r#loop");
}

#[test]
fn ids_are_sorted_by_name() {
    let regs: [(Register, &str); 4] = [
        (reg::<a::Health>, <a::Health as Replicated>::NAME),
        (reg::<Ammo>, <Ammo as Replicated>::NAME),
        (reg::<Stance>, <Stance as Replicated>::NAME),
        (reg::<r#loop>, <r#loop as Replicated>::NAME),
    ];
    let classes = ["prop", "pawn", "vehicle", "projectile"];
    let mut expected_names: Vec<&str> = regs.iter().map(|(_, n)| *n).collect();
    expected_names.sort_unstable();
    let mut expected_classes = classes;
    expected_classes.sort_unstable();

    let mut seen = None;
    // Every order of four types, with the classes in the reverse order.
    let mut order = [0usize, 1, 2, 3];
    for _ in 0..24 {
        let mut builder = ReplicationRegistry::builder();
        for &i in &order {
            regs[i].0(&mut builder);
        }
        for &i in order.iter().rev() {
            builder
                .register_class(NetClassDesc::new(classes[i], 50.0))
                .unwrap();
        }
        let registry = builder.finish(&mut world()).unwrap();
        let names: Vec<&str> = registry.components().map(|c| c.name).collect();
        assert_eq!(names, expected_names, "{order:?}");
        for (index, c) in registry.components().enumerate() {
            assert_eq!(usize::from(c.net_id.index()), index);
        }
        let class_names: Vec<&str> = registry.classes().map(|(_, c)| c.name.as_str()).collect();
        assert_eq!(class_names, expected_classes, "{order:?}");
        let ids = (
            registry.net_id::<a::Health>(),
            registry.net_id::<Ammo>(),
            registry.net_id::<Stance>(),
            registry.net_id::<r#loop>(),
            registry.class("pawn"),
            registry.class("vehicle"),
        );
        let now = (ids, registry.schema_hash(), registry.class_table_hash());
        match &seen {
            None => seen = Some(now),
            Some(first) => assert_eq!(&now, first, "{order:?}"),
        }
        next_permutation(&mut order);
    }
}

/// Lexicographic next permutation; wraps to the first after the last.
fn next_permutation(v: &mut [usize]) {
    let Some(i) = (1..v.len()).rev().find(|&i| v[i - 1] < v[i]) else {
        v.reverse();
        return;
    };
    let j = (i..v.len()).rev().find(|&j| v[j] > v[i - 1]).unwrap_or(i);
    v.swap(i - 1, j);
    v[i..].reverse();
}

#[test]
fn one_bare_name_in_two_modules() {
    let mut builder = ReplicationRegistry::builder();
    builder.register::<b::Health>().unwrap();
    builder.register::<a::Health>().unwrap();
    let registry = builder.finish(&mut world()).unwrap();
    let a = registry.net_id::<a::Health>().unwrap();
    let b = registry.net_id::<b::Health>().unwrap();
    assert_ne!(a, b);
    assert!(a < b, "`..::a::Health` sorts first");
    assert_eq!(
        registry.component(a).unwrap().name,
        <a::Health as Replicated>::NAME
    );
    assert_eq!(
        registry.component(b).unwrap().name,
        <b::Health as Replicated>::NAME
    );
    assert_eq!(registry.component(a).unwrap().type_info.name, "Health");

    // The same shape under another name is another schema.
    let only = |r: fn(&mut ReplicationRegistryBuilder)| {
        let mut builder = ReplicationRegistry::builder();
        r(&mut builder);
        builder.finish(&mut world()).unwrap().schema_hash()
    };
    assert_ne!(only(reg::<a::Health>), only(reg::<b::Health>));
}

/// ECS-22: `register_reflect` and replication's `bind` name a type by one path, so either order
/// gives one id and one name.
#[test]
fn register_reflect_then_bind() {
    let mut world = world();
    world.register_reflect::<a::Health>();
    let id = world.component_id_of::<a::Health>().unwrap();
    let mut builder = ReplicationRegistry::builder();
    builder.register::<a::Health>().unwrap();
    let registry = builder.finish(&mut world).unwrap();
    let entry = registry
        .component(registry.net_id::<a::Health>().unwrap())
        .unwrap();
    assert_eq!(entry.component, id);
    assert_eq!(
        world.component_name(id),
        Some(<a::Health as Replicated>::NAME)
    );
    assert_eq!(
        world.reflected_path("Health"),
        Ok(<a::Health as Replicated>::NAME)
    );
}

#[test]
fn bind_then_register_reflect() {
    let mut world = world();
    let mut builder = ReplicationRegistry::builder();
    builder.register::<a::Health>().unwrap();
    let registry = builder.finish(&mut world).unwrap();
    let bound = registry
        .component(registry.net_id::<a::Health>().unwrap())
        .unwrap()
        .component;
    // No panic, the same id, and now readable and snapshotted by path.
    world.register_reflect::<a::Health>();
    assert_eq!(world.component_id_of::<a::Health>(), Some(bound));
    assert_eq!(
        world.component_name(bound),
        Some(<a::Health as Replicated>::NAME)
    );
    let e = world.spawn();
    world.insert(e, a::Health { value: 9 }).unwrap();
    assert_eq!(
        world.get_value(e, <a::Health as Replicated>::NAME),
        Ok(Some(a::Health { value: 9 }.to_value()))
    );
    let text = world.snapshot_ron().unwrap();
    assert!(
        text.contains(&format!("\"{}\"", <a::Health as Replicated>::NAME)),
        "{text}"
    );
}

#[test]
fn two_modules_health_in_one_world() {
    let mut world = world();
    world.register_reflect::<a::Health>();
    world.register_reflect::<b::Health>();
    let mut builder = ReplicationRegistry::builder();
    builder.register::<b::Health>().unwrap();
    builder.register::<a::Health>().unwrap();
    let registry = builder.finish(&mut world).unwrap();
    let (na, nb) = (
        <a::Health as Replicated>::NAME,
        <b::Health as Replicated>::NAME,
    );
    let ca = registry
        .component(registry.net_id::<a::Health>().unwrap())
        .unwrap()
        .component;
    let cb = registry
        .component(registry.net_id::<b::Health>().unwrap())
        .unwrap()
        .component;
    assert_ne!(ca, cb);
    assert_eq!(world.component_name(ca), Some(na));
    assert_eq!(world.component_name(cb), Some(nb));
    assert_eq!(world.reflected_path(na), Ok(na));
    assert_eq!(world.reflected_path(nb), Ok(nb));
    assert!(matches!(
        world.reflected_path("Health"),
        Err(euc_ecs::EcsError::AmbiguousName { candidates, .. }) if candidates == [na, nb]
    ));
}

#[test]
fn registering_a_type_twice_does_nothing() {
    let mut once = ReplicationRegistry::builder();
    once.register::<Ammo>().unwrap();
    let once = once.finish(&mut world()).unwrap();

    let mut twice = ReplicationRegistry::builder();
    twice.register::<Ammo>().unwrap();
    twice.register::<Ammo>().unwrap();
    let twice = twice.finish(&mut world()).unwrap();
    assert_eq!(twice.components().len(), 1);
    assert_eq!(twice.schema_hash(), once.schema_hash());
}

#[test]
fn the_two_hashes_are_domain_separated() {
    let empty = ReplicationRegistry::builder().finish(&mut world()).unwrap();
    assert_ne!(empty.schema_hash(), empty.class_table_hash());
    assert_eq!(empty.components().len(), 0);
    assert_eq!(empty.classes().len(), 0);
}

#[test]
fn finish_binds_in_any_world() {
    #[derive(Clone, Debug)]
    struct Local(#[allow(dead_code)] u32);
    impl Component for Local {}

    let mut first = world();
    let mut second = world();
    second.register_component::<Local>("Local", false);
    let in_first = golden_registry(&mut first);
    let in_second = golden_registry(&mut second);

    assert_eq!(in_first.schema_hash(), in_second.schema_hash());
    assert_eq!(in_first.class_table_hash(), in_second.class_table_hash());
    for (x, y) in in_first.components().zip(in_second.components()) {
        assert_eq!(x.net_id, y.net_id);
        assert_ne!(x.component, y.component, "{}", x.name);
        assert_eq!(in_first.net_id_of(x.component), Some(x.net_id));
        assert_eq!(in_second.net_id_of(y.component), Some(y.net_id));
        assert_eq!(first.component_name(x.component), Some(x.name));
    }
    let local = second.register_component::<Local>("Local", false);
    assert_eq!(in_second.net_id_of(local), None);
    assert_eq!(in_second.net_id_of(euc_ecs::ComponentId(999)), None);
}

#[test]
fn finish_keeps_existing_storage() {
    let mut world = world();
    let sparse = world.register_component::<Ammo>("Ammo", true);
    let mut builder = ReplicationRegistry::builder();
    builder.register::<Ammo>().unwrap();
    builder.register::<a::Health>().unwrap();
    let registry = builder.finish(&mut world).unwrap();
    let ammo = registry
        .component(registry.net_id::<Ammo>().unwrap())
        .unwrap();
    assert_eq!(ammo.component, sparse);
    assert!(world.component_is_sparse(sparse));
    let health = registry
        .component(registry.net_id::<a::Health>().unwrap())
        .unwrap();
    assert!(!world.component_is_sparse(health.component));
}

#[test]
fn lookups() {
    let registry = golden_registry(&mut world());
    let id = registry.net_id::<Ammo>().unwrap();
    let ammo = registry.component(id).unwrap();
    assert_eq!(ammo.net_id, id);
    assert_eq!(ammo.desc, <Ammo as Replicated>::DESC);
    assert_eq!(ammo.max_bits, <Ammo as NetCodec>::MAX_BITS);
    assert_eq!(ammo.max_delta_bits, <Ammo as NetCodec>::MAX_DELTA_BITS);
    assert!(std::ptr::eq(ammo.type_info, <Ammo as Reflect>::type_info()));
    assert_eq!(registry.net_id::<b::Health>(), None);

    let pawn = registry.class("pawn").unwrap();
    assert_eq!(registry.class_desc(pawn).unwrap().name, "pawn");
    assert_eq!(registry.class_desc(pawn).unwrap().base_priority, 1.5);
    assert_eq!(registry.class("tank"), None);
    let all: Vec<_> = registry
        .classes()
        .map(|(id, c)| (id, c.name.clone()))
        .collect();
    assert_eq!(all[0], (pawn, "pawn".to_string()));
    assert_eq!(all[1].1, "vehicle");
}

#[test]
fn check_remote() {
    let registry = golden_registry(&mut world());
    let (schema, classes) = (registry.schema_hash(), registry.class_table_hash());
    registry.check_remote(schema, classes).unwrap();
    match registry.check_remote(schema ^ 1, classes) {
        Err(ReplicationError::SchemaMismatch { local, remote }) => {
            assert_eq!((local, remote), (schema, schema ^ 1));
        }
        other => panic!("{other:?}"),
    }
    let err = registry.check_remote(schema, classes ^ 2).unwrap_err();
    match &err {
        ReplicationError::ClassTableMismatch { local, remote } => {
            assert_eq!((*local, *remote), (classes, classes ^ 2));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        err.to_string(),
        format!(
            "replication class table mismatch (local {classes:#x}, remote {:#x})",
            classes ^ 2
        )
    );
}

#[test]
fn class_validation() {
    let refused = |class: NetClassDesc| {
        let mut builder = ReplicationRegistry::builder();
        match builder.register_class(class) {
            Err(RegistryError::BadClass { name, reason }) => (name, reason),
            other => panic!("{other:?}"),
        }
    };
    let pawn = || NetClassDesc::new("pawn", 100.0);
    for bad in [f32::NAN, f32::INFINITY, 0.0, -0.0, -1.0] {
        let (_, reason) = refused(NetClassDesc::new("pawn", bad));
        assert!(reason.contains("relevancy_radius_m"), "{bad}");
        let (_, reason) = refused(pawn().with_base_priority(bad));
        assert!(reason.contains("base_priority"), "{bad}");
        let (_, reason) = refused(pawn().with_rates(bad, 60.0));
        assert!(reason.contains("min_hz"), "{bad}");
        let (_, reason) = refused(pawn().with_rates(1.0, bad));
        assert!(reason.contains("max_hz"), "{bad}");
    }
    assert_eq!(
        refused(pawn().with_rates(1.0, 129.0)).1,
        "`max_hz` is at most 128"
    );
    assert_eq!(
        refused(pawn().with_rates(30.0, 20.0)).1,
        "`min_hz` is above `max_hz`"
    );
    for bad in [-0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let (_, reason) = refused(pawn().with_dormancy_after_s(bad));
        assert!(reason.contains("dormancy_after_s"), "{bad}");
    }
    let too_long = "a".repeat(33);
    for bad in [
        "", "Pawn", "1pawn", "_pawn", "pa-wn", "pa wn", "päwn", &too_long,
    ] {
        let (name, reason) = refused(NetClassDesc::new(bad, 100.0));
        assert_eq!(name, bad);
        assert!(reason.contains("[a-z]"), "{bad}");
    }

    // The edges that pass.
    let mut builder = ReplicationRegistry::builder();
    builder
        .register_class(
            NetClassDesc::new("a".repeat(32), f32::MIN_POSITIVE)
                .with_rates(128.0, 128.0)
                .with_dormancy_after_s(0.0),
        )
        .unwrap();
    builder
        .register_class(NetClassDesc::new("p2_x", 1.0))
        .unwrap();
    assert_eq!(
        builder.register_class(NetClassDesc::new("p2_x", 2.0)),
        Err(RegistryError::DuplicateClass {
            name: "p2_x".to_string()
        })
    );
}

#[test]
fn export_writes_hashes_as_hex_strings() {
    let registry = golden_registry(&mut world());
    let schema = registry.export_schema();
    assert_eq!(
        schema["schema_hash"],
        Value::from(format!("{:#018x}", registry.schema_hash()))
    );
    assert_eq!(
        schema["class_table_hash"],
        Value::from(format!("{:#018x}", registry.class_table_hash()))
    );
    for key in ["schema_hash", "class_table_hash"] {
        let text = schema[key].as_str().unwrap();
        assert_eq!(text.len(), 18, "{text}");
        assert!(text.starts_with("0x"));
    }
    assert_eq!(schema["encoding"], Value::from(SCHEMA_ENCODING));
}

/// The encoding version and both hashes of the golden set. Changing any of them is a protocol
/// change: bump `SCHEMA_ENCODING` when the encoding changes, and bless the golden file.
/// REPL-25 moved the encoding to 3 (the `owner_exact` flag and exact codec sizes); before it,
/// 2 with `0x5f4d_4646_54a5_c365` and `0x9616_7566_35c0_7350`.
const GOLDEN_ENCODING: u16 = 3;
const GOLDEN_SCHEMA_HASH: u64 = 0x3bda_25d9_3992_b33c;
const GOLDEN_CLASS_TABLE_HASH: u64 = 0x52df_c90e_9dd3_c74d;

/// Compares parsed JSON, whose objects compare without order. `EUC_BLESS=1` rewrites the file.
#[test]
fn schema_golden() {
    let registry = golden_registry(&mut world());
    let actual = registry.export_schema();
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/repl_schema.json");
    if std::env::var_os("EUC_BLESS").is_some_and(|v| v == "1") {
        let text = serde_json::to_string_pretty(&actual).unwrap() + "\n";
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        println!(
            "blessed; schema_hash {:#018x}, class_table_hash {:#018x}",
            registry.schema_hash(),
            registry.class_table_hash()
        );
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let golden: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, golden, "run with EUC_BLESS=1 to bless");
    assert_eq!(SCHEMA_ENCODING, GOLDEN_ENCODING);
    assert_eq!(
        (registry.schema_hash(), registry.class_table_hash()),
        (GOLDEN_SCHEMA_HASH, GOLDEN_CLASS_TABLE_HASH),
        "schema_hash {:#018x}, class_table_hash {:#018x}",
        registry.schema_hash(),
        registry.class_table_hash()
    );
}
