//! `#[derive(Replicated)]` and `#[rpc]` end to end, network ids and the plugin.

use std::sync::{Arc, Mutex};

use euc_ecs::{Component, World, WorldDesc};
use euc_kernel::{App, AppDesc, KernelError};
use euc_reflect::Reflect;
use euc_replication::{
    replication_channels, rpc, NetEntity, NetRole, Replicated, ReplicatedDesc,
    ReplicationCondition, ReplicationError, ReplicationHost, ReplicationPlugin,
    ReplicationRegistry, Rpc, RpcDirection, StreamKind, REPLICATION_PLUGIN,
};
use euc_replication_attrs::parse_replicated;
use euc_transport::{
    ChannelLayout, EndpointDesc, Key, LoopbackNet, NetClock, NetCodec, NetInstant, TransportEvents,
    TransportPlugin, TRANSPORT_PLUGIN,
};

// The spec's examples, with `Component` written by hand: ECS has no derive yet.

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, priority = 1.0, max_hz = 60, profile = "pawn")]
pub struct Health {
    #[net(range = 0..=200)]
    pub value: u16,
}
impl Component for Health {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(condition = OwnerOnly, profile = "inventory")]
pub struct Ammo {
    #[net(range = 0..=999)]
    pub rounds: u16,
}
impl Component for Ammo {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated]
pub struct Bare(pub u8);
impl Component for Bare {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, condition = TeamOnly, priority = 0.25, max_hz = 128,
             profile = "a_b2")]
pub enum Everything {
    Idle,
    Moving(u8),
}
impl Component for Everything {}

/// `Replicated` listed before `Reflect` and `NetCodec`.
#[derive(Replicated, NetCodec, Reflect, Clone, Debug, PartialEq)]
#[replicated(max_hz = 30, stream = event)]
pub struct DerivedFirst(pub u8);
impl Component for DerivedFirst {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(stream = event, max_hz = 30)]
pub struct InOrder(pub u8);
impl Component for InOrder {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(priority = 2, max_hz = 0x10)]
pub struct WholeAndHex(pub u8);
impl Component for WholeAndHex {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(priority = 2.0, max_hz = 16)]
pub struct Decimal(pub u8);
impl Component for Decimal {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(priority = 2f32, max_hz = 16u16)]
pub struct Suffixed(pub u8);
impl Component for Suffixed {}

#[derive(Reflect, NetCodec, Replicated, Clone, Debug, PartialEq)]
#[replicated(priority = 2_0e-1, max_hz = 1_6)]
pub struct Underscored(pub u8);
impl Component for Underscored {}

/// The `replicated` keys reflection stored for `T`, after checking the marker comes first.
fn runtime_desc<T: Replicated>() -> ReplicatedDesc {
    let attrs = T::type_info().attrs;
    assert_eq!(
        attrs.first().map(|a| (a.key, a.value)),
        Some(("replicated", None))
    );
    let keys = attrs
        .iter()
        .filter_map(|a| a.key.strip_prefix("replicated.").map(|k| (k, a.value)));
    parse_replicated(keys).unwrap().into()
}

fn assert_same(a: ReplicatedDesc, b: ReplicatedDesc) {
    assert_eq!(a.stream, b.stream);
    assert_eq!(a.condition, b.condition);
    assert_eq!(a.priority.to_bits(), b.priority.to_bits());
    assert_eq!(a.max_hz, b.max_hz);
    assert_eq!(a.profile, b.profile);
}

#[test]
fn desc_equals_the_runtime_parse() {
    assert_same(Health::DESC, runtime_desc::<Health>());
    assert_same(Ammo::DESC, runtime_desc::<Ammo>());
    assert_same(Bare::DESC, runtime_desc::<Bare>());
    assert_same(Everything::DESC, runtime_desc::<Everything>());
    assert_same(WholeAndHex::DESC, runtime_desc::<WholeAndHex>());
    assert_same(Underscored::DESC, runtime_desc::<Underscored>());
    assert_same(Decimal::DESC, runtime_desc::<Decimal>());
    assert_same(Suffixed::DESC, runtime_desc::<Suffixed>());
    assert_same(DerivedFirst::DESC, runtime_desc::<DerivedFirst>());
    assert_same(InOrder::DESC, runtime_desc::<InOrder>());
}

#[test]
fn desc_matches_the_keys() {
    let h = Health::DESC;
    assert_eq!(h.stream, StreamKind::Snapshot);
    assert_eq!(h.condition, ReplicationCondition::All);
    assert_eq!(h.priority, 1.0);
    assert_eq!(h.max_hz, Some(60));
    assert_eq!(h.profile, Some("pawn"));

    let a = Ammo::DESC;
    assert_eq!(a.stream, StreamKind::Snapshot);
    assert_eq!(a.condition, ReplicationCondition::OwnerOnly);
    assert_eq!(a.priority, 1.0);
    assert_eq!(a.max_hz, None);
    assert_eq!(a.profile, Some("inventory"));

    let e = Everything::DESC;
    assert_eq!(e.stream, StreamKind::Event);
    assert_eq!(e.condition, ReplicationCondition::TeamOnly);
    assert_eq!(e.priority, 0.25);
    assert_eq!(e.max_hz, Some(128));
    assert_eq!(e.profile, Some("a_b2"));
}

#[test]
fn defaults_with_a_bare_replicated() {
    assert_eq!(Bare::DESC, ReplicatedDesc::DEFAULT);
    assert_eq!(ReplicatedDesc::DEFAULT.stream, StreamKind::Snapshot);
    assert_eq!(ReplicatedDesc::DEFAULT.condition, ReplicationCondition::All);
    assert_eq!(ReplicatedDesc::DEFAULT.priority, 1.0);
    assert_eq!(ReplicatedDesc::DEFAULT.max_hz, None);
    assert_eq!(ReplicatedDesc::DEFAULT.profile, None);
}

#[test]
fn derives_in_any_order() {
    assert_eq!(DerivedFirst::DESC, InOrder::DESC);
}

#[test]
fn key_order_does_not_change_desc() {
    assert_eq!(DerivedFirst::DESC, InOrder::DESC);
    assert_same(DerivedFirst::DESC, InOrder::DESC);
}

#[test]
fn spellings_give_one_desc() {
    for desc in [Decimal::DESC, Suffixed::DESC, Underscored::DESC] {
        assert_same(WholeAndHex::DESC, desc);
    }
    assert_eq!(WholeAndHex::DESC.priority.to_bits(), 2.0f32.to_bits());
    assert_eq!(WholeAndHex::DESC.max_hz, Some(16));
}

#[rpc(to_server, reliable, max_per_second = 4)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct RequestReload {
    pub weapon: NetEntity,
}

#[derive(NetCodec, Clone, Debug, PartialEq)]
#[rpc(to_server, reliable, max_per_second = 4)]
pub struct RequestReloadBelow {
    pub weapon: NetEntity,
}

#[rpc(multicast, unreliable)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub enum Ping {
    Near,
    Far(u8),
}

#[rpc(to_client)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Notice(pub u8);

#[test]
fn rpc_consts_match_the_attribute() {
    assert_eq!(RequestReload::NAME, "derive::RequestReload");
    assert_eq!(RequestReload::DIRECTION, RpcDirection::ToServer);
    const { assert!(RequestReload::RELIABLE) };
    assert_eq!(RequestReload::MAX_PER_SECOND, 4);

    assert_eq!(Ping::NAME, "derive::Ping");
    assert_eq!(Ping::DIRECTION, RpcDirection::Multicast);
    const { assert!(!Ping::RELIABLE) };
    assert_eq!(Ping::MAX_PER_SECOND, 0, "no receive limit");

    assert_eq!(Notice::DIRECTION, RpcDirection::ToClient);
    const { assert!(Notice::RELIABLE, "reliable by default") };
    assert_eq!(Notice::MAX_PER_SECOND, 0);
}

#[test]
fn rpc_with_derive_in_either_order() {
    assert_eq!(RequestReloadBelow::NAME, "derive::RequestReloadBelow");
    assert_eq!(
        (
            RequestReload::DIRECTION,
            RequestReload::RELIABLE,
            RequestReload::MAX_PER_SECOND
        ),
        (
            RequestReloadBelow::DIRECTION,
            RequestReloadBelow::RELIABLE,
            RequestReloadBelow::MAX_PER_SECOND
        )
    );
    // Both still have their codec.
    assert_eq!(RequestReload::MAX_BITS, RequestReloadBelow::MAX_BITS);
}

#[test]
fn net_entity_bits_round_trip() {
    assert_eq!(NetEntity::INDEX_BITS + NetEntity::GENERATION_BITS, 32);
    for (index, generation, bits) in [
        (0, 0, 0),
        (1, 0, 1),
        (0, 1, 1 << 22),
        (0x3f_ffff, 0x3ff, u32::MAX),
        (5, 3, 3 << 22 | 5),
    ] {
        let e = NetEntity::new(index, generation).unwrap();
        assert_eq!(e.to_bits(), bits, "generation << 22 | index");
        assert_eq!((e.index(), e.generation()), (index, generation));
        assert_eq!(NetEntity::from_bits(bits), e);
    }
    assert_eq!(NetEntity::new(1 << 22, 0), None);
    assert_eq!(NetEntity::new(0, 1 << 10), None);
    assert_eq!(NetEntity::new(u32::MAX, u16::MAX), None);

    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..10_000 {
        let bits = next() as u32;
        let e = NetEntity::from_bits(bits);
        assert_eq!(NetEntity::new(e.index(), e.generation()), Some(e));
        assert_eq!(e.to_bits(), bits);
        let index = (next() as u32) >> 9; // up to 23 bits
        let generation = (next() as u16) >> 5; // up to 11 bits
        let fits = index < 1 << 22 && generation < 1 << 10;
        assert_eq!(NetEntity::new(index, generation).is_some(), fits);
    }
}

/// A transport plugin and a replication host over one endpoint with replication's channels.
fn parts() -> (TransportPlugin, ReplicationHost) {
    let net = LoopbackNet::new();
    let layout = replication_channels(ChannelLayout::builder())
        .build()
        .unwrap();
    let desc = EndpointDesc::server(7, layout, Key::derive("replication tests", b"server"));
    let endpoint = Arc::new(Mutex::new(
        euc_transport::Endpoint::loopback(
            desc,
            &net,
            std::net::SocketAddr::from(([127, 0, 0, 1], 40_000)),
        )
        .unwrap(),
    ));
    let events = Arc::new(Mutex::new(TransportEvents::default()));
    let mut world = World::new(WorldDesc::default());
    let mut builder = ReplicationRegistry::builder();
    builder.register::<Health>().unwrap();
    let registry = Arc::new(builder.finish(&mut world).unwrap());
    let host = ReplicationHost::new(
        Arc::new(Mutex::new(world)),
        Arc::clone(&endpoint),
        Arc::clone(&events),
        registry,
    )
    .unwrap();
    let transport = TransportPlugin::new(
        endpoint,
        events,
        NetClock::Simulated {
            start: NetInstant::from_secs(1_000),
        },
    );
    (transport, host)
}

#[test]
fn plugin_builds_headless() {
    for role in [
        NetRole::DedicatedServer,
        NetRole::ListenServer,
        NetRole::Client,
    ] {
        let mut app = App::new(AppDesc::default()).unwrap();
        let (transport, host) = parts();
        app.add_plugin(&transport).unwrap();
        let plugin = ReplicationPlugin::new(role, host).unwrap();
        assert_eq!(plugin.config, euc_replication::ReplicationConfig::default());
        app.add_plugin(&plugin).unwrap();
        app.step_frames(1, 1.0 / 60.0);
        assert_eq!(app.plugins(), &[TRANSPORT_PLUGIN, REPLICATION_PLUGIN]);
    }
    for role in [NetRole::Gateway, NetRole::Shard, NetRole::ReplayPlayback] {
        assert!(matches!(
            ReplicationPlugin::new(role, parts().1),
            Err(ReplicationError::UnsupportedRole(r)) if r == role
        ));
    }

    let mut app = App::new(AppDesc::default()).unwrap();
    let plugin = ReplicationPlugin::new(NetRole::Client, parts().1).unwrap();
    let refused = app.add_plugin(&plugin);
    assert!(
        matches!(
            refused,
            Err(KernelError::MissingPlugin {
                missing: "euc.transport",
                by: "euc.replication"
            })
        ),
        "{refused:?}"
    );
}
