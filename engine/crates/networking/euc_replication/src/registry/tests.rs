//! The erased codec functions, which are crate-private (REPL-03 sends with them).

use euc_ecs::{Component, World, WorldDesc};
use euc_reflect::Reflect;
use euc_transport::{BitReader, BitWriter, NetCodec};

use super::*;
use crate::Replicated;

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, condition = OwnerOnly)]
pub struct Badge {
    #[net(range = 0..=999)]
    pub rank: u16,
    pub team: u8,
}
/// Immutable: the erased functions must not need `get_mut`.
impl Component for Badge {
    const MUTABLE: bool = false;
}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated]
pub enum Stance {
    Standing,
    Crouched {
        #[net(range = -10..=10)]
        lean: i32,
    },
    Prone(u16),
}
impl Component for Stance {}

fn registry(world: &mut World) -> ReplicationRegistry {
    let mut builder = ReplicationRegistry::builder();
    builder.register::<Badge>().unwrap();
    builder.register::<Stance>().unwrap();
    builder.finish(world).unwrap()
}

fn entry<T: Replicated>(registry: &ReplicationRegistry) -> &RegisteredComponent {
    registry.component(registry.net_id::<T>().unwrap()).unwrap()
}

/// Encodes `T` from `entity` in `from` and inserts it on a fresh entity in `to`.
fn copy<T: Replicated>(
    from: (&World, &ReplicationRegistry),
    entity: Entity,
    to: (&mut World, &ReplicationRegistry),
) -> Option<Entity> {
    let mut buf = [0u8; 64];
    let mut w = BitWriter::new(&mut buf);
    if !(entry::<T>(from.1).encode[0])(from.0, entity, &mut w).unwrap() {
        return None;
    }
    let used = w.finish();
    let target = to.0.spawn();
    let mut r = BitReader::new(&buf[..used]);
    (entry::<T>(to.1).decode_insert[0])(to.0, target, &mut r).unwrap();
    Some(target)
}

#[test]
fn erased_codec_round_trips() {
    let mut server = World::new(WorldDesc::default());
    let mut client = World::new(WorldDesc::default());
    let server_reg = registry(&mut server);
    let client_reg = registry(&mut client);

    let e = server.spawn();
    let badge = Badge { rank: 731, team: 3 };
    server.insert(e, badge.clone()).unwrap();
    let copied = copy::<Badge>((&server, &server_reg), e, (&mut client, &client_reg)).unwrap();
    assert_eq!(client.get::<Badge>(copied), Some(&badge));

    for stance in [
        Stance::Standing,
        Stance::Crouched { lean: -7 },
        Stance::Prone(65_000),
    ] {
        server.insert(e, stance.clone()).unwrap();
        let copied = copy::<Stance>((&server, &server_reg), e, (&mut client, &client_reg)).unwrap();
        assert_eq!(client.get::<Stance>(copied), Some(&stance));
    }

    // An entity without the component writes nothing and says so.
    let bare = server.spawn();
    let mut buf = [0u8; 8];
    let mut w = BitWriter::new(&mut buf);
    assert!(!(entry::<Badge>(&server_reg).encode[0])(&server, bare, &mut w).unwrap());
    assert_eq!(w.bits_written(), 0);
}

#[test]
fn decode_insert_refuses_dead_entities() {
    let mut world = World::new(WorldDesc::default());
    let reg = registry(&mut world);
    let e = world.spawn();
    world.despawn(e).unwrap();
    let buf = [0u8; 8];
    let mut r = BitReader::new(&buf);
    let result = (entry::<Badge>(&reg).decode_insert[0])(&mut world, e, &mut r);
    assert!(
        matches!(result, Err(ReplicationError::World(_))),
        "{result:?}"
    );
}

#[test]
fn decode_insert_refuses_bad_bits() {
    let mut world = World::new(WorldDesc::default());
    let reg = registry(&mut world);
    let e = world.spawn();

    // Truncated: every prefix shorter than a whole value.
    let mut buf = [0u8; 16];
    let mut w = BitWriter::new(&mut buf);
    Badge {
        rank: 999,
        team: 255,
    }
    .encode(&mut w)
    .unwrap();
    let bits = w.bits_written();
    let used = w.finish();
    for cut in 0..used {
        if (cut as u64) * 8 >= bits {
            break;
        }
        let mut r = BitReader::new(&buf[..cut]);
        let result = (entry::<Badge>(&reg).decode_insert[0])(&mut world, e, &mut r);
        assert!(
            matches!(result, Err(ReplicationError::Decode(_))),
            "{cut}: {result:?}"
        );
    }

    // Seeded random input never panics; whatever decodes is in range.
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..10_000 {
        let len = (next() % 6) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        for decode in [
            entry::<Badge>(&reg).decode_insert[0],
            entry::<Stance>(&reg).decode_insert[0],
        ] {
            let mut r = BitReader::new(&bytes);
            let _ = decode(&mut world, e, &mut r);
        }
        if let Some(badge) = world.get::<Badge>(e) {
            assert!(badge.rank <= 999, "{badge:?}");
        }
        if let Some(Stance::Crouched { lean }) = world.get::<Stance>(e) {
            assert!((-10..=10).contains(lean), "{lean}");
        }
    }
}

// Hand-written `Replicated` impls. Each wraps a derived shape: its `TypeInfo` is the shape's with
// another name and attributes, and its `NetCodec` delegates to the shape's, `NET_PLAN` included
// unless the test replaces it.

mod shapes {
    use super::*;

    #[derive(Reflect, NetCodec, Clone, Debug, PartialEq)]
    pub struct A {
        #[net(range = 0..=100)]
        pub v: u16,
    }

    /// `A` with a range of the same width.
    #[derive(Reflect, NetCodec, Clone, Debug, PartialEq)]
    pub struct Shifted {
        #[net(range = 1..=101)]
        pub v: u16,
    }

    /// `A` with its field renamed.
    #[derive(Reflect, NetCodec, Clone, Debug, PartialEq)]
    pub struct Renamed {
        #[net(range = 0..=100)]
        pub w: u16,
    }

    /// `A` with another field type and no keys.
    #[derive(Reflect, NetCodec, Clone, Debug, PartialEq)]
    pub struct Wider {
        pub v: u32,
    }

    /// An entity reference beside a value (REPL-38).
    #[derive(Reflect, NetCodec, Clone, Debug, PartialEq)]
    pub struct Pointer {
        pub v: u16,
        pub at: crate::NetEntity,
    }

    /// The reference one level down.
    #[derive(Reflect, NetCodec, Clone, Debug, PartialEq)]
    pub struct Holds {
        pub inner: Pointer,
    }
}

use euc_reflect::{Attr, FromReflect, ReflectError, Value};

const MARKER: Attr = Attr {
    key: "replicated",
    value: None,
};

macro_rules! hand_written {
    (
        $ty:ident: $shape:ty, name = $name:expr, info = $info:expr, attrs = $attrs:expr,
        desc = $desc:expr $(, plan = $plan:expr)? $(, path = $path:expr)?
        $(, refs = $refs:expr)? $(,)?
    ) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct $ty(pub $shape);

        impl Component for $ty {}

        impl Reflect for $ty {
            fn type_name(&self) -> &'static str {
                $info
            }

            fn to_value(&self) -> Value {
                self.0.to_value()
            }


            fn type_info() -> &'static TypeInfo {
                static INFO: std::sync::OnceLock<TypeInfo> = std::sync::OnceLock::new();
                INFO.get_or_init(|| {
                    let shape = <$shape as Reflect>::type_info();
                    TypeInfo::leaf($info, shape.kind)
                        .with_path(hand_written!(@path $name $(, $path)?))
                        .with_fields(shape.fields)
                        .with_variants(shape.variants)
                        .with_attrs($attrs)
                })
            }
        }

        impl FromReflect for $ty {
            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                <$shape>::from_value(value).map(Self)
            }
        }

        impl euc_transport::EntityRefs for $ty {
            const ENTITY_REFS: bool = hand_written!(@refs $shape $(, $refs)?);
            fn map_entity_refs(&mut self, f: &mut dyn FnMut(&mut u32)) {
                euc_transport::EntityRefs::map_entity_refs(&mut self.0, f);
            }
        }

        impl NetCodec for $ty {
            const MAX_BITS: u32 = <$shape as NetCodec>::MAX_BITS;
            const NET_PLAN: Option<&'static euc_transport::NetPlan> =
                hand_written!(@plan $shape $(, $plan)?);

            fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), euc_transport::BitError> {
                self.0.encode(w)
            }

            fn decode(r: &mut BitReader<'_>) -> Result<Self, euc_transport::BitError> {
                <$shape>::decode(r).map(Self)
            }
        }

        impl Replicated for $ty {
            const NAME: &'static str = $name;
            const DESC: ReplicatedDesc = $desc;
        }
    };
    (@plan $shape:ty) => { <$shape as NetCodec>::NET_PLAN };
    (@refs $shape:ty) => { <$shape as euc_transport::EntityRefs>::ENTITY_REFS };
    (@refs $shape:ty, $refs:expr) => { $refs };
    (@plan $shape:ty, $plan:expr) => { $plan };
    // `TypeInfo::path` is `NAME` unless a test says otherwise.
    (@path $name:expr) => { $name };
    (@path $name:expr, $path:expr) => { $path };
}

const D: ReplicatedDesc = ReplicatedDesc::DEFAULT;

hand_written!(Base: shapes::A, name = "game::Comp", info = "Comp", attrs = &[MARKER], desc = D);
hand_written!(Moved: shapes::A, name = "game::moved::Comp", info = "Comp", attrs = &[MARKER],
    desc = D);
hand_written!(EventStream: shapes::A, name = "game::Comp", info = "Comp",
    attrs = &[MARKER, Attr { key: "replicated.stream", value: Some("event") }],
    desc = D.with_stream(StreamKind::Event));
hand_written!(OwnerOnly: shapes::A, name = "game::Comp", info = "Comp",
    attrs = &[MARKER, Attr { key: "replicated.condition", value: Some("OwnerOnly") }],
    desc = D.with_condition(ReplicationCondition::OwnerOnly));
hand_written!(Priority: shapes::A, name = "game::Comp", info = "Comp",
    attrs = &[MARKER, Attr { key: "replicated.priority", value: Some("2.5") }],
    desc = D.with_priority(2.5));
hand_written!(Capped: shapes::A, name = "game::Comp", info = "Comp",
    attrs = &[MARKER, Attr { key: "replicated.max_hz", value: Some("30") }],
    desc = D.with_max_hz(30));
hand_written!(Profiled: shapes::A, name = "game::Comp", info = "Comp",
    attrs = &[MARKER, Attr { key: "replicated.profile", value: Some("pawn") }],
    desc = D.with_profile("pawn"));
hand_written!(Shifted: shapes::Shifted, name = "game::Comp", info = "Comp", attrs = &[MARKER],
    desc = D);
hand_written!(Renamed: shapes::Renamed, name = "game::Comp", info = "Comp", attrs = &[MARKER],
    desc = D);
hand_written!(Wider: shapes::Wider, name = "game::Comp", info = "Comp", attrs = &[MARKER],
    desc = D);

fn hash_of<T: Replicated>() -> (u64, u64) {
    let mut builder = ReplicationRegistry::builder();
    builder.register::<T>().unwrap();
    let registry = builder
        .finish(&mut World::new(WorldDesc::default()))
        .unwrap();
    (registry.schema_hash(), registry.class_table_hash())
}

fn class_hash(class: NetClassDesc) -> (u64, u64) {
    let mut builder = ReplicationRegistry::builder();
    builder.register_class(class).unwrap();
    let registry = builder
        .finish(&mut World::new(WorldDesc::default()))
        .unwrap();
    (registry.schema_hash(), registry.class_table_hash())
}

#[test]
fn the_hash_moves_when_anything_does() {
    let (base, classes) = hash_of::<Base>();
    let moved = [
        ("NAME", hash_of::<Moved>()),
        ("stream", hash_of::<EventStream>()),
        ("condition", hash_of::<OwnerOnly>()),
        ("priority", hash_of::<Priority>()),
        ("max_hz", hash_of::<Capped>()),
        ("profile", hash_of::<Profiled>()),
        ("a range of the same width", hash_of::<Shifted>()),
        ("a field type", hash_of::<Wider>()),
    ];
    for (what, (schema, class_table)) in moved {
        assert_ne!(schema, base, "{what}");
        assert_eq!(class_table, classes, "{what} moved the class table hash");
    }
    let mut all: Vec<u64> = moved.iter().map(|(_, (s, _))| *s).collect();
    all.push(base);
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), moved.len() + 1, "two changes gave one hash");

    // A field rename does not change the wire, so it does not move the hash.
    assert_eq!(hash_of::<Renamed>().0, base);

    // Adding a type moves it.
    let mut builder = ReplicationRegistry::builder();
    builder.register::<Base>().unwrap();
    builder.register::<Badge>().unwrap();
    let both = builder
        .finish(&mut World::new(WorldDesc::default()))
        .unwrap();
    assert_ne!(both.schema_hash(), base);

    // Every class field moves the class table hash, and only it.
    let pawn = || NetClassDesc::new("pawn", 100.0);
    let (schema, class_base) = class_hash(pawn());
    let changed = [
        ("name", class_hash(NetClassDesc::new("vehicle", 100.0))),
        (
            "relevancy_radius_m",
            class_hash(NetClassDesc::new("pawn", 101.0)),
        ),
        ("base_priority", class_hash(pawn().with_base_priority(2.0))),
        ("min_hz", class_hash(pawn().with_rates(2.0, 60.0))),
        ("max_hz", class_hash(pawn().with_rates(1.0, 30.0))),
        (
            "dormancy_after_s",
            class_hash(pawn().with_dormancy_after_s(0.0)),
        ),
        (
            "always_relevant_to_owner",
            class_hash(pawn().with_always_relevant_to_owner(false)),
        ),
    ];
    for (what, (s, c)) in changed {
        assert_ne!(c, class_base, "{what}");
        assert_eq!(s, schema, "{what} moved the schema hash");
    }
}

hand_written!(NoMarker: shapes::A, name = "game::NoMarker", info = "NoMarker", attrs = &[],
    desc = D);
hand_written!(MarkerLate: shapes::A, name = "game::MarkerLate", info = "MarkerLate",
    attrs = &[Attr { key: "replicated.max_hz", value: Some("30") }, MARKER],
    desc = D.with_max_hz(30));
hand_written!(StreamDiffers: shapes::A, name = "game::StreamDiffers", info = "StreamDiffers",
    attrs = &[MARKER], desc = D.with_stream(StreamKind::Event));
hand_written!(ConditionDiffers: shapes::A, name = "game::ConditionDiffers",
    info = "ConditionDiffers", attrs = &[MARKER],
    desc = D.with_condition(ReplicationCondition::TeamOnly));
hand_written!(PriorityDiffers: shapes::A, name = "game::PriorityDiffers",
    info = "PriorityDiffers",
    attrs = &[MARKER, Attr { key: "replicated.priority", value: Some("2") }],
    desc = D.with_priority(2.5));
hand_written!(NanPriority: shapes::A, name = "game::NanPriority", info = "NanPriority",
    attrs = &[MARKER], desc = D.with_priority(f32::NAN));
hand_written!(TooFast: shapes::A, name = "game::TooFast", info = "TooFast",
    attrs = &[MARKER], desc = D.with_max_hz(0));
hand_written!(TooFastKeys: shapes::A, name = "game::TooFastKeys", info = "TooFastKeys",
    attrs = &[MARKER, Attr { key: "replicated.max_hz", value: Some("200") }],
    desc = D.with_max_hz(200));
hand_written!(ProfileDiffers: shapes::A, name = "game::ProfileDiffers", info = "ProfileDiffers",
    attrs = &[MARKER, Attr { key: "replicated.profile", value: Some("pawn") }],
    desc = D.with_profile("vehicle"));
hand_written!(BadProfile: shapes::A, name = "game::BadProfile", info = "BadProfile",
    attrs = &[MARKER], desc = D.with_profile("Not A Profile"));
hand_written!(UnknownKey: shapes::A, name = "game::UnknownKey", info = "UnknownKey",
    attrs = &[MARKER, Attr { key: "replicated.rate", value: Some("1") }], desc = D);
hand_written!(Custom: shapes::A, name = "game::Custom", info = "Custom", attrs = &[MARKER],
    desc = D.with_condition(ReplicationCondition::Custom(crate::ConditionId(1))));

fn refusal<T: Replicated>() -> RegistryError {
    ReplicationRegistry::builder().register::<T>().unwrap_err()
}

#[test]
fn register_refuses_a_disagreeing_impl() {
    assert_eq!(
        refusal::<NoMarker>(),
        RegistryError::NotReplicated {
            name: "game::NoMarker"
        }
    );
    assert_eq!(
        refusal::<MarkerLate>(),
        RegistryError::NotReplicated {
            name: "game::MarkerLate"
        }
    );
    let mismatch = |name, field| RegistryError::DescMismatch { name, field };
    assert_eq!(
        refusal::<StreamDiffers>(),
        mismatch("game::StreamDiffers", "stream")
    );
    assert_eq!(
        refusal::<ConditionDiffers>(),
        mismatch("game::ConditionDiffers", "condition")
    );
    assert_eq!(
        refusal::<PriorityDiffers>(),
        mismatch("game::PriorityDiffers", "priority")
    );
    // Out of range: no parse can give these, so `DESC` cannot equal one (N1).
    assert_eq!(
        refusal::<NanPriority>(),
        mismatch("game::NanPriority", "priority")
    );
    assert_eq!(refusal::<TooFast>(), mismatch("game::TooFast", "max_hz"));
    assert!(matches!(
        refusal::<TooFastKeys>(),
        RegistryError::Attr {
            name: "game::TooFastKeys",
            error: AttrError::BadValue { key: "max_hz", .. }
        }
    ));
    assert_eq!(
        refusal::<ProfileDiffers>(),
        mismatch("game::ProfileDiffers", "profile")
    );
    assert_eq!(
        refusal::<BadProfile>(),
        mismatch("game::BadProfile", "profile")
    );
    assert!(matches!(
        refusal::<UnknownKey>(),
        RegistryError::Attr {
            name: "game::UnknownKey",
            error: AttrError::UnknownKey { .. }
        }
    ));
    let custom = refusal::<Custom>();
    assert_eq!(
        custom,
        RegistryError::CustomCondition {
            name: "game::Custom"
        }
    );
    assert!(custom.to_string().contains("REPL-17"), "{custom}");
}

hand_written!(NoPlan: shapes::A, name = "game::NoPlan", info = "NoPlan", attrs = &[MARKER],
    desc = D, plan = None);
hand_written!(WrongPlan: shapes::A, name = "game::WrongPlan", info = "WrongPlan",
    attrs = &[MARKER], desc = D, plan = <shapes::Shifted as NetCodec>::NET_PLAN);

#[test]
fn codec_plan_mismatch_is_refused() {
    assert!(matches!(
        refusal::<NoPlan>(),
        RegistryError::Codec {
            name: "game::NoPlan",
            error: CodecError::NoPlan { .. }
        }
    ));
    assert!(matches!(
        refusal::<WrongPlan>(),
        RegistryError::Codec {
            name: "game::WrongPlan",
            error: CodecError::Mismatch { .. }
        }
    ));
}

mod copies {
    use super::*;

    hand_written!(Base: shapes::A, name = "game::Comp", info = "Comp", attrs = &[MARKER],
        desc = D);
}

hand_written!(WrongLast: shapes::A, name = "game::Other", info = "Comp", attrs = &[MARKER],
    desc = D, path = "game::Comp");
// ECS-22: a hand-written `NAME` must equal the reflected path, not just end in the name.
hand_written!(OtherModule: shapes::A, name = "game::a::Comp", info = "Comp", attrs = &[MARKER],
    desc = D, path = "game::b::Comp");
hand_written!(Empty: shapes::A, name = "", info = "Comp", attrs = &[MARKER], desc = D);
hand_written!(EmptySegment: shapes::A, name = "game::::Comp", info = "Comp", attrs = &[MARKER],
    desc = D);
hand_written!(Bare: shapes::A, name = "Comp", info = "Comp", attrs = &[MARKER], desc = D);
hand_written!(Raw: shapes::A, name = "game::match", info = "r#match", attrs = &[MARKER], desc = D);

/// ECS-22: a hand-written `Replicated` whose `NAME` is not its `TypeInfo::path` is refused,
/// even when the last segments agree.
#[test]
fn name_mismatch_refused() {
    assert_eq!(
        refusal::<OtherModule>(),
        RegistryError::BadName {
            name: "game::a::Comp"
        }
    );
    assert_eq!(
        refusal::<WrongLast>(),
        RegistryError::BadName {
            name: "game::Other"
        }
    );
}

#[test]
fn same_name_twice_is_refused() {
    let mut builder = ReplicationRegistry::builder();
    builder.register::<Base>().unwrap();
    assert_eq!(
        builder.register::<copies::Base>(),
        Err(RegistryError::Duplicate { name: "game::Comp" })
    );
    // The refused type was not recorded.
    let registry = builder
        .finish(&mut World::new(WorldDesc::default()))
        .unwrap();
    assert_eq!(registry.components().len(), 1);
    assert_eq!(registry.net_id::<copies::Base>(), None);

    for (refused, name) in [
        (refusal::<WrongLast>(), "game::Other"),
        (refusal::<OtherModule>(), "game::a::Comp"),
        (refusal::<Empty>(), ""),
        (refusal::<EmptySegment>(), "game::::Comp"),
    ] {
        assert_eq!(refused, RegistryError::BadName { name });
    }
    // One segment is a name; a raw identifier's `r#` is not part of it.
    ReplicationRegistry::builder().register::<Bare>().unwrap();
    ReplicationRegistry::builder().register::<Raw>().unwrap();
}

#[test]
fn wide_bounds_are_written_as_text() {
    assert_eq!(int_json(-5), serde_json::Value::from(-5));
    assert_eq!(
        int_json(i128::from(u64::MAX)),
        serde_json::Value::from(u64::MAX)
    );
    assert_eq!(
        int_json(i128::from(i64::MIN)),
        serde_json::Value::from(i64::MIN)
    );
    assert_eq!(
        int_json(i128::from(u64::MAX) + 1),
        serde_json::Value::from("18446744073709551616")
    );
    assert_eq!(
        int_json(i128::from(i64::MIN) - 1),
        serde_json::Value::from("-9223372036854775809")
    );
}

/// The documented encoding, written out byte by byte without `Enc`.
#[test]
fn the_encoding_is_the_documented_bytes() {
    fn field(out: &mut Vec<u8>, bytes: &[u8]) {
        out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    let hash = |bytes: &[u8]| ContentHash::of(bytes).prefix_u64();

    let mut c = Vec::new();
    field(&mut c, b"euc.replication.classes");
    c.extend_from_slice(&3u16.to_le_bytes());
    c.extend_from_slice(&1u32.to_le_bytes());
    field(&mut c, b"pawn");
    for v in [150.0f32, 1.0, 1.0, 60.0, 2.0] {
        c.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    c.push(1);
    assert_eq!(class_hash(NetClassDesc::new("pawn", 150.0)).1, hash(&c));

    // `Priority`: "game::Comp", snapshot, All, 2.5, no cap, no profile, one u16 in 0..=100.
    let mut s = Vec::new();
    field(&mut s, b"euc.replication.schema");
    s.extend_from_slice(&3u16.to_le_bytes());
    s.extend_from_slice(&1u32.to_le_bytes());
    field(&mut s, b"game::Comp");
    s.push(0);
    s.push(0);
    s.extend_from_slice(&2.5f32.to_bits().to_le_bytes());
    s.extend_from_slice(&0u16.to_le_bytes());
    field(&mut s, b"");
    s.extend_from_slice(&<shapes::A as NetCodec>::MAX_BITS.to_le_bytes());
    s.extend_from_slice(&<shapes::A as NetCodec>::MAX_DELTA_BITS.to_le_bytes());
    // Not `owner_exact`, so no exact codec (version 3).
    s.push(0);
    s.push(0);
    s.push(0);
    s.extend_from_slice(&1u32.to_le_bytes());
    s.extend_from_slice(&1u32.to_le_bytes());
    s.push(1);
    s.extend_from_slice(&0i128.to_le_bytes());
    s.extend_from_slice(&100i128.to_le_bytes());
    s.extend_from_slice(&7u32.to_le_bytes());
    // No RPCs (version 2).
    s.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(hash_of::<Priority>().0, hash(&s));

    // An empty table is the domain, the version and two zero counts.
    let mut e = Vec::new();
    field(&mut e, b"euc.replication.schema");
    e.extend_from_slice(&3u16.to_le_bytes());
    e.extend_from_slice(&0u32.to_le_bytes());
    e.extend_from_slice(&0u32.to_le_bytes());
    let empty = ReplicationRegistry::builder()
        .finish(&mut World::new(WorldDesc::default()))
        .unwrap();
    assert_eq!(empty.schema_hash(), hash(&e));
}

/// The empty registry's hashes under encoding version 3 (REPL-25); version 2's (REPL-05) were
/// 0x35b7_7be6_0a4b_e5ac and 0x2d68_33f1_e1b0_3e66, and version 1's were recomputed in the
/// REPL-02 review (N3).
#[test]
fn the_empty_registry_hashes_are_pinned() {
    const EMPTY_SCHEMA_HASH: u64 = 0xbe9f_d8d0_1e6a_221b;
    const EMPTY_CLASS_TABLE_HASH: u64 = 0x7522_2dcc_332f_61a2;
    let empty = ReplicationRegistry::builder()
        .finish(&mut World::new(WorldDesc::default()))
        .unwrap();
    assert_eq!(empty.schema_hash(), EMPTY_SCHEMA_HASH);
    assert_eq!(empty.class_table_hash(), EMPTY_CLASS_TABLE_HASH);
}

/// `finish` checks both counts before any `bind`, so a refused finish binds nothing (N1).
#[test]
fn finish_is_all_or_nothing() {
    let mut builder = ReplicationRegistry::builder();
    builder.register::<Badge>().unwrap();
    let class = NetClassDesc::new("pawn", 10.0);
    builder.classes = vec![class; MAX_ENTRIES + 1];
    let mut refused = World::new(WorldDesc::default());
    assert!(matches!(
        builder.finish(&mut refused),
        Err(RegistryError::TooMany)
    ));
    let mut fresh = World::new(WorldDesc::default());
    assert_eq!(
        refused.register_component::<Badge>("Badge", false),
        fresh.register_component::<Badge>("Badge", false),
        "the refused finish bound a component"
    );
}

#[test]
fn erased_remove_skip_and_apply() {
    let mut world = World::new(WorldDesc::default());
    let registry = registry(&mut world);
    let badge = registry
        .component(registry.net_id::<Badge>().unwrap())
        .unwrap();
    let e = world.spawn();
    let mut buf = [0u8; 16];
    let mut w = BitWriter::new(&mut buf);
    Badge { rank: 7, team: 2 }.encode(&mut w).unwrap();
    let n = w.finish();
    let mut scratch = Vec::new();
    assert!((badge.apply[0])(&mut world, e, &mut BitReader::new(&buf[..n]), &mut scratch).unwrap());
    assert_eq!(world.get::<Badge>(e), Some(&Badge { rank: 7, team: 2 }));
    // An equal value is not inserted again.
    assert!(
        !(badge.apply[0])(&mut world, e, &mut BitReader::new(&buf[..n]), &mut scratch).unwrap()
    );
    let mut r = BitReader::new(&buf[..n]);
    (badge.skip)(&mut r).unwrap();
    assert!(r.bits_remaining() < 8);
    assert!((badge.remove)(&mut world, e).unwrap());
    assert!(!(badge.remove)(&mut world, e).unwrap());
    assert!(world.get::<Badge>(e).is_none());
    assert!((badge.skip)(&mut BitReader::new(&[])).is_err());
}

#[test]
fn the_registry_knows_its_world() {
    let mut world = World::new(WorldDesc::default());
    let registry = registry(&mut world);
    assert_eq!(registry.world_id(), world.id());
    registry.check_world(&world).unwrap();
    let other = World::new(WorldDesc::default());
    assert!(matches!(
        registry.check_world(&other),
        Err(ReplicationError::WrongWorld)
    ));
}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated]
pub struct Motion {
    #[net(range = -512.0..=512.0, precision = 0.01)]
    pub x: f32,
    #[net(range = -1.0..=1.0, bits = 8)]
    pub lean: f32,
    pub ticks: i64,
    pub flag: bool,
}
impl Component for Motion {}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn unit(&mut self) -> f32 {
        (self.below(2_000_001) as f32 / 1_000_000.0) - 1.0
    }
}

fn badge(rng: &mut Rng) -> Badge {
    Badge {
        rank: rng.below(1_000) as u16,
        team: rng.below(4) as u8,
    }
}

fn stance(rng: &mut Rng) -> Stance {
    match rng.below(3) {
        0 => Stance::Standing,
        1 => Stance::Crouched {
            lean: rng.below(21) as i32 - 10,
        },
        _ => Stance::Prone(rng.below(3) as u16),
    }
}

fn motion(rng: &mut Rng) -> Motion {
    Motion {
        x: rng.unit() * 512.0,
        lean: rng.unit(),
        ticks: rng.below(4) as i64 - 2,
        flag: rng.below(2) == 0,
    }
}

fn bytes_of<T: Replicated>(value: &T) -> Vec<u8> {
    let mut buf = vec![0u8; (T::MAX_BITS as usize).div_ceil(8) + 1];
    let mut w = BitWriter::new(&mut buf);
    value.encode(&mut w).unwrap();
    let used = w.finish();
    buf.truncate(used);
    buf
}

/// `delta_decode(base, delta_encode(base, target)) == encode(target)` for random pairs against
/// every baseline of a ring filled from a random history; a truncated delta is an error.
fn round_trip<T: Replicated>(
    registry: &ReplicationRegistry,
    rng: &mut Rng,
    cases: usize,
    make: fn(&mut Rng) -> T,
) {
    let c = entry::<T>(registry);
    let mut ring: Vec<Vec<u8>> = (0..8).map(|_| bytes_of(&make(rng))).collect();
    let mut arena = Vec::new();
    let mut checked = 0;
    while checked < cases {
        let target = bytes_of(&make(rng));
        for base in &ring {
            let mut buf = vec![0u8; (c.max_delta_bits as usize).div_ceil(8) + 1];
            let mut w = BitWriter::new(&mut buf);
            (c.delta_encode[0])(base, &target, &mut w).unwrap();
            let bits = w.bits_written();
            assert!(bits <= u64::from(c.max_delta_bits));
            let used = w.finish();
            arena.clear();
            arena.push(0xAA);
            let mut r = BitReader::new(&buf[..used]);
            let got = (c.delta_decode[0])(base, &mut r, &mut arena).unwrap();
            assert_eq!(&arena[1..], target.as_slice(), "{}", c.name);
            assert_eq!(got as usize, {
                let value = T::decode(&mut BitReader::new(&target)).unwrap();
                let mut b = vec![0u8; target.len() + 1];
                let mut w = BitWriter::new(&mut b);
                value.encode(&mut w).unwrap();
                w.bits_written() as usize
            });
            // A truncated delta errors and leaves the arena as it was.
            if bits > 1 {
                let short = (bits - 1).div_ceil(8) as usize - 1;
                let mut r = BitReader::new(&buf[..short]);
                let before = arena.len();
                if (c.delta_decode[0])(base, &mut r, &mut arena).is_err() {
                    assert_eq!(arena.len(), before);
                }
            }
            checked += 1;
        }
        let slot = rng.below(ring.len() as u64) as usize;
        ring[slot] = target;
    }
}

#[test]
fn delta_round_trip_property() {
    let mut world = World::new(WorldDesc::default());
    let mut builder = ReplicationRegistry::builder();
    builder.register::<Badge>().unwrap();
    builder.register::<Stance>().unwrap();
    builder.register::<Motion>().unwrap();
    let registry = builder.finish(&mut world).unwrap();
    let mut rng = Rng(42);
    round_trip(&registry, &mut rng, 10_000, badge);
    round_trip(&registry, &mut rng, 10_000, stance);
    round_trip(&registry, &mut rng, 10_000, motion);
}

#[test]
fn delta_decode_refuses_hostile_bytes() {
    let mut world = World::new(WorldDesc::default());
    let mut builder = ReplicationRegistry::builder();
    builder.register::<Stance>().unwrap();
    let registry = builder.finish(&mut world).unwrap();
    let c = entry::<Stance>(&registry);
    let base = bytes_of(&Stance::Prone(7));
    let mut rng = Rng(9);
    let mut arena = Vec::new();
    for _ in 0..10_000 {
        let len = rng.below(4) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        let mut r = BitReader::new(&bytes);
        let before = arena.len();
        match (c.delta_decode[0])(&base, &mut r, &mut arena) {
            Ok(bits) => assert_eq!(arena.len() - before, (bits as usize).div_ceil(8)),
            Err(_) => assert_eq!(arena.len(), before),
        }
    }
}

hand_written!(Points: shapes::Pointer, name = "game::Points", info = "Points", attrs = &[MARKER],
    desc = D);
hand_written!(LiesFlat: shapes::Pointer, name = "game::LiesFlat", info = "LiesFlat",
    attrs = &[MARKER], desc = D, refs = false);
hand_written!(LiesDeep: shapes::Holds, name = "game::LiesDeep", info = "LiesDeep",
    attrs = &[MARKER], desc = D, refs = false);

/// REPL-38 (T11): a type whose `EntityRefs` says it holds no reference while its reflected
/// fields reach a `NetEntity` is refused, named with the field's path, nested too; one that says
/// so is flagged; and the flag changes neither the schema hash nor the exported schema.
#[test]
fn a_hidden_entity_reference_is_refused_and_the_flag_is_not_schema() {
    let mut b = ReplicationRegistry::builder();
    assert_eq!(
        b.register::<LiesFlat>(),
        Err(RegistryError::HiddenEntityRef {
            name: "game::LiesFlat",
            field: "at".into()
        })
    );
    assert_eq!(
        b.register::<LiesDeep>(),
        Err(RegistryError::HiddenEntityRef {
            name: "game::LiesDeep",
            field: "inner.at".into()
        })
    );
    b.register::<Points>().unwrap();
    let mut world = World::new(WorldDesc::default());
    let mut reg = b.finish(&mut world).unwrap();
    assert!(entry::<Points>(&reg).entity_refs);
    // The flag is not schema: cleared, the same registry hashes and exports the same.
    let (hash, classes, export) = (
        reg.schema_hash(),
        reg.class_table_hash(),
        reg.export_schema(),
    );
    for c in &mut reg.components {
        c.entity_refs = false;
    }
    for r in &mut reg.rpcs {
        r.entity_refs = false;
    }
    assert_eq!(schema_hash(&reg.components, &reg.rpcs), hash);
    assert_eq!(class_table_hash(&reg.classes), classes);
    assert_eq!(reg.export_schema(), export);
}

/// Hand-written `ToClient` RPCs that say they hold no entity reference while their described
/// fields reach one (REPL-38's guard, PR #703 review N1): a `NetEntity` field read by its
/// `TypeInfo`, one nested in a reflected type, and one known only by its type name.
macro_rules! lying_rpc {
    ($t:ident, $name:literal, $fields:expr) => {
        #[derive(Clone, Debug, PartialEq)]
        struct $t(shapes::Pointer);
        impl NetCodec for $t {
            const MAX_BITS: u32 = <shapes::Pointer as NetCodec>::MAX_BITS;
            fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), euc_transport::BitError> {
                self.0.encode(w)
            }
            fn decode(r: &mut BitReader<'_>) -> Result<Self, euc_transport::BitError> {
                shapes::Pointer::decode(r).map($t)
            }
        }
        euc_transport::no_entity_refs!($t);
        impl crate::Rpc for $t {
            const NAME: &'static str = $name;
            const DIRECTION: crate::RpcDirection = crate::RpcDirection::ToClient;
            const RELIABLE: bool = true;
            const MAX_PER_SECOND: u16 = 0;
            fn field_types() -> Option<Vec<crate::RpcFieldType>> {
                Some($fields)
            }
        }
    };
}

lying_rpc!(
    RpcFlat,
    "game::RpcFlat",
    vec![crate::RpcFieldType {
        at: "target",
        type_name: "NetEntity",
        info: Some(crate::NetEntity::type_info()),
    }]
);
lying_rpc!(
    RpcDeep,
    "game::RpcDeep",
    vec![
        crate::RpcFieldType {
            at: "n",
            type_name: "u32",
            info: None,
        },
        crate::RpcFieldType {
            at: "held",
            type_name: "Holds",
            info: Some(shapes::Holds::type_info()),
        },
    ]
);
lying_rpc!(
    RpcNamed,
    "game::RpcNamed",
    vec![crate::RpcFieldType {
        at: "who",
        type_name: "euc_replication::NetEntity",
        info: None,
    }]
);

/// REPL-38 (T11, the RPC half): the guard reads an RPC's described fields, by `TypeInfo` where
/// there is one, nested types included, and by type name where there is none.
#[test]
fn a_hidden_entity_reference_in_an_rpc_is_refused() {
    let mut b = ReplicationRegistry::builder();
    let refused = |name: &'static str, field: &str| {
        Err(RegistryError::HiddenEntityRef {
            name,
            field: field.into(),
        })
    };
    assert_eq!(
        b.register_rpc::<RpcFlat>(),
        refused("game::RpcFlat", "target")
    );
    assert_eq!(
        b.register_rpc::<RpcDeep>(),
        refused("game::RpcDeep", "held.inner.at")
    );
    assert_eq!(
        b.register_rpc::<RpcNamed>(),
        refused("game::RpcNamed", "who")
    );
}
