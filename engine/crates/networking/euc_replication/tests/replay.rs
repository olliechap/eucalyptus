//! REPL-09: the replay log. A seeded scene is recorded and played back through the client's own
//! apply path; the file is the same whatever the clients and the network; recording changes no
//! client's bytes; nothing private is in the log; and the container refuses hostile files with
//! errors.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::rpcs::{rpc_builder, Hint, Wave};
use common::*;
use euc_asset_db::{AssetId, ContentHash};
use euc_ecs::{Entity, World};
use euc_replication::{
    reads_as_personal, NetTeam, Owner, ReplayDesc, ReplayManifest, ReplayReader, ReplaySource,
    ReplicatedState, ReplicationClient, ReplicationError, ReplicationRegistry, SendMode,
    WhenBehind, BLOCK_BYTES, MAX_BLOCK_BYTES, MAX_CHUNK_TICKS, MAX_REPLAY_MESSAGE_BYTES,
    MAX_TICK_MESSAGES, REPLAY_FORMAT_VERSION, WIRE_VERSION,
};
use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};

/// Ticks between keyframes in these tests: past the ring (128), so an entity can sit idle past
/// it inside one chunk.
const CHUNK: u32 = 300;
/// The scene's length: four chunks.
const TICKS: u64 = 1200;

/// A file the writer thread fills.
#[derive(Clone, Default)]
struct File(Arc<Mutex<Vec<u8>>>);

impl File {
    fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().clone()
    }
}

impl Write for File {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn desc() -> ReplayDesc {
    let mut d = ReplayDesc::new(0x5eed_0000_0000_0000_0000_0000_0000_0007);
    d.map = Some(AssetId(9));
    d.build_id = "test-build".into();
    d.chunk_ticks = Some(CHUNK);
    d.when_behind = WhenBehind::Wait;
    d
}

fn lossy(seed: u64) -> NetConditioner {
    NetConditioner::symmetric(
        LinkModel {
            latency_ms: 40.0,
            jitter: JitterModel::Normal { sigma_ms: 8.0 },
            loss: LossModel::Random { p: 0.2 },
            duplicate_p: 0.02,
            reorder_p: 0.05,
            ..LinkModel::default()
        },
        seed,
    )
}

/// The seeded scene: pawns that move every tick, event-stream values that change and are
/// removed, a snapshot component that comes and goes, a despawn and a later spawn, an entity
/// idle past the ring, multicasts, and private state (owner-only and team-only components, an
/// owner, a `ToClient` RPC) that must never reach the log. Nothing it does depends on the
/// clients, except that it gives client 0 an entity when there is one.
struct Scene {
    s: Session,
    rng: Rng,
    ents: Vec<Option<Entity>>,
    idle: Option<Entity>,
    /// `ToClient` RPCs sent.
    hints: u32,
    /// Client 0's `Despawn`s are refused for backpressure for 30 sends from tick 89, so the
    /// server holds the index of the pawn despawned at 90 past the respawn at 95 (REPL-38).
    block_despawns: bool,
    /// A second pawn at tick 95, so two entities are first recorded in one send (REPL-38's B2).
    two: bool,
    /// Entity references (REPL-38): each pawn carries a `Mark`, and gets a weapon the tick
    /// after it has a net id, whose `Wield` and `Holster` name the pawn; the first pawn's weapon
    /// multicasts a `Struck` naming it every 45 ticks. Off for the golden.
    refs: bool,
    /// Each pawn's weapon, by the pawn.
    weapons: Vec<(Entity, Entity)>,
}

impl Scene {
    fn new(clients: usize, conditioner: impl Fn(usize) -> Option<NetConditioner>) -> Self {
        Self::with_builder(clients, conditioner, &rpc_builder())
    }

    /// The scene with entity references (REPL-38), a second pawn at 95, and client 0's
    /// `Despawn`s blocked when `block`.
    fn with_refs(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        block: bool,
    ) -> Self {
        let mut scene = Self::with_builder(clients, conditioner, &refs_builder());
        scene.refs = true;
        scene.two = true;
        scene.block_despawns = block;
        scene
    }

    fn with_builder(
        clients: usize,
        conditioner: impl Fn(usize) -> Option<NetConditioner>,
        builder: &euc_replication::ReplicationRegistryBuilder,
    ) -> Self {
        let s = Session::with_builder(clients, conditioner, builder);
        Scene {
            s,
            rng: Rng(0x9e37_79b9_7f4a_7c15),
            ents: Vec::new(),
            idle: None,
            hints: 0,
            block_despawns: false,
            two: false,
            refs: false,
            weapons: Vec::new(),
        }
    }

    fn pawn(&mut self, k: u32) -> Entity {
        let e = self.s.spawn();
        let w = &mut self.s.server.world;
        w.insert(
            e,
            Position {
                x: k as f32,
                y: 0.0,
            },
        )
        .unwrap();
        w.insert(e, Pose { lean: 0.5 }).unwrap();
        w.insert(e, Label(k)).unwrap();
        w.insert(e, Emote { id: 3 }).unwrap();
        w.insert(e, Ammo { rounds: 30 }).unwrap();
        w.insert(e, Secret { code: 0xdead_beef }).unwrap();
        w.insert(e, Plan(7)).unwrap();
        w.insert(e, NetTeam(1)).unwrap();
        if self.refs {
            w.insert(e, Mark(k)).unwrap();
        }
        e
    }

    /// REPL-38: weapons for pawns that have a net id and none yet; every weapon heats, so its
    /// snapshot changes; and the first pawn's weapon multicasts a `Struck` naming it.
    fn arm(&mut self, t: u64) {
        let pawns: Vec<Entity> = self.ents.iter().flatten().copied().collect();
        for pawn in pawns {
            if self.weapons.iter().any(|(p, _)| *p == pawn) {
                continue;
            }
            let Some(net) = self.s.server.core.net_entity(pawn) else {
                continue;
            };
            let mark = self.s.server.world.get::<Mark>(pawn).unwrap().0;
            let weapon = self.s.spawn();
            let w = &mut self.s.server.world;
            w.insert(weapon, Position { x: 0.0, y: 0.0 }).unwrap();
            w.insert(
                weapon,
                Wield {
                    pawn: net,
                    mark,
                    heat: 0,
                },
            )
            .unwrap();
            w.insert(weapon, Holster { pawn: net, mark }).unwrap();
            self.weapons.push((pawn, weapon));
        }
        for &(pawn, weapon) in &self.weapons {
            let w = &mut self.s.server.world;
            // A weapon whose pawn is gone keeps its value, so it is not recorded again until a
            // keyframe (T5).
            if !w.is_alive(pawn) {
                continue;
            }
            if let Some(mut wield) = w.get::<Wield>(weapon).cloned() {
                wield.heat = (t % 251) as u8;
                w.insert(weapon, wield).unwrap();
            }
        }
        if t.is_multiple_of(45)
            && let Some(pawn) = self.ents[0]
            && let Some(&(_, weapon)) = self.weapons.iter().find(|(p, _)| *p == pawn)
            && let (Some(about), Some(target)) = (
                self.s.server.core.net_entity(weapon),
                self.s.server.core.net_entity(pawn),
            )
        {
            let mark = self.s.server.world.get::<Mark>(pawn).unwrap().0;
            self.s
                .server
                .core
                .multicast(about, Struck { target, mark })
                .unwrap();
        }
    }

    /// One tick: the script for the tick about to run, then the session's step.
    fn step(&mut self) {
        let t = self.s.tick + 1;
        if t == 1 {
            for k in 0..5 {
                let e = self.pawn(k);
                self.ents.push(Some(e));
            }
            let idle = self.s.spawn();
            self.s
                .server
                .world
                .insert(idle, Position { x: -1.0, y: -1.0 })
                .unwrap();
            self.idle = Some(idle);
        }
        for k in 0..self.ents.len() {
            let moves = self.rng.chance(70);
            let (x, y) = (self.rng.unit() * 100.0, self.rng.unit() * 100.0);
            if let (true, Some(e)) = (moves, self.ents[k]) {
                self.s.server.world.insert(e, Position { x, y }).unwrap();
            }
        }
        let w = &mut self.s.server.world;
        if t.is_multiple_of(37)
            && let Some(e) = self.ents[(t / 37 % 3) as usize]
        {
            w.insert(e, Label(t as u32)).unwrap();
        }
        if t.is_multiple_of(53)
            && let Some(e) = self.ents[1]
        {
            if w.get::<Emote>(e).is_some() {
                w.remove::<Emote>(e).unwrap();
            } else {
                w.insert(e, Emote { id: (t % 16) as u8 }).unwrap();
            }
        }
        if t.is_multiple_of(61)
            && let Some(e) = self.ents[2]
        {
            if w.get::<Pose>(e).is_some() {
                w.remove::<Pose>(e).unwrap();
            } else {
                w.insert(e, Pose { lean: -0.25 }).unwrap();
            }
        }
        if t.is_multiple_of(41)
            && let Some(e) = self.ents[0]
        {
            w.insert(
                e,
                Ammo {
                    rounds: (t % 900) as u16,
                },
            )
            .unwrap();
            w.insert(e, Secret { code: t as u32 }).unwrap();
            w.insert(e, Plan((t % 200) as u8)).unwrap();
        }
        if self.block_despawns
            && t == 89
            && let Some(conn) = self.s.server_conn(0)
        {
            use euc_replication::faults::{inject, FaultKind, SendFault};
            inject(conn, FaultKind::Despawn, SendFault::Blocked, 30);
        }
        let w = &mut self.s.server.world;
        if t == 90
            && let Some(e) = self.ents[3].take()
        {
            w.despawn(e).unwrap();
        }
        if t == 95 || t == 700 {
            let e = self.pawn(t as u32);
            self.ents.push(Some(e));
            if self.two && t == 95 {
                let e = self.pawn(t as u32 + 1);
                self.ents.push(Some(e));
            }
        }
        if self.refs {
            self.arm(t);
        }
        if t == 200
            && let Some(e) = self.idle
        {
            // 199 ticks after its last change, with the ring at 128.
            self.s
                .server
                .world
                .insert(e, Position { x: 5.0, y: 5.0 })
                .unwrap();
        }
        if t.is_multiple_of(45)
            && let Some(net) = self.ents[0].and_then(|e| self.s.server.core.net_entity(e))
        {
            self.s
                .server
                .core
                .multicast(
                    net,
                    Wave {
                        id: (t % 250) as u8,
                    },
                )
                .unwrap();
        }
        // Private to a client: an owner and a `ToClient` RPC.
        if !self.s.clients.is_empty()
            && let Some(conn) = self.s.server_conn(0)
        {
            if t == 150
                && let Some(e) = self.ents[0]
            {
                self.s.server.world.insert(e, Owner(conn)).unwrap();
            }
            if t.is_multiple_of(100) {
                self.s
                    .server
                    .core
                    .send_rpc_to(conn, Hint { id: t as u16 })
                    .unwrap();
                self.hints += 1;
            }
        }
        self.s.step();
    }
}

/// Records the scene for `ticks` with `clients`; the file and its manifest.
fn record(
    clients: usize,
    conditioner: impl Fn(usize) -> Option<NetConditioner>,
    ticks: u64,
) -> (Vec<u8>, ReplayManifest, Scene) {
    record_scene(Scene::new(clients, conditioner), ticks)
}

/// Records `scene` for `ticks`; the file and its manifest.
fn record_scene(mut scene: Scene, ticks: u64) -> (Vec<u8>, ReplayManifest, Scene) {
    let file = File::default();
    scene
        .s
        .server
        .core
        .start_replay(desc(), Box::new(file.clone()))
        .unwrap();
    for _ in 0..ticks {
        scene.step();
    }
    let manifest = scene.s.server.core.finish_replay().unwrap().unwrap();
    (file.bytes(), manifest, scene)
}

/// A client with no connection, for playback, and its world.
fn player() -> (ReplicationClient, World, Arc<ReplicationRegistry>) {
    let (world, registry) = world_with(&rpc_builder());
    let channels = euc_replication::ReplicationChannels::from_layout(&layout()).unwrap();
    (
        ReplicationClient::new(Arc::clone(&registry), channels),
        world,
        registry,
    )
}

fn open(bytes: &[u8], registry: &ReplicationRegistry) -> ReplayReader {
    ReplayReader::open(ReplaySource::Bytes(bytes.into()), registry).unwrap()
}

fn hash_of(parts: &[&[u8]]) -> String {
    let mut h = ContentHash::hasher();
    for p in parts {
        h.update(p);
    }
    format!("{:016x}", h.finish().prefix_u64())
}

fn state_hash(state: &ReplicatedState) -> String {
    let mut h = ContentHash::hasher();
    for (net, components) in state.iter() {
        h.update(&net.to_bits().to_le_bytes());
        for (id, bytes) in components {
            h.update(&id.index().to_le_bytes());
            h.update(&(bytes.len() as u32).to_le_bytes());
            h.update(bytes);
        }
    }
    format!("{:016x}", h.finish().prefix_u64())
}

/// C7 and C11: two runs of the seeded session give the same file, byte for byte, and its
/// header, its decompressed records and its state at each keyframe match the golden. The
/// compressed bytes are compared across the runs but not pinned, so a zstd update does not
/// change the golden. `EUC_BLESS=1` rewrites it; a regeneration names its reason in the PR.
#[test]
fn two_runs_of_the_seeded_session_give_the_same_file_and_the_golden() {
    let (a, manifest, _) = record(0, |_| None, TICKS);
    let (b, _, _) = record(0, |_| None, TICKS);
    assert!(a == b, "two runs wrote different files");
    assert_eq!(manifest.ticks, TICKS);
    assert_eq!(manifest.duration_ticks, TICKS);
    assert_eq!(manifest.chunks, 4);
    assert_eq!(manifest.bytes, a.len() as u64);
    assert_eq!(manifest.start_tick, 1);

    let (mut client, mut world, registry) = player();
    let mut reader = open(&a, &registry);
    assert!(!reader.recovered());
    assert_eq!(reader.duration_ticks(), TICKS);
    let header_len = 4 + 2 + 2 + 8 + 8 + 2 + 2 + 4 + 16 + 8 + 16 + 1 + "test-build".len();
    let records = reader.records(64 << 20).unwrap();
    let mut lines = vec![
        format!("format {REPLAY_FORMAT_VERSION} wire {WIRE_VERSION}"),
        format!(
            "header {}",
            a[..header_len]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ),
        format!("records {} bytes {}", records.len(), hash_of(&[&records])),
    ];
    let keyframes: Vec<u64> = reader.keyframes().collect();
    assert_eq!(keyframes, [1, 301, 601, 901]);
    for &k in &keyframes {
        assert_eq!(reader.seek(&mut client, &mut world, k).unwrap(), k);
        let state = client.state(&world);
        lines.push(format!(
            "keyframe {k} entities {} state {}",
            state.len(),
            state_hash(&state)
        ));
    }
    let text = lines.join("\n") + "\n";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/replay.txt");
    if std::env::var_os("EUC_BLESS").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let golden = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        text, golden,
        "the replay golden changed; if the format or the scene changed on purpose, rerun with \
         EUC_BLESS=1 and name the reason in the PR"
    );
}

/// C7: the recorder's baselines are its own, so the file is the same with no clients, with
/// clients on clean links and with clients losing a fifth of their packets, whatever they
/// acknowledged, owned or were sent.
///
/// Byte for byte under loss too: the recorder's net ids are its own (REPL-38). The server
/// reuses an index only once every client has been sent its `Despawn`, so a client whose
/// `Despawn` waits gives the server's respawn a fresh index; the recorder's rule does not see
/// the clients.
#[test]
fn the_file_does_not_depend_on_the_clients_or_the_network() {
    let (alone, _, _) = record(0, |_| None, TICKS);
    let (clean, _, scene) = record(2, |_| None, TICKS);
    // The clients were really there: they hold the scene.
    scene.s.check_complete().unwrap();
    let (rough, _, _) = record(3, |i| Some(lossy(11 + i as u64)), TICKS);
    assert!(alone == clean, "two clean clients changed the file");
    assert!(alone == rough, "three lossy clients changed the file");
}

/// REPL-38: the file does not depend on the server's net ids. The server frees a despawned
/// entity's index once every client has been sent its `Despawn`; a client whose `Despawn`s are
/// refused for backpressure holds the index of the pawn despawned at tick 90, so the pawn
/// spawned at 95 gets a fresh index where with no clients it reuses that one (J12's leak). A
/// second pawn at 95 is first recorded in the same send (B2). The files are the same bytes;
/// recording the server's ids, or giving ids in the order of their `Entity` bits, they were not.
#[test]
fn the_file_does_not_depend_on_the_servers_net_ids() {
    let run = |clients: usize, block: bool| {
        let mut scene = Scene::new(clients, |_| None);
        scene.block_despawns = block;
        scene.two = true;
        let (bytes, _, scene) = record_scene(scene, TICKS);
        euc_replication::faults::clear();
        // The server ids of the scene's pawns, as bits.
        let ids: Vec<u32> = scene
            .ents
            .iter()
            .flatten()
            .filter_map(|e| scene.s.server.core.net_entity(*e))
            .map(|n| n.to_bits())
            .collect();
        (bytes, ids)
    };
    let (alone, alone_ids) = run(0, false);
    let (blocked, blocked_ids) = run(2, true);
    println!("the pawns' server ids: alone {alone_ids:x?}, blocked {blocked_ids:x?}");
    assert_ne!(alone_ids, blocked_ids, "the server's ids did not move");
    assert!(alone == blocked, "the server's net ids reached the file");
}

/// REPL-38: a pawn's own mark, so a reference is checked by the value it reaches, never by id.
#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Debug,
    PartialEq,
)]
#[replicated(stream = event, condition = All)]
pub struct Mark(pub u32);
impl euc_ecs::Component for Mark {}

/// REPL-38: a weapon names its pawn, as `NetWeaponBinding::pawn` does, and heats every tick, so
/// its snapshot deltas carry the reference.
#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Debug,
    PartialEq,
)]
#[replicated(stream = snapshot, condition = All)]
pub struct Wield {
    pub pawn: euc_replication::NetEntity,
    pub mark: u32,
    pub heat: u8,
}
impl euc_ecs::Component for Wield {}

/// REPL-38: the same reference on the event stream.
#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Debug,
    PartialEq,
)]
#[replicated(stream = event, condition = All)]
pub struct Holster {
    pub pawn: euc_replication::NetEntity,
    pub mark: u32,
}
impl euc_ecs::Component for Holster {}

/// REPL-38: a multicast whose argument names an entity.
#[euc_replication::rpc(multicast, reliable)]
#[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub struct Struck {
    pub target: euc_replication::NetEntity,
    pub mark: u32,
}

/// The scene's registry with REPL-38's referencing types; the golden's does not hold them.
fn refs_builder() -> euc_replication::ReplicationRegistryBuilder {
    let mut b = rpc_builder();
    b.register::<Mark>().unwrap();
    b.register::<Wield>().unwrap();
    b.register::<Holster>().unwrap();
    b.register_rpc::<Struck>().unwrap();
    b
}

/// Records the referencing scene; its file and each pawn's server id by mark.
fn record_refs(
    clients: usize,
    conditioner: impl Fn(usize) -> Option<NetConditioner>,
    block: bool,
) -> (Vec<u8>, std::collections::BTreeMap<u32, u32>) {
    let (bytes, _, scene) = record_scene(Scene::with_refs(clients, conditioner, block), TICKS);
    euc_replication::faults::clear();
    let ids = scene
        .ents
        .iter()
        .flatten()
        .filter_map(|e| {
            let mark = scene.s.server.world.get::<Mark>(*e)?.0;
            let net = scene.s.server.core.net_entity(*e)?;
            Some((mark, net.to_bits()))
        })
        .collect();
    (bytes, ids)
}

/// What playing a referencing file found (REPL-38).
#[derive(Debug, Default)]
struct Resolved {
    /// References that reached the pawn with their mark.
    right: u64,
    /// References that reached another pawn, or another entity: `(tick, mark)`.
    wrong: Vec<(u64, u32)>,
    /// Marks whose references reached no entity.
    dangling: std::collections::BTreeSet<u32>,
    /// References whose recorded id differs from the pawn's server id at the end.
    renamed: u64,
    /// `Struck`s received, by tick.
    struck: std::collections::BTreeSet<u64>,
}

/// Plays `bytes` every tick and resolves every weapon's `Wield` and `Holster`, and every
/// `Struck`, through the player's own map to the pawn's `Mark`.
fn resolve(bytes: &[u8], server_ids: &std::collections::BTreeMap<u32, u32>) -> Resolved {
    let (world, registry) = world_with(&refs_builder());
    let channels = euc_replication::ReplicationChannels::from_layout(&layout()).unwrap();
    let mut client = ReplicationClient::new(Arc::clone(&registry), channels);
    let mut world = world;
    let mut reader = open(bytes, &registry);
    let mut out = Resolved::default();
    let first = reader.keyframes().next().unwrap();
    assert_eq!(reader.seek(&mut client, &mut world, first).unwrap(), first);
    loop {
        let tick = reader.tick().unwrap();
        let map = client.map();
        let check = |pawn: euc_replication::NetEntity, mark: u32, out: &mut Resolved| {
            match map.entity(pawn) {
                Some(p) => {
                    if world.get::<Mark>(p).map(|m| m.0) == Some(mark) {
                        out.right += 1;
                    } else {
                        out.wrong.push((tick, mark));
                    }
                }
                None => {
                    out.dangling.insert(mark);
                }
            }
            if server_ids
                .get(&mark)
                .is_some_and(|bits| *bits != pawn.to_bits())
            {
                out.renamed += 1;
            }
        };
        for (_, e) in map.iter() {
            if let Some(w) = world.get::<Wield>(e) {
                check(w.pawn, w.mark, &mut out);
            }
            if let Some(h) = world.get::<Holster>(e) {
                check(h.pawn, h.mark, &mut out);
            }
        }
        if let Some(inbox) = world.resource::<euc_replication::RpcInbox<Struck>>() {
            for r in inbox.received() {
                out.struck.insert(r.tick);
                check(r.rpc.target, r.rpc.mark, &mut out);
            }
        }
        if reader.step_into(&mut client, &mut world, 1).unwrap() == 0 {
            break;
        }
    }
    out
}

/// REPL-38 (T1): with the server's ids and the recorder's diverging (client 0's `Despawn`s
/// refused for 30 sends, then two pawns at tick 95), every weapon's references and every
/// `Struck`'s target reach, on playback, the pawn with the same mark: the references in the
/// payloads are the recorder's ids, as the entities are. Some recorded ids differ from the
/// server's, so the test is not vacuous. Only the pawn despawned at 90 is ever unreachable.
#[test]
fn a_reference_in_a_payload_reaches_the_same_entity_on_playback() {
    let (bytes, server_ids) = record_refs(2, |_| None, true);
    let found = resolve(&bytes, &server_ids);
    println!(
        "right {}, renamed {}, dangling {:?}, struck {}",
        found.right,
        found.renamed,
        found.dangling,
        found.struck.len()
    );
    assert!(
        found.wrong.is_empty(),
        "references reached the wrong entity at (tick, mark) {:?}",
        &found.wrong[..found.wrong.len().min(8)]
    );
    assert!(found.right > 10_000, "too few references were checked");
    assert!(
        found.renamed > 0,
        "no recorded id differed from the server's"
    );
    assert!(
        found.dangling.iter().all(|m| *m == 3),
        "{:?}",
        found.dangling
    );
    assert_eq!(found.struck.len() as u64, TICKS / 45);
}

/// REPL-38 (T2): the referencing scene's file is the same bytes recorded alone, with clients
/// whose `Despawn`s are blocked, and with three lossy clients.
#[test]
fn a_file_with_references_does_not_depend_on_the_clients() {
    let (alone, _) = record_refs(0, |_| None, false);
    let (blocked, blocked_ids) = record_refs(2, |_| None, true);
    let (_, alone_ids) = record_refs(0, |_| None, false);
    assert_ne!(alone_ids, blocked_ids, "the server's ids did not move");
    let (rough, _) = record_refs(3, |i| Some(lossy(11 + i as u64)), false);
    assert!(alone == blocked, "blocked despawns changed the file");
    assert!(alone == rough, "three lossy clients changed the file");
}

/// REPL-38 (T5): the pawn despawned at tick 90 is still named by its weapon, and the pawn at 95
/// takes its recorder index at the next generation in the same chunk. On playback the weapon's
/// reference reaches no entity, never the new pawn: before the next keyframe it is the old id,
/// after it the sentinel, counted in `unmapped_refs`.
#[test]
fn a_reference_to_a_despawned_entity_reaches_nothing() {
    let mut scene = Scene::with_refs(0, |_| None, false);
    let file = File::default();
    scene
        .s
        .server
        .core
        .start_replay(desc(), Box::new(file.clone()))
        .unwrap();
    for _ in 0..400 {
        scene.step();
    }
    let status = scene.s.server.core.replay_status().unwrap();
    assert!(status.unmapped_refs > 0, "{status:?}");
    scene.s.server.core.finish_replay().unwrap().unwrap();
    let bytes = file.bytes();
    let (world, registry) = world_with(&refs_builder());
    let channels = euc_replication::ReplicationChannels::from_layout(&layout()).unwrap();
    let mut client = ReplicationClient::new(Arc::clone(&registry), channels);
    let mut world = world;
    let mut reader = open(&bytes, &registry);
    let weapon_of_3 = |client: &ReplicationClient, world: &World| {
        client
            .map()
            .iter()
            .find_map(|(_, e)| world.get::<Wield>(e).filter(|w| w.mark == 3).cloned())
            .unwrap()
    };
    // Before the keyframe: the old id, at the index the pawn at 95 now holds a generation on.
    assert_eq!(reader.seek(&mut client, &mut world, 100).unwrap(), 100);
    let before = weapon_of_3(&client, &world);
    assert_ne!(before.pawn, euc_replication::NetEntity::UNMAPPED);
    assert!(client.map().entity(before.pawn).is_none());
    let reused = client
        .map()
        .iter()
        .find(|(net, _)| net.index() == before.pawn.index())
        .map(|(net, e)| (net, world.get::<Mark>(e).map(|m| m.0)));
    assert!(
        matches!(reused, Some((net, Some(95 | 96))) if net.generation() == before.pawn.generation() + 1),
        "the despawned pawn's index was not reused by a pawn at 95: {reused:?}"
    );
    // After the keyframe at 301: the sentinel.
    assert_eq!(reader.seek(&mut client, &mut world, 310).unwrap(), 310);
    let after = weapon_of_3(&client, &world);
    assert_eq!(after.pawn, euc_replication::NetEntity::UNMAPPED);
    assert!(client.map().entity(after.pawn).is_none());
}

/// REPL-38 (T7): a resync, such as the server's first send, creates entities with
/// `assign_full`, in the world's index order, as full-state mode does every send. Two spawns in
/// that send whose ECS generations invert that order against their `Entity` bits get the
/// recorder ids the server gave them, with no clients: the recorder follows the order the server
/// created them, not a sort. (A recording needs delta mode, so the resync stands in for
/// full-state mode.)
#[test]
fn the_recorder_gives_ids_in_the_order_the_server_created_them() {
    let mut s = Session::with_builder(0, |_| None, &rpc_builder());
    let file = File::default();
    // Plain entities to the index 10, then index 3 twice reborn and index 10 once.
    let w = &mut s.server.world;
    let plain: Vec<Entity> = (0..11).map(|_| w.spawn()).collect();
    let mut low = plain[3];
    for _ in 0..2 {
        w.despawn(low).unwrap();
        low = w.spawn();
    }
    w.despawn(plain[10]).unwrap();
    let mut high = w.spawn();
    if high.index() != 10 {
        // The ECS gave another index: find index 10's next life.
        w.despawn(high).unwrap();
        high = w.spawn();
    }
    assert_eq!((low.index(), high.index()), (3, 10), "{low:?} {high:?}");
    assert!(
        low.generation() > high.generation() && low.to_bits() > high.to_bits(),
        "the generations do not invert the order: {low:?} {high:?}"
    );
    let class = s.server.registry.class("pawn").unwrap();
    for (e, k) in [(low, 1.0), (high, 2.0)] {
        let w = &mut s.server.world;
        w.insert(
            e,
            euc_replication::NetReplicate {
                class,
                template: None,
            },
        )
        .unwrap();
        w.insert(e, Position { x: k, y: k }).unwrap();
    }
    s.server
        .core
        .start_replay(desc(), Box::new(file.clone()))
        .unwrap();
    s.step();
    s.step();
    let server: Vec<u32> = [low, high]
        .iter()
        .map(|e| s.server.core.net_entity(*e).unwrap().to_bits())
        .collect();
    s.server.core.finish_replay().unwrap().unwrap();
    let (mut client, mut world, registry) = player();
    let mut reader = open(&file.bytes(), &registry);
    let first = reader.keyframes().next().unwrap();
    assert_eq!(reader.seek(&mut client, &mut world, first).unwrap(), first);
    while reader.step_into(&mut client, &mut world, 1).unwrap() > 0 {}
    println!(
        "server ids {server:x?}; played {:?}",
        client
            .map()
            .iter()
            .map(|(n, e)| (n, world.get::<Position>(e).cloned()))
            .collect::<Vec<_>>()
    );
    let recorded: Vec<u32> = [1.0f32, 2.0]
        .iter()
        .map(|k| {
            client
                .map()
                .iter()
                .find(|(_, e)| {
                    world
                        .get::<Position>(*e)
                        .is_some_and(|p| (p.x - *k).abs() < 0.1)
                })
                .unwrap()
                .0
                .to_bits()
        })
        .collect();
    assert_eq!(recorded, server, "the recorder's ids are not the server's");
}

/// TRAN-22: the recorder's deltas are the same bytes whether written from the encodings' bits
/// or by value: the same seeded session records the same file both ways.
#[test]
fn deltas_by_value_record_the_same_file() {
    let (bits, manifest, _) = record(0, |_| None, TICKS);
    euc_replication::value_deltas::force(true);
    let (value, by_value, _) = record(0, |_| None, TICKS);
    euc_replication::value_deltas::force(false);
    assert!(manifest.raw_bytes > 0);
    assert_eq!(manifest.raw_bytes, by_value.raw_bytes);
    assert!(
        bits == value,
        "the two delta paths recorded different files"
    );
}

/// C4: recording changes nothing a client is sent. The same session with and without the
/// recorder gives every client the same messages in every step, on a clean link and a lossy
/// one, and the same send reports.
#[test]
fn recording_changes_no_clients_bytes() {
    let run = |recording: bool| {
        let mut scene = Scene::new(2, |i| (i == 1).then(|| lossy(5)));
        scene.s.record = true;
        if recording {
            scene
                .s
                .server
                .core
                .start_replay(desc(), Box::new(File::default()))
                .unwrap();
        }
        let mut reports = Vec::new();
        for _ in 0..700 {
            scene.step();
            reports.push(format!("{:?}", scene.s.last_send));
        }
        let received: Vec<_> = scene.s.clients.iter().map(|c| c.received.clone()).collect();
        (received, reports)
    };
    let (plain, plain_reports) = run(false);
    let (recorded, recorded_reports) = run(true);
    let messages = plain.iter().flatten().flatten().count();
    assert!(messages > 1_000, "{messages} messages");
    assert!(plain == recorded, "a client was sent different bytes");
    assert_eq!(plain_reports, recorded_reports);
}

/// C10: a replay client holds, at every tick, exactly what a live spectator (no team, owning
/// nothing, on a clean link) held at that tick; and the state at each keyframe is the server's
/// public state there.
#[test]
fn playback_matches_a_live_spectator_at_every_tick() {
    let mut scene = Scene::new(2, |_| None);
    let file = File::default();
    scene
        .s
        .server
        .core
        .start_replay(desc(), Box::new(file.clone()))
        .unwrap();
    // Client 1 is the spectator: client 0 is given an entity at tick 150.
    let mut live: Vec<(u64, ReplicatedState, ReplicatedState)> = Vec::new();
    for _ in 0..TICKS {
        scene.step();
        if let Some(conn) = scene.s.server_conn(1) {
            let view = scene
                .s
                .server
                .core
                .view(&scene.s.server.world, conn)
                .unwrap();
            let held = scene.s.clients[1].core.state(&scene.s.clients[1].world);
            live.push((scene.s.tick, view, held));
        }
    }
    scene.s.server.core.finish_replay().unwrap().unwrap();
    let bytes = file.bytes();
    let (mut client, mut world, registry) = player();
    let mut reader = open(&bytes, &registry);
    // The spectator takes a few ticks to connect and be sent the scene. From the first tick it
    // holds what the server's view of it says, every tick is compared: the replay client holds
    // exactly what the live one held.
    let synced = live
        .iter()
        .position(|(_, view, held)| !held.is_empty() && held == view)
        .unwrap();
    let first = live[synced].0;
    assert!(first < 40, "the spectator held the scene at {first}");
    assert_eq!(reader.seek(&mut client, &mut world, first).unwrap(), first);
    for (tick, view, held) in &live[synced..] {
        if *tick > first {
            assert_eq!(reader.step_into(&mut client, &mut world, 1).unwrap(), 1);
        }
        assert_eq!(reader.tick(), Some(*tick));
        let replayed = client.state(&world);
        assert!(
            replayed == *held,
            "tick {tick}: the replay differs from the live spectator at {:?}",
            replayed.first_difference(held)
        );
        assert!(held == view, "tick {tick}: the live spectator fell behind");
    }
    assert!(live.len() - synced > 1_100);
    assert_eq!(reader.step_into(&mut client, &mut world, 5).unwrap(), 0);
}

/// An app running the `ReplayPlayback` role (REPL-27) on its own world, with no transport
/// plugin: the plugin, its world and the endpoint the host holds (never used).
fn playback_app() -> (
    euc_kernel::App,
    euc_replication::ReplicationPlugin,
    Arc<Mutex<World>>,
) {
    use euc_replication::{NetRole, ReplicationHost, ReplicationPlugin, REPLICATION_PLUGIN};
    use euc_transport::{Endpoint, EndpointDesc, LoopbackNet, TransportEvents};
    let (world, registry) = world_with(&rpc_builder());
    let world = Arc::new(Mutex::new(world));
    let endpoint = Endpoint::loopback(
        EndpointDesc::client(PROTOCOL, layout()),
        &LoopbackNet::new(),
        addr(41_500),
    )
    .unwrap();
    let host = ReplicationHost::new(
        Arc::clone(&world),
        Arc::new(Mutex::new(endpoint)),
        Arc::new(Mutex::new(TransportEvents::default())),
        registry,
    )
    .unwrap();
    let plugin = ReplicationPlugin::new(NetRole::ReplayPlayback, host).unwrap();
    let mut app = euc_kernel::App::new(euc_kernel::AppDesc::default()).unwrap();
    // Playback needs no transport: the plugin is added alone.
    app.add_plugin(&plugin).unwrap();
    assert_eq!(app.plugins(), &[REPLICATION_PLUGIN]);
    (app, plugin, world)
}

/// The file played by `step_into` directly: the tick and the client's state after each step.
fn stepped(bytes: &[u8]) -> Vec<(u64, ReplicatedState)> {
    let (mut client, mut world, registry) = player();
    let mut reader = open(bytes, &registry);
    let mut out = Vec::new();
    while reader.step_into(&mut client, &mut world, 1).unwrap() == 1 {
        out.push((reader.tick().unwrap(), client.state(&world)));
    }
    out
}

/// REPL-27: a recorded session played by the plugin in an app equals the same file played by
/// `step_into` directly, at every tick, one recorded tick a kernel tick; at the end it stays on
/// the last tick.
#[test]
fn the_playback_plugin_plays_what_step_into_plays_at_every_tick() {
    let (bytes, _, _) = record(0, |_| None, TICKS);
    let direct = stepped(&bytes);
    assert_eq!(direct.len() as u64, TICKS);
    let (mut app, plugin, world) = playback_app();
    let player = plugin.player().unwrap();
    player
        .lock()
        .unwrap()
        .open(ReplaySource::Bytes(bytes.into()))
        .unwrap();
    for (tick, state) in &direct {
        app.step_ticks(1);
        let player = player.lock().unwrap();
        assert_eq!(player.tick(), Some(*tick));
        let played = player.client().state(&world.lock().unwrap());
        assert!(
            played == *state,
            "tick {tick}: the plugin differs at {:?}",
            played.first_difference(state)
        );
    }
    app.step_ticks(3);
    let player = player.lock().unwrap();
    assert!(player.ended());
    assert_eq!(player.tick(), Some(direct.last().unwrap().0));
    assert!(player.last_error().is_none());
}

/// REPL-27: a seek while playing lands at the next kernel tick and playing goes on from there,
/// backwards as well as forwards; a pause holds the tick, and a seek while paused still lands.
#[test]
fn a_seek_while_playing_and_a_pause() {
    let (bytes, _, _) = record(0, |_| None, TICKS);
    let direct = stepped(&bytes);
    let at = |tick: u64| &direct.iter().find(|(t, _)| *t == tick).unwrap().1;
    let first = direct[0].0;
    let (mut app, plugin, world) = playback_app();
    let player = plugin.player().unwrap();
    player
        .lock()
        .unwrap()
        .open(ReplaySource::Bytes(bytes.into()))
        .unwrap();
    let check = |tick: u64| {
        let player = player.lock().unwrap();
        assert_eq!(player.tick(), Some(tick));
        assert!(
            player.client().state(&world.lock().unwrap()) == *at(tick),
            "tick {tick}"
        );
    };
    app.step_ticks(100);
    check(first + 99);
    for target in [first + 700, first + 40] {
        player.lock().unwrap().seek(target);
        app.step_ticks(1);
        check(target);
        app.step_ticks(5);
        check(target + 5);
    }
    player.lock().unwrap().pause();
    app.step_ticks(10);
    check(first + 45);
    player.lock().unwrap().seek(first + 900);
    app.step_ticks(3);
    check(first + 900);
    player.lock().unwrap().resume();
    app.step_ticks(2);
    check(first + 902);
    // A seek before the file is reported and pauses playback.
    player.lock().unwrap().seek(0);
    app.step_ticks(1);
    let p = player.lock().unwrap();
    assert!(p.is_paused());
    assert!(p.last_error().is_some());
    drop(p);
    // A paused tick keeps it, and a seek that lands clears it.
    app.step_ticks(1);
    assert!(player.lock().unwrap().last_error().is_some());
    player.lock().unwrap().seek(first + 10);
    app.step_ticks(1);
    check(first + 10);
    assert!(player.lock().unwrap().last_error().is_none());
}

/// GAME-77: a replayed RPC is in its inbox for the tick that delivers it and gone by the next, as a
/// live client's is, on a paused tick too.
#[test]
fn a_replayed_rpc_is_there_for_one_tick() {
    let (bytes, _, _) = record(0, |_| None, TICKS);
    let (mut app, plugin, world) = playback_app();
    let player = plugin.player().unwrap();
    let file = ReplaySource::Bytes(bytes.into());
    player.lock().unwrap().open(file).unwrap();
    let waves = || {
        let world = world.lock().unwrap();
        let inbox = world.resource::<euc_replication::RpcInbox<Wave>>();
        inbox.map_or(0, |inbox| inbox.received().len())
    };
    let mut seen = 0;
    for _ in 0..TICKS {
        app.step_ticks(1);
        let here = waves();
        assert!(here <= 1, "{here} at {:?}", player.lock().unwrap().tick());
        if here == 1 && seen == 0 {
            player.lock().unwrap().pause();
            app.step_ticks(1);
            assert_eq!(waves(), 0);
            player.lock().unwrap().resume();
        }
        seen += here;
    }
    assert!(seen > 20, "{seen}");
}

/// REPL-27: a file that fails to open is reported and nothing is applied; a good file opened
/// after it plays.
#[test]
fn a_file_that_fails_to_open_is_reported_and_nothing_is_applied() {
    let (bytes, _, _) = record(0, |_| None, 200);
    let (mut app, plugin, world) = playback_app();
    let player = plugin.player().unwrap();
    let mut damaged = bytes.clone();
    damaged[..8].copy_from_slice(b"notreply");
    let refused = player
        .lock()
        .unwrap()
        .open(ReplaySource::Bytes(damaged.into()));
    assert!(
        matches!(refused, Err(ReplicationError::ReplayFormat(_))),
        "{refused:?}"
    );
    app.step_ticks(20);
    {
        let player = player.lock().unwrap();
        assert!(player.last_error().is_some());
        assert_eq!(player.tick(), None);
        assert!(player.reader().is_none());
        assert!(player.client().state(&world.lock().unwrap()).is_empty());
        assert_eq!(world.lock().unwrap().alive_count(), 0);
    }
    player
        .lock()
        .unwrap()
        .open(ReplaySource::Bytes(bytes.into()))
        .unwrap();
    app.step_ticks(20);
    let player = player.lock().unwrap();
    assert!(player.last_error().is_none());
    assert!(!player.client().state(&world.lock().unwrap()).is_empty());
}

// ---- Files built and taken apart by hand, as the container's doc lays them out. ----

type Tick = (u64, Vec<(u8, Vec<u8>)>);

/// A file's tick records, from [`ReplayReader::records`].
fn parse(records: &[u8]) -> Vec<Tick> {
    let mut ticks = Vec::new();
    let mut at = 0;
    while at < records.len() {
        let tick = u64::from_le_bytes(records[at..at + 8].try_into().unwrap());
        let count = u32::from_le_bytes(records[at + 8..at + 12].try_into().unwrap());
        at += 12;
        let mut messages = Vec::new();
        for _ in 0..count {
            let tag = records[at];
            let len = u32::from_le_bytes(records[at + 1..at + 5].try_into().unwrap()) as usize;
            messages.push((tag, records[at + 5..at + 5 + len].to_vec()));
            at += 5 + len;
        }
        ticks.push((tick, messages));
    }
    ticks
}

fn tick_bytes(ticks: &[Tick]) -> Vec<u8> {
    let mut out = Vec::new();
    for (tick, messages) in ticks {
        out.extend_from_slice(&tick.to_le_bytes());
        out.extend_from_slice(&(messages.len() as u32).to_le_bytes());
        for (tag, bytes) in messages {
            out.push(*tag);
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        }
    }
    out
}

/// One block: its stated length, its frame's length, the frame.
fn block(raw: &[u8]) -> Vec<u8> {
    let mut frame = Vec::new();
    euc_compress::compress_zstd(raw, 3, None, &mut frame).unwrap();
    let mut out = (raw.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&(frame.len() as u32).to_le_bytes());
    out.extend_from_slice(&frame);
    out
}

/// One chunk around `blocks`.
fn chunk_of(first_tick: u64, ticks: u32, blocks: &[u8]) -> Vec<u8> {
    let mut out = b"MRCK".to_vec();
    out.extend_from_slice(&first_tick.to_le_bytes());
    out.extend_from_slice(&ticks.to_le_bytes());
    out.extend_from_slice(&(blocks.len() as u32).to_le_bytes());
    out.extend_from_slice(blocks);
    out
}

/// One chunk holding `ticks`, cut into blocks as the writer cuts them.
fn chunk(ticks: &[Tick]) -> Vec<u8> {
    let raw = tick_bytes(ticks);
    let blocks: Vec<u8> = raw.chunks(BLOCK_BYTES).flat_map(block).collect();
    chunk_of(ticks[0].0, ticks.len() as u32, &blocks)
}

/// A whole file: the header, the chunks, and the index when asked.
fn file_of(header: &[u8], chunks: &[Vec<u8>], firsts: &[u64], index: bool) -> Vec<u8> {
    let mut out = header.to_vec();
    let mut entries = Vec::new();
    for (c, first) in chunks.iter().zip(firsts) {
        entries.push((*first, out.len() as u64));
        out.extend_from_slice(c);
    }
    if index {
        let at = out.len() as u64;
        out.extend_from_slice(b"MRIX");
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (tick, offset) in entries {
            out.extend_from_slice(&tick.to_le_bytes());
            out.extend_from_slice(&offset.to_le_bytes());
        }
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(b"MRND");
    }
    out
}

const HEADER_LEN: usize = 4 + 2 + 2 + 8 + 8 + 2 + 2 + 4 + 16 + 8 + 16 + 1 + "test-build".len();

/// The header of a recording of this registry, and its ticks by chunk.
fn taken_apart(bytes: &[u8]) -> (Vec<u8>, Vec<Vec<Tick>>) {
    let (_, _, registry) = player();
    let mut reader = open(bytes, &registry);
    let keyframes: Vec<u64> = reader.keyframes().collect();
    let ticks = parse(&reader.records(64 << 20).unwrap());
    let mut chunks: Vec<Vec<Tick>> = vec![Vec::new(); keyframes.len()];
    for t in ticks {
        let k = keyframes.partition_point(|k| *k <= t.0) - 1;
        chunks[k].push(t);
    }
    (bytes[..HEADER_LEN].to_vec(), chunks)
}

fn put_together(header: &[u8], chunks: &[Vec<Tick>], index: bool) -> Vec<u8> {
    let firsts: Vec<u64> = chunks.iter().map(|c| c[0].0).collect();
    let built: Vec<Vec<u8>> = chunks.iter().map(|c| chunk(c)).collect();
    file_of(header, &built, &firsts, index)
}

/// Opens and plays a file to its end: the ticks applied, or the first refusal.
fn play(bytes: &[u8]) -> Result<u64, ReplicationError> {
    let (mut world, registry) = world_with(&rpc_builder());
    let channels = euc_replication::ReplicationChannels::from_layout(&layout()).unwrap();
    euc_replication::fuzz::replay_file(&registry, channels, &mut world, bytes)
}

/// A short recording: three chunks of 20 ticks.
fn short() -> Vec<u8> {
    short_with(|_| {})
}

/// Two keyframe records: the keyframe's tick and a fixed word.
fn tick_source(_: &World, tick: u64, out: &mut euc_replication::KeyframeOut) {
    out.push(&tick.to_le_bytes());
    out.push(b"seed");
}

/// [`short`] with a keyframe source, so the file is format version 2 (VOX-16's fuzz seed).
fn short_hooked() -> Vec<u8> {
    short_with(|scene| {
        scene
            .s
            .server
            .core
            .add_keyframe_source("test::TickSeed", tick_source)
            .unwrap();
    })
}

fn short_with(setup: impl FnOnce(&mut Scene)) -> Vec<u8> {
    let mut scene = Scene::new(0, |_| None);
    setup(&mut scene);
    let file = File::default();
    let mut d = desc();
    d.chunk_ticks = Some(20);
    scene
        .s
        .server
        .core
        .start_replay(d, Box::new(file.clone()))
        .unwrap();
    for _ in 0..60 {
        scene.step();
    }
    scene.s.server.core.finish_replay().unwrap().unwrap();
    file.bytes()
}

/// The format is what the container's doc says: a recording taken apart into its ticks and put
/// together again by this file's own writer is the same bytes, index included.
#[test]
fn a_file_taken_apart_and_put_together_is_the_same_bytes() {
    let (bytes, _, _) = record(0, |_| None, TICKS);
    let (header, chunks) = taken_apart(&bytes);
    assert_eq!(chunks.len(), 4);
    // The first keyframe is larger than a block, so a chunk has several.
    assert!(!tick_bytes(&chunks[0]).is_empty());
    assert!(put_together(&header, &chunks, true) == bytes);
    assert_eq!(play(&bytes).unwrap(), TICKS);
}

/// C10: seeking gives the state stepping gives: at a keyframe, one before, one after, mid
/// chunk, the last tick, past the end, and backwards. A seek resets what the client spawned
/// and touches nothing else in the world.
#[test]
fn a_seek_gives_what_stepping_gives_and_resets_only_the_clients_proxies() {
    let (bytes, _, _) = record(0, |_| None, TICKS);
    let (mut stepper, mut stepped_world, registry) = player();
    let mut reader = open(&bytes, &registry);
    let mut by_tick = vec![ReplicatedState::default()];
    for t in 1..=TICKS {
        assert_eq!(
            reader
                .step_into(&mut stepper, &mut stepped_world, 1)
                .unwrap(),
            1
        );
        assert_eq!(reader.tick(), Some(t));
        by_tick.push(stepper.state(&stepped_world));
    }
    assert_eq!(by_tick[95].len(), 6);
    assert_eq!(by_tick[1200].len(), 7);

    let (mut client, mut world, registry) = player();
    let mut reader = open(&bytes, &registry);
    // Something of the viewer's own, which no seek may touch.
    let own = world.spawn();
    world.insert(own, Label(77)).unwrap();
    for &t in &[
        301u64, 300, 302, 1, 2, 450, 901, 1200, 600, 601, 5, 89, 90, 95, 200, 1199,
    ] {
        assert_eq!(reader.seek(&mut client, &mut world, t).unwrap(), t);
        let state = client.state(&world);
        assert!(
            state == by_tick[t as usize],
            "seek to {t} differs at {:?}",
            state.first_difference(&by_tick[t as usize])
        );
        assert_eq!(world.alive_count(), state.len() + 1, "seek to {t}");
        // And it plays on from there.
        if t < TICKS {
            assert_eq!(reader.step_into(&mut client, &mut world, 1).unwrap(), 1);
            assert!(client.state(&world) == by_tick[t as usize + 1], "after {t}");
        }
    }
    assert_eq!(reader.seek(&mut client, &mut world, 5_000).unwrap(), TICKS);
    assert!(client.state(&world) == by_tick[TICKS as usize]);
    assert!(matches!(
        reader.seek(&mut client, &mut world, 0),
        Err(ReplicationError::ReplaySeek { tick: 0 })
    ));
    assert!(world.is_alive(own));
    assert_eq!(world.get::<Label>(own), Some(&Label(77)));
}

/// C5: a delta never reaches back before its chunk's keyframe, and an entity idle past the ring
/// gets a full body. Every entity in every delta group of a chunk was last recorded inside the
/// chunk (a seek into each chunk from an empty client plays it to its end without a missing
/// baseline), and the idle entity's change at tick 200 is a full body.
#[test]
fn deltas_stay_inside_their_chunk_and_the_ring() {
    let (bytes, _, scene) = record(0, |_| None, TICKS);
    let (header, chunks) = taken_apart(&bytes);
    // Each chunk alone is a whole file: nothing in it needs an earlier chunk.
    for c in &chunks {
        let alone = put_together(&header, std::slice::from_ref(c), true);
        assert_eq!(play(&alone).unwrap(), c.len() as u64);
    }
    // The idle entity changed at tick 200, 199 ticks after its spawn: its snapshot is a full
    // body (group offset 0), alone in that tick's first group.
    let idle = scene.s.server.core.net_entity(scene.idle.unwrap()).unwrap();
    let (_, messages) = &chunks[0][199];
    let snapshots: Vec<&Vec<u8>> = messages
        .iter()
        .filter(|(tag, _)| tag >> 2 == 1)
        .map(|(_, b)| b)
        .collect();
    assert!(!snapshots.is_empty());
    let mut found = false;
    for s in snapshots {
        for (offset, net) in snapshot_entities(s) {
            assert!(offset < 128, "a baseline {offset} ticks back");
            if net == idle.index() {
                assert_eq!(offset, 0, "the idle entity was sent as a delta");
                found = true;
            }
        }
    }
    assert!(found, "the idle entity's change is not in tick 200");
    // And no delta anywhere reaches past the ring or before its chunk's first tick.
    for c in &chunks {
        let first = c[0].0;
        for (tick, messages) in c {
            for (tag, bytes) in messages {
                if tag >> 2 == 1 {
                    for (offset, _) in snapshot_entities(bytes) {
                        assert!(offset < 128 && tick - offset >= first, "tick {tick}");
                    }
                }
            }
        }
    }
}

/// Each entity of a `SnapshotMsg` with an empty owner slot: its group's baseline offset and
/// its index. Reads only the structure, skipping bodies by their lengths.
fn snapshot_entities(bytes: &[u8]) -> Vec<(u64, u32)> {
    let mut r = euc_transport::BitReader::new(bytes);
    assert_eq!(r.read_bits(8).unwrap(), 5);
    r.read_bits(64).unwrap();
    assert_eq!(r.read_varuint().unwrap(), 0, "an owner slot");
    let mut out = Vec::new();
    for _ in 0..r.read_varuint().unwrap() {
        let offset = r.read_varuint().unwrap();
        let mut index = 0u64;
        for k in 0..r.read_varuint().unwrap() {
            let step = r.read_varuint().unwrap();
            index = if k == 0 { step } else { index + step + 1 };
            r.read_bits(10).unwrap();
            let mut len = r.read_varuint().unwrap();
            while len > 0 {
                let n = len.min(64) as u32;
                r.read_bits(n).unwrap();
                len -= u64::from(n);
            }
            out.push((offset, index as u32));
        }
    }
    out
}

/// C3: what a log holds. Played back, no proxy ever has an owner-only or team-only component
/// or an owner; and the records hold no `Ownership` message, no owner slot, and no RPC but the
/// multicast, though the session sent `ToClient` RPCs, changed an owner and changed private
/// state throughout.
#[test]
fn nothing_private_is_in_the_log() {
    let (bytes, _, scene) = record(2, |_| None, TICKS);
    // The private things happened.
    let owned = scene.ents[0].unwrap();
    assert!(scene.s.server.world.get::<Owner>(owned).is_some());
    assert_eq!(scene.hints, 12);
    let (mut client, mut world, registry) = player();
    let private = [
        registry.net_id::<Ammo>().unwrap(),
        registry.net_id::<Secret>().unwrap(),
        registry.net_id::<Plan>().unwrap(),
    ];
    let mut reader = open(&bytes, &registry);
    for t in 1..=TICKS {
        assert_eq!(reader.step_into(&mut client, &mut world, 1).unwrap(), 1);
        for (net, components) in client.state(&world).iter() {
            for (id, _) in components {
                assert!(!private.contains(id), "tick {t}: {net:?} has {id:?}");
            }
            let proxy = client.map().entity(net).unwrap();
            assert!(world.get::<Owner>(proxy).is_none(), "tick {t}");
            assert!(world.get::<Ammo>(proxy).is_none() && world.get::<Plan>(proxy).is_none());
        }
        assert!(client.take_owner_slot().is_none());
    }
    let wave = registry.rpc_id::<Wave>().unwrap();
    let (mut spawns, mut despawns, mut states, mut rpcs, mut snapshots) = (0, 0, 0, 0, 0);
    for (_, messages) in parse(&reader.records(64 << 20).unwrap()) {
        for (tag, bytes) in messages {
            match (tag >> 2, bytes[0]) {
                (0, 2) => spawns += 1,
                (0, 3) => despawns += 1,
                (0, 4) => states += 1,
                (0, 8) => {
                    let mut r = euc_transport::BitReader::new(&bytes);
                    r.read_bits(8).unwrap();
                    r.read_bits(64).unwrap();
                    assert_eq!(r.read_bits(16).unwrap() as u16, wave, "an RPC but `Wave`");
                    rpcs += 1;
                }
                (1, 5) => {
                    snapshot_entities(&bytes);
                    snapshots += 1;
                }
                other => panic!("a message of channel and kind {other:?}"),
            }
        }
    }
    assert_eq!(rpcs, TICKS / 45);
    assert!(spawns >= 8 + 6 * 3 && despawns == 1 && states > 40 && snapshots > 1_000);
}

#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Debug,
    PartialEq,
)]
#[replicated(stream = event, condition = All)]
pub struct PlayerName(pub u32);
impl euc_ecs::Component for PlayerName {}

#[euc_replication::rpc(multicast, reliable)]
#[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub struct ChatLine {
    pub id: u8,
}

/// C3: deny by default. A public component and a multicast RPC whose names read as personal
/// data stop a recording from starting until each is in `exclude` or `public`; an excluded one
/// is not in the log and a public one is; an `exclude` entry that names nothing is refused.
#[test]
fn a_personal_name_refuses_to_start_until_it_is_listed() {
    let mut b = rpc_builder();
    b.register::<PlayerName>().unwrap();
    b.register_rpc::<ChatLine>().unwrap();
    let name = <PlayerName as euc_replication::Replicated>::NAME.to_string();
    let chat = <ChatLine as euc_replication::Rpc>::NAME.to_string();
    assert!(reads_as_personal(&name) && reads_as_personal(&chat));
    // The fixtures' own names do not read as personal, `rpc::Chat` aside, which goes to the
    // server and so is never in a log.
    let run = |exclude: &[&String], public: &[&String]| {
        let mut s = Session::with_builder(0, |_| None, &b);
        let mut d = desc();
        d.exclude = exclude.iter().map(|s| s.to_string()).collect();
        d.public = public.iter().map(|s| s.to_string()).collect();
        let file = File::default();
        s.server.core.start_replay(d, Box::new(file.clone()))?;
        let e = s.spawn();
        s.server
            .world
            .insert(e, Position { x: 1.0, y: 2.0 })
            .unwrap();
        s.server.world.insert(e, PlayerName(41)).unwrap();
        s.step();
        let net = s.server.core.net_entity(e).unwrap();
        s.server.world.insert(e, PlayerName(42)).unwrap();
        s.server.core.multicast(net, ChatLine { id: 9 }).unwrap();
        s.step();
        s.server.core.finish_replay().unwrap().unwrap();
        // Played back: whether the proxy has the name, and whether the RPC arrived.
        let (mut world, registry) = world_with(&b);
        let channels = euc_replication::ReplicationChannels::from_layout(&layout()).unwrap();
        let mut client = ReplicationClient::new(Arc::clone(&registry), channels);
        let mut reader = open(&file.bytes(), &registry);
        assert_eq!(reader.step_into(&mut client, &mut world, 9).unwrap(), 2);
        let proxy = client.map().entity(net).unwrap();
        let id = registry.rpc_id::<ChatLine>().unwrap();
        let rpcs = parse(&reader.records(1 << 20).unwrap())
            .iter()
            .flat_map(|(_, m)| m.iter())
            .filter(|(_, bytes)| {
                let mut r = euc_transport::BitReader::new(bytes);
                r.read_bits(8).unwrap() == 8
                    && r.read_bits(64).is_ok()
                    && r.read_bits(16).unwrap() as u16 == id
            })
            .count();
        Ok::<_, ReplicationError>((world.get::<PlayerName>(proxy).cloned(), rpcs))
    };
    match run(&[], &[]) {
        Err(ReplicationError::ReplayPrivacy(names)) => {
            let mut expected = vec![name.clone(), chat.clone()];
            expected.sort();
            assert_eq!(names, expected);
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        run(&[&name], &[]),
        Err(ReplicationError::ReplayPrivacy(n)) if n == [chat.clone()]
    ));
    assert!(matches!(
        run(&[], &[&chat]),
        Err(ReplicationError::ReplayPrivacy(n)) if n == [name.clone()]
    ));
    // Both excluded: neither is in the log.
    assert_eq!(run(&[&name, &chat], &[]).unwrap(), (None, 0));
    // Both public on purpose: both are.
    assert_eq!(
        run(&[], &[&name, &chat]).unwrap(),
        (Some(PlayerName(42)), 1)
    );
    // One each way.
    assert_eq!(run(&[&name], &[&chat]).unwrap(), (None, 1));
    assert_eq!(run(&[&chat], &[&name]).unwrap(), (Some(PlayerName(42)), 0));
    // A typo in `exclude` cannot record what it meant to leave out.
    let typo = "game::PlayerNmae".to_string();
    assert!(matches!(
        run(&[&typo, &chat], &[&name]),
        Err(ReplicationError::ReplayExclude(n)) if n == [typo.clone()]
    ));
}

/// REPL-29: a field whose name reads as personal, in a nested type too.
#[derive(euc_reflect::Reflect, euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub struct Holder {
    pub user_id: u32,
    pub level: u8,
}

/// REPL-29: a public component whose type name is innocent and whose fields are not.
#[derive(
    euc_reflect::Reflect,
    euc_transport::NetCodec,
    euc_replication::Replicated,
    Clone,
    Debug,
    PartialEq,
)]
#[replicated(stream = event, condition = All)]
pub struct PawnCard {
    pub display_name: u32,
    pub holder: Holder,
    pub score: u16,
}
impl euc_ecs::Component for PawnCard {}

/// REPL-29: a multicast RPC whose type name is innocent and one of whose fields is not.
#[euc_replication::rpc(multicast, reliable)]
#[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub struct Shout {
    pub volume: u8,
    pub email_hash: u32,
}

/// REPL-29: the privacy check reads field names, nested types and multicast RPC fields, names
/// every offending field, and `exclude` and `public` each clear a type.
#[test]
fn a_personal_field_name_refuses_to_start_and_is_named() {
    let mut b = rpc_builder();
    b.register::<PawnCard>().unwrap();
    b.register_rpc::<Shout>().unwrap();
    let card = <PawnCard as euc_replication::Replicated>::NAME.to_string();
    let shout = <Shout as euc_replication::Rpc>::NAME.to_string();
    assert!(!reads_as_personal(&card) && !reads_as_personal(&shout));
    let start = |exclude: &[&String], public: &[&String]| {
        let mut s = Session::with_builder(0, |_| None, &b);
        let mut d = desc();
        d.exclude = exclude.iter().map(|s| s.to_string()).collect();
        d.public = public.iter().map(|s| s.to_string()).collect();
        s.server.core.start_replay(d, Box::new(File::default()))
    };
    match start(&[], &[]) {
        Err(ReplicationError::ReplayPrivacy(names)) => assert_eq!(
            names,
            [
                format!("{card}.display_name"),
                format!("{card}.holder.user_id"),
                format!("{shout}.email_hash"),
            ]
        ),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        start(&[&card], &[]),
        Err(ReplicationError::ReplayPrivacy(n)) if n == [format!("{shout}.email_hash")]
    ));
    assert!(matches!(
        start(&[], &[&shout]),
        Err(ReplicationError::ReplayPrivacy(n)) if n.len() == 2 && n[0].starts_with(&card)
    ));
    assert!(start(&[&card], &[&shout]).is_ok());
    assert!(start(&[&card, &shout], &[]).is_ok());
    assert!(start(&[], &[&card, &shout]).is_ok());
    // `#[rpc]` describes the fields: names and types as written, in order.
    assert_eq!(
        <Shout as euc_replication::Rpc>::FIELDS,
        Some(&["volume", "u8", "email_hash", "u32"][..])
    );
}

/// PR #626 review S1: a multicast RPC whose field is a reflected type with a personal field.
#[euc_replication::rpc(multicast, reliable)]
#[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub struct ProbeShout {
    pub who: Holder,
    pub volume: u8,
}

/// A field type that is not reflected, so the check cannot read it.
#[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub struct Blob {
    pub n: u8,
}

/// PR #626 review S1: a multicast RPC whose fields are an enum variant's, one plain and one
/// not reflected.
#[euc_replication::rpc(multicast, reliable)]
#[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
pub enum ProbeSignal {
    At(euc_replication::NetEntity),
    Carry { blob: Blob },
}

/// REPL-29, PR #626 review S1: a multicast RPC's nested types are read as a component's are,
/// and a field whose type is neither reflected nor plain is refused until the RPC is listed.
/// The first case recorded with no refusal before the review's fix.
#[test]
fn a_multicast_rpc_is_refused_for_a_personal_field_in_a_nested_type() {
    let shout = <ProbeShout as euc_replication::Rpc>::NAME.to_string();
    let signal = <ProbeSignal as euc_replication::Rpc>::NAME.to_string();
    let start = |rpc: &dyn Fn(&mut euc_replication::ReplicationRegistryBuilder),
                 public: &[&String]| {
        let mut b = rpc_builder();
        rpc(&mut b);
        let mut s = Session::with_builder(0, |_| None, &b);
        let mut d = desc();
        d.public = public.iter().map(|s| s.to_string()).collect();
        s.server.core.start_replay(d, Box::new(File::default()))
    };
    let probe = |b: &mut euc_replication::ReplicationRegistryBuilder| {
        b.register_rpc::<ProbeShout>().unwrap();
    };
    assert!(matches!(
        start(&probe, &[]),
        Err(ReplicationError::ReplayPrivacy(n)) if n == [format!("{shout}.who.user_id")]
    ));
    assert!(start(&probe, &[&shout]).is_ok());
    let types = <ProbeShout as euc_replication::Rpc>::field_types().unwrap();
    let read: Vec<_> = types
        .iter()
        .map(|t| (t.at, t.type_name, t.info.map(|i| i.name)))
        .collect();
    assert_eq!(
        read,
        [
            ("who", "Holder", Some("Holder")),
            ("volume", "u8", Some("u8"))
        ]
    );
    let signal_rpc = |b: &mut euc_replication::ReplicationRegistryBuilder| {
        b.register_rpc::<ProbeSignal>().unwrap();
    };
    assert!(matches!(
        start(&signal_rpc, &[]),
        Err(ReplicationError::ReplayPrivacy(n))
            if n == [format!("{signal}.Carry.blob (type Blob not reflected)")]
    ));
    assert!(start(&signal_rpc, &[&signal]).is_ok());
}

/// REPL-29: a hand-written multicast RPC does not describe its fields, so it is refused from a
/// recording until it is listed.
#[test]
fn a_multicast_rpc_without_described_fields_is_refused() {
    #[derive(euc_transport::NetCodec, Clone, Debug, PartialEq)]
    pub struct Bare {
        pub n: u8,
    }
    impl euc_replication::Rpc for Bare {
        const NAME: &'static str = "replay_tests::Bare";
        const DIRECTION: euc_replication::RpcDirection = euc_replication::RpcDirection::Multicast;
        const RELIABLE: bool = true;
        const MAX_PER_SECOND: u16 = 0;
    }
    let mut b = rpc_builder();
    b.register_rpc::<Bare>().unwrap();
    let start = |public: &[&str]| {
        let mut s = Session::with_builder(0, |_| None, &b);
        let mut d = desc();
        d.public = public.iter().map(|s| s.to_string()).collect();
        s.server.core.start_replay(d, Box::new(File::default()))
    };
    assert!(matches!(
        start(&[]),
        Err(ReplicationError::ReplayPrivacy(n)) if n == ["replay_tests::Bare (fields not described)"]
    ));
    assert!(start(&["replay_tests::Bare"]).is_ok());
}

/// Recording needs the delta mode, one recording at a time, and a sane keyframe interval and
/// build id.
#[test]
fn a_recording_that_cannot_start_says_why() {
    let start = |tweak: &dyn Fn(&mut Session, &mut ReplayDesc)| {
        let mut s = Session::with_builder(0, |_| None, &rpc_builder());
        let mut d = desc();
        tweak(&mut s, &mut d);
        s.server.core.start_replay(d, Box::new(File::default()))
    };
    assert!(start(&|_, _| {}).is_ok());
    for bad in [
        start(&|s, _| s.set_mode(SendMode::FullState)),
        start(&|s, _| {
            s.server
                .core
                .start_replay(desc(), Box::new(File::default()))
                .unwrap()
        }),
        start(&|_, d| d.chunk_ticks = Some(0)),
        start(&|_, d| d.chunk_ticks = Some(MAX_CHUNK_TICKS + 1)),
        start(&|_, d| d.build_id = "b".repeat(65)),
    ] {
        assert!(
            matches!(bad, Err(ReplicationError::ReplayStart(_))),
            "{bad:?}"
        );
    }
    assert!(start(&|_, d| d.chunk_ticks = Some(MAX_CHUNK_TICKS)).is_ok());
    // No recording: no status and nothing to finish.
    let mut s = Session::with_builder(0, |_| None, &rpc_builder());
    assert!(s.server.core.replay_status().is_none());
    assert!(s.server.core.finish_replay().is_none());
    // Started and finished before any tick: a header and an empty index, which opens.
    let file = File::default();
    s.server
        .core
        .start_replay(desc(), Box::new(file.clone()))
        .unwrap();
    assert!(s.server.core.replay_status().unwrap().recording);
    let manifest = s.server.core.finish_replay().unwrap().unwrap();
    assert_eq!((manifest.ticks, manifest.chunks), (0, 0));
    assert_eq!(play(&file.bytes()).unwrap(), 0);
}

// ---- Hostile and damaged files: errors, never panics (C8, C9). ----

/// One world and registry for many files.
struct Player {
    world: World,
    registry: Arc<ReplicationRegistry>,
}

impl Player {
    fn new() -> Self {
        let (world, registry) = world_with(&rpc_builder());
        Player { world, registry }
    }

    fn play(&mut self, bytes: &[u8]) -> Result<u64, ReplicationError> {
        let channels = euc_replication::ReplicationChannels::from_layout(&layout()).unwrap();
        let played =
            euc_replication::fuzz::replay_file(&self.registry, channels, &mut self.world, bytes);
        assert_eq!(self.world.alive_count(), 0, "a played file left entities");
        played
    }

    /// Whether the file opens, whether its index was unusable, and what playing it gives.
    fn opened(&mut self, bytes: &[u8]) -> Option<(bool, Result<u64, ReplicationError>)> {
        let recovered = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &self.registry)
            .ok()?
            .recovered();
        Some((recovered, self.play(bytes)))
    }
}

fn empty(tick: u64) -> Tick {
    (tick, Vec::new())
}

/// The header checks: each is refused when the file is opened, before anything is spawned.
#[test]
fn a_header_of_another_format_version_or_registry_is_refused() {
    let good = short()[..HEADER_LEN].to_vec();
    let (_, _, registry) = player();
    let open = |bytes: &[u8]| ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry);
    let with = |at: usize, bytes: &[u8]| {
        let mut h = good.clone();
        h[at..at + bytes.len()].copy_from_slice(bytes);
        h
    };
    assert!(open(&good).is_ok());
    let format = |bytes: &[u8], what: &str| match open(bytes) {
        Err(ReplicationError::ReplayFormat(why)) => assert!(why.contains(what), "{why}"),
        other => panic!("{what}: {other:?}"),
    };
    format(&with(0, b"NOPE"), "not a replay");
    format(b"", "not a replay");
    // Version 2 is a hooked file (REPL-41): this reader takes it, and refuses the next.
    assert!(matches!(
        open(&with(4, &3u16.to_le_bytes())),
        Err(ReplicationError::ReplayVersion {
            what: "container",
            local: 2,
            found: 3
        })
    ));
    // A version 1 header marked 2 has no source table after it.
    assert!(matches!(
        open(&with(4, &2u16.to_le_bytes())),
        Err(ReplicationError::ReplayFormat(_))
    ));
    assert!(matches!(
        open(&with(6, &(WIRE_VERSION + 1).to_le_bytes())),
        Err(ReplicationError::ReplayVersion { what: "wire", .. })
    ));
    let mut schema = good.clone();
    schema[8] ^= 1;
    assert!(matches!(
        open(&schema),
        Err(ReplicationError::ReplaySchema {
            what: "registry",
            ..
        })
    ));
    let mut classes = good.clone();
    classes[16] ^= 1;
    assert!(matches!(
        open(&classes),
        Err(ReplicationError::ReplaySchema {
            what: "class table",
            ..
        })
    ));
    format(&with(28, &0u32.to_le_bytes()), "chunk length");
    format(
        &with(28, &(MAX_CHUNK_TICKS + 1).to_le_bytes()),
        "chunk length",
    );
    format(&with(72, &[65]), "build id over 64");
    format(&with(73, &[0xff]), "UTF-8");
    for len in 0..HEADER_LEN {
        assert!(
            matches!(open(&good[..len]), Err(ReplicationError::ReplayFormat(_))),
            "a header cut at {len}"
        );
    }
}

/// The container's caps and checks, one refusal each.
#[test]
fn a_block_or_record_past_a_limit_is_refused() {
    let h = short()[..HEADER_LEN].to_vec();
    let one = |blocks: &[u8], ticks: u32| file_of(&h, &[chunk_of(1, ticks, blocks)], &[1], true);
    let records = |raw: &[u8], ticks: u32| one(&block(raw), ticks);
    let mut p = Player::new();
    assert_eq!(
        p.play(&records(&tick_bytes(&[empty(1), empty(2)]), 2))
            .unwrap(),
        2
    );
    let mut refused = |bytes: &[u8], what: &str| {
        let why = match p.play(bytes) {
            Err(ReplicationError::ReplayFormat(why)) => why,
            Err(ReplicationError::Protocol { detail }) => detail.to_string(),
            Err(ReplicationError::Decode(e)) => format!("decode: {e}"),
            other => panic!("expected a refusal for `{what}`, got {other:?}"),
        };
        assert!(why.contains(what), "refused for `{why}`, not `{what}`");
    };

    // Blocks.
    refused(&records(&vec![0; MAX_BLOCK_BYTES + 1], 1), "over 64 KB");
    let two = block(&tick_bytes(&[empty(1)]));
    let mut zero = two.clone();
    zero[..4].copy_from_slice(&0u32.to_le_bytes());
    refused(&one(&zero, 1), "zero bytes");
    let mut other_size = two.clone();
    other_size[..4].copy_from_slice(&24u32.to_le_bytes());
    refused(&one(&other_size, 1), "states another size");
    let mut long = two.clone();
    let comp = u32::from_le_bytes(long[4..8].try_into().unwrap());
    long[4..8].copy_from_slice(&(comp + 1).to_le_bytes());
    refused(&one(&long, 1), "longer than its chunk");
    let mut garbage = two.clone();
    for b in &mut garbage[8..] {
        *b = 0x5a;
    }
    refused(&one(&garbage, 1), "a bad block");
    // A bomb: a tiny frame that states 64 KB but a length field that says less, and one that
    // states far more than the cap.
    let mut bomb = block(&vec![0; MAX_BLOCK_BYTES]);
    assert!(bomb.len() < 200);
    bomb[..4].copy_from_slice(&((MAX_BLOCK_BYTES as u32) * 1024).to_le_bytes());
    refused(&one(&bomb, 1), "over 64 KB");

    // Tick records.
    refused(
        &records(&tick_bytes(&[empty(1), empty(1)]), 2),
        "out of order",
    );
    refused(&records(&tick_bytes(&[empty(2)]), 1), "out of order");
    let mut many = 1u64.to_le_bytes().to_vec();
    many.extend_from_slice(&(MAX_TICK_MESSAGES + 1).to_le_bytes());
    refused(&records(&many, 1), "too many messages");
    let mut big = 1u64.to_le_bytes().to_vec();
    big.extend_from_slice(&1u32.to_le_bytes());
    big.push(0);
    big.extend_from_slice(&(MAX_REPLAY_MESSAGE_BYTES as u32 + 1).to_le_bytes());
    refused(&records(&big, 1), "over the live limit");
    refused(
        &records(&tick_bytes(&[empty(1)]), 2),
        "ends inside a record",
    );
    let mut promised = 1u64.to_le_bytes().to_vec();
    promised.extend_from_slice(&1u32.to_le_bytes());
    refused(&records(&promised, 1), "ends inside a record");
    refused(
        &records(&tick_bytes(&[empty(1), empty(2)]), 1),
        "bytes after",
    );

    // Messages.
    let despawn = message(|w| {
        w.write_bits(3, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_bits(0, 32).unwrap();
    });
    for tag in [3u8, 3 << 2, 1 << 4, 0x80] {
        refused(
            &records(&tick_bytes(&[(1, vec![(tag, despawn.clone())])]), 1),
            "unknown tag",
        );
    }
    refused(
        &records(&tick_bytes(&[(1, vec![(0, despawn.clone())])]), 1),
        "`Despawn` of an unknown entity",
    );
    let ownership = message(|w| {
        w.write_bits(7, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_bits(0, 32).unwrap();
        w.write_bool(true).unwrap();
        w.write_bits(1, 64).unwrap();
    });
    refused(
        &records(&tick_bytes(&[(1, vec![(0, ownership)])]), 1),
        "`Ownership` in a replay",
    );
    // REPL-10: a record never carries a `SpawnBatch` (kind 9), and no tag names `blob`.
    let batch = message(|w| {
        w.write_bits(9, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_bits(0, 32).unwrap();
        w.write_bits(0, 32).unwrap();
        w.write_bits(0, 16).unwrap();
    });
    refused(
        &records(&tick_bytes(&[(1, vec![(0, batch)])]), 1),
        "`SpawnBatch`",
    );
    let slot = message(|w| {
        w.write_bits(5, 8).unwrap();
        w.write_bits(1, 64).unwrap();
        w.write_varuint(1).unwrap();
        w.write_bits(0xab, 8).unwrap();
        w.write_varuint(0).unwrap();
        w.write_varuint(0).unwrap();
    });
    refused(
        &records(&tick_bytes(&[(1, vec![(1 << 2, slot)])]), 1),
        "owner slot in a replay",
    );
    let hello = hello(WIRE_VERSION, 0, 0, 60, 1);
    refused(
        &records(&tick_bytes(&[(1, vec![(0, hello)])]), 1),
        "a second `Hello`",
    );
    let truncated_snapshot = vec![5u8, 1, 0];
    refused(
        &records(&tick_bytes(&[(1, vec![(1 << 2, truncated_snapshot)])]), 1),
        "",
    );

    // A chunk header that is not one ends the scan: the file opens with no chunk.
    for ticks in [0, MAX_CHUNK_TICKS + 1] {
        let bytes = one(&two, ticks);
        let (recovered, played) = Player::new().opened(&bytes).unwrap();
        assert!(recovered);
        assert_eq!(played.unwrap(), 0);
    }
}

/// C5: a delta whose baseline the client does not hold is an error in a replay, not a nack.
/// With a chunk's keyframe bodies removed, the deltas after it have nothing to stand on.
#[test]
fn a_delta_without_its_baseline_is_refused() {
    let (header, mut chunks) = taken_apart(&short());
    assert_eq!(play(&put_together(&header, &chunks, true)).unwrap(), 60);
    let before = chunks[1][0].1.len();
    chunks[1][0].1.retain(|(tag, _)| tag >> 2 != 1);
    assert!(chunks[1][0].1.len() < before);
    match play(&put_together(&header, &chunks, true)) {
        Err(ReplicationError::Protocol { detail }) => {
            assert!(detail.contains("without its baseline"), "{detail}")
        }
        other => panic!("{other:?}"),
    }
}

/// C9: a server that crashes leaves a file that opens. Each chunk is written whole with its
/// own header, so a file cut anywhere plays every complete chunk before the cut and says it was
/// recovered; so does a file whose index is damaged. Cut at every length, it never panics.
#[test]
fn a_file_cut_by_a_crash_plays_its_complete_chunks() {
    let bytes = short();
    let (header, chunks) = taken_apart(&bytes);
    assert_eq!(chunks.len(), 3);
    // Where each chunk ends.
    let mut ends = Vec::new();
    let mut at = header.len();
    for c in &chunks {
        at += chunk(c).len();
        ends.push(at);
    }
    let mut p = Player::new();
    assert!(!p.opened(&bytes).unwrap().0);
    for len in 0..bytes.len() {
        let complete = ends.iter().filter(|e| **e <= len).count() as u64;
        match p.opened(&bytes[..len]) {
            None => assert!(len < header.len(), "a file cut at {len} did not open"),
            Some((recovered, played)) => {
                assert!(recovered, "cut at {len}");
                assert_eq!(played.unwrap(), 20 * complete, "cut at {len}");
            }
        }
    }
    // The index gone, and the index wrong: every chunk still plays.
    let (recovered, played) = p.opened(&bytes[..ends[2]]).unwrap();
    assert!(recovered);
    assert_eq!(played.unwrap(), 60);
    for at in ends[2]..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0x10;
        let (recovered, played) = p.opened(&damaged).unwrap();
        assert!(recovered, "index byte {at}");
        assert_eq!(played.unwrap(), 60, "index byte {at}");
    }
    // A chunk damaged in the middle of the file: the index no longer matches, the scan stops
    // there, and what plays is what came before.
    let mut damaged = bytes.clone();
    damaged[ends[0]] ^= 0xff;
    let (recovered, played) = p.opened(&damaged).unwrap();
    assert!(recovered);
    assert_eq!(played.unwrap(), 20);
}

/// C8: every single-byte change to a small file, and seeded random bytes after a good header,
/// are an error or a shorter replay, never a panic. `tests/alloc.rs` runs the same sweep under
/// the allocation counter.
#[test]
fn a_damaged_file_never_panics() {
    let bytes = short();
    let mut p = Player::new();
    let mut refusals = 0;
    for at in 0..bytes.len() {
        for mask in [0x01u8, 0x10, 0x80, 0xff] {
            let mut damaged = bytes.clone();
            damaged[at] ^= mask;
            if !matches!(p.opened(&damaged), Some((_, Ok(_)))) {
                refusals += 1;
            }
        }
    }
    // Most changes are caught; one inside a compressed frame may decode to other valid bytes.
    assert!(refusals > bytes.len(), "{refusals} of {}", 4 * bytes.len());
    let mut rng = Rng(0x09);
    for _ in 0..2_000 {
        let mut noise = bytes[..HEADER_LEN].to_vec();
        if rng.chance(50) {
            noise.extend_from_slice(b"MRCK");
            noise.extend_from_slice(&1u64.to_le_bytes());
        }
        for _ in 0..rng.below(300) {
            noise.push(rng.next_u64() as u8);
        }
        let _ = p.opened(&noise);
    }
}

/// Batch 15 done sweep, H3: an index and a chunk that agree on a first tick so near `u64::MAX`
/// that the chunk's ticks run past it are not trusted, and opening the file never panics (a
/// debug build's overflow check included): the reader scans instead.
#[test]
fn a_chunk_whose_ticks_run_past_the_last_tick_never_panics() {
    let header = short()[..HEADER_LEN].to_vec();
    let first = u64::MAX - 1;
    let raw = tick_bytes(&[empty(first), empty(u64::MAX)]);
    // The chunk claims three ticks: first + 3 - 1 is one past u64::MAX.
    let crafted = chunk_of(first, 3, &block(&raw));
    let bytes = file_of(&header, &[crafted], &[first], true);
    let (_, _, registry) = player();
    let reader = ReplayReader::open(ReplaySource::Bytes(bytes.into()), &registry)
        .expect("the scan reads the chunk");
    assert!(reader.recovered(), "the index was not trusted");
}

/// Batch 15 done sweep, H3: `records` keeps to its limit when the ticks are empty, since each
/// tick's 12-byte header counts too.
#[test]
fn records_keep_to_their_limit_over_empty_ticks() {
    let header = short()[..HEADER_LEN].to_vec();
    let ticks: Vec<Tick> = (1..=100).map(empty).collect();
    let bytes = file_of(&header, &[chunk(&ticks)], &[1], true);
    let (_, _, registry) = player();
    let mut reader = open(&bytes, &registry);
    // Exactly the 100 headers fit in 1,200 bytes.
    assert_eq!(reader.records(1_200).unwrap().len(), 1_200);
    let mut reader = open(&bytes, &registry);
    match reader.records(120) {
        Ok(out) => panic!("{} bytes past a limit of 120", out.len()),
        Err(err) => assert!(
            err.to_string().contains("more records than the limit"),
            "{err}"
        ),
    }
}

/// GAME-77: the last tick is the last recorded one, in a file that leaves tick numbers out too, and
/// asking for it moves nothing. In a last chunk that is damaged it is the last before the damage.
#[test]
fn the_last_tick_is_the_last_one_recorded() {
    let header = short()[..HEADER_LEN].to_vec();
    let chunks = [
        chunk(&[empty(5), empty(6)]),
        chunk(&[empty(10), empty(12), empty(40)]),
    ];
    let bytes = file_of(&header, &chunks, &[5, 10], true);
    let (mut client, mut world, registry) = player();
    let mut reader = open(&bytes, &registry);
    reader.seek(&mut client, &mut world, 5).unwrap();
    assert_eq!(reader.last_tick(), Some(40));
    let mut played = vec![5];
    while reader.step_into(&mut client, &mut world, 1).unwrap() == 1 {
        played.extend(reader.tick());
    }
    assert_eq!(played, [5, 6, 10, 12, 40]);
    let none = file_of(&header, &[], &[], true);
    assert_eq!(open(&none, &registry).last_tick(), None);
    let bad = chunk_of(10, 3, &[9; 40]);
    let bad = file_of(&header, &[chunks[0].clone(), bad], &[5, 10], true);
    let mut reader = open(&bad, &registry);
    assert_eq!(reader.last_tick(), Some(10));
    assert!(reader.seek(&mut client, &mut world, 10).is_err());
    // One tick is whole, and the block with the others is not there.
    let half = [block(&tick_bytes(&[empty(10)])), vec![9; 40]].concat();
    let half = file_of(&header, &[chunk_of(10, 3, &half)], &[10], true);
    assert_eq!(open(&half, &registry).last_tick(), Some(10));
    let half = [block(&tick_bytes(&[empty(10), empty(12)])), vec![9; 40]].concat();
    let half = file_of(&header, &[chunk_of(10, 3, &half)], &[10], true);
    assert_eq!(open(&half, &registry).last_tick(), Some(12));
}

// ---- The writer thread (C6). ----

/// A sink whose writes wait until the gate opens.
struct Gated {
    file: File,
    gate: Arc<(Mutex<bool>, std::sync::Condvar)>,
}

impl Write for Gated {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let (open, wake) = &*self.gate;
        let mut open = open.lock().unwrap();
        while !*open {
            open = wake.wait(open).unwrap();
        }
        self.file.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A scene that records more than a block every tick.
fn heavy(s: &mut Session) -> Vec<Entity> {
    (0..48)
        .map(|_| {
            let e = s.spawn();
            insert_bulk(&mut s.server.world, e, 10, 1);
            e
        })
        .collect()
}

/// C6: the tick never waits for the writer. With the sink stalled, the recording stops once
/// every buffer is at the writer, says why once, and the server keeps ticking; `finish_replay`
/// returns the error; and the file holds the chunks written before, which play.
#[test]
fn a_stalled_writer_stops_the_recording_and_never_the_tick() {
    let mut s = Session::with_builder(0, |_| None, &rpc_builder());
    let ents = heavy(&mut s);
    let file = File::default();
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let mut d = desc();
    d.chunk_ticks = Some(2);
    d.when_behind = WhenBehind::Stop;
    s.server
        .core
        .start_replay(
            d,
            Box::new(Gated {
                file: file.clone(),
                gate: Arc::clone(&gate),
            }),
        )
        .unwrap();
    let mut stopped_at = None;
    for t in 0..200i64 {
        for &e in &ents {
            insert_bulk(&mut s.server.world, e, 10, t + 2);
        }
        s.step();
        assert_eq!(s.last_send.entities, 48);
        let status = s.server.core.replay_status().unwrap();
        if !status.recording && stopped_at.is_none() {
            assert!(
                status.error.as_deref().unwrap().contains("fell behind"),
                "{status:?}"
            );
            stopped_at = Some(t);
        }
    }
    // Eight buffers: it stopped within a few ticks, and the 200 ticks ran.
    assert!(stopped_at.is_some_and(|t| t < 20), "{stopped_at:?}");
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    match s.server.core.finish_replay().unwrap() {
        Err(ReplicationError::ReplayIo(why)) => assert!(why.contains("fell behind"), "{why}"),
        other => panic!("{other:?}"),
    }
    let (world, registry) = world_with(&rpc_builder());
    drop(world);
    let reader = ReplayReader::open(ReplaySource::Bytes(file.bytes().into()), &registry).unwrap();
    assert!(reader.recovered());
    let ticks = reader.duration_ticks();
    assert!(ticks >= 2, "{ticks} ticks were written");
    assert_eq!(play(&file.bytes()).unwrap(), ticks);
}

/// A sink that fails after `left` bytes.
struct Failing {
    file: File,
    left: usize,
}

impl Write for Failing {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > self.left {
            return Err(std::io::Error::other("disk full"));
        }
        self.left -= buf.len();
        self.file.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// C6: an IO error stops the recording with the error, reported by the status and by
/// `finish_replay`; the chunks written before it play.
#[test]
fn a_write_error_stops_the_recording_and_is_reported() {
    let mut s = Session::with_builder(0, |_| None, &rpc_builder());
    let ents = heavy(&mut s);
    let file = File::default();
    let mut d = desc();
    d.chunk_ticks = Some(2);
    s.server
        .core
        .start_replay(
            d,
            Box::new(Failing {
                file: file.clone(),
                left: 60_000,
            }),
        )
        .unwrap();
    let mut error = None;
    for t in 0..2_000i64 {
        for &e in &ents {
            insert_bulk(&mut s.server.world, e, 10, t + 2);
        }
        s.step();
        let status = s.server.core.replay_status().unwrap();
        if !status.recording {
            error = status.error;
            break;
        }
    }
    assert!(error.as_deref().unwrap().contains("disk full"), "{error:?}");
    match s.server.core.finish_replay().unwrap() {
        Err(ReplicationError::ReplayIo(why)) => assert!(why.contains("disk full"), "{why}"),
        other => panic!("{other:?}"),
    }
    let bytes = file.bytes();
    assert!(bytes.len() <= 60_000);
    let mut p = Player::new();
    let (recovered, played) = p.opened(&bytes).unwrap();
    assert!(recovered);
    assert!(played.unwrap() >= 2);
}

/// REPL-28: the replay reader's fuzz seeds (`engine/fuzz/seeds/replay_file/`): the short
/// recording, which plays whole, and the batch 15 H3 case, an index entry and a chunk header
/// that agree on a first tick near `u64::MAX`, which random bytes would not reach; and (VOX-16)
/// the short recording with a keyframe source, format version 2, which plays whole with its
/// records skipped. The checked-in files must match what this test writes today;
/// `EUC_FUZZ_BLESS=1` rewrites them.
#[test]
fn the_replay_fuzz_seeds_are_current() {
    let recording = short();
    assert_eq!(play(&recording).unwrap(), 60);
    let header = recording[..HEADER_LEN].to_vec();
    let first = u64::MAX - 1;
    let raw = tick_bytes(&[empty(first), empty(u64::MAX)]);
    let crafted = chunk_of(first, 3, &block(&raw));
    let near_max = file_of(&header, &[crafted], &[first], true);
    let _ = play(&near_max);
    let hooked = short_hooked();
    assert_eq!(
        u16::from_le_bytes([hooked[4], hooked[5]]),
        2,
        "format version 2"
    );
    assert_eq!(play(&hooked).unwrap(), 60);
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fuzz/seeds/replay_file");
    let bless = std::env::var_os("EUC_FUZZ_BLESS").is_some();
    for (name, bytes) in [
        ("short", &recording),
        ("index_near_u64_max", &near_max),
        ("short_hooked", &hooked),
    ] {
        let path = dir.join(name);
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        let on_disk = std::fs::read(&path)
            .unwrap_or_else(|err| panic!("{}: {err}; run with EUC_FUZZ_BLESS=1", path.display()));
        assert!(
            on_disk == *bytes,
            "{} is stale; run with EUC_FUZZ_BLESS=1",
            path.display()
        );
    }
}
