//! REPL-41: keyframe hooks. A server's keyframe source writes its records into every replay
//! keyframe, the file becomes format version 2 naming it, and a client's sink of the same name
//! is handed them on a seek and never on sequential play; a record with no sink is skipped and
//! counted; a sink error refuses the file; registration closes when recording or playback
//! starts; the replay privacy rule and `exclude` apply to source names; each source keeps to
//! its byte cap per keyframe; and a seek clears the RPC inboxes.

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};

use common::rpcs::{rpc_builder, Wave};
use common::*;
use euc_ecs::{Resource, World, WorldDesc};
use euc_replication::{
    keyframe_hook_id, KeyframeOut, ReplayDesc, ReplayReader, ReplaySource, ReplicatedState,
    ReplicationClient, ReplicationConfig, ReplicationError, ReplicationRegistry, RpcInbox,
    WhenBehind,
};

const SOURCE: &str = "test::Counter";
const CHUNK: u32 = 20;
const TICKS: u64 = 60;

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

/// The server's state the source writes: the tick being sent.
struct Counter(u64);
impl Resource for Counter {}

/// What the client's sink was handed: `(keyframe tick, record)`.
#[derive(Default)]
struct Seen(Vec<(u64, Vec<u8>)>);
impl Resource for Seen {}

/// Two records: the counter, then the keyframe's tick.
fn counter_source(world: &World, tick: u64, out: &mut KeyframeOut) {
    let counter = world.resource::<Counter>().map_or(u64::MAX, |c| c.0);
    assert!(out.push(&counter.to_le_bytes()));
    assert!(out.push(&tick.to_le_bytes()));
}

fn counter_sink(world: &mut World, tick: u64, record: &[u8]) -> Result<(), String> {
    if world.resource::<Seen>().is_none() {
        world.insert_resource(Seen::default());
    }
    world
        .resource_mut::<Seen>()
        .unwrap()
        .0
        .push((tick, record.to_vec()));
    Ok(())
}

fn refusing_sink(_: &mut World, _: u64, _: &[u8]) -> Result<(), String> {
    Err("a record it cannot read".into())
}

/// Three records of 40 KiB: the second and third pass a 64 KiB cap.
fn large_source(_: &World, _: u64, out: &mut KeyframeOut) {
    for k in 0..3u8 {
        out.push(&[k; 40 << 10]);
    }
}

fn desc() -> ReplayDesc {
    let mut d = ReplayDesc::new(41);
    d.chunk_ticks = Some(CHUNK);
    d.when_behind = WhenBehind::Wait;
    d
}

/// Two entities moving each tick and a multicast `Wave` at tick 10; the counter set to each
/// tick before it is sent.
fn run(mut s: Session, d: ReplayDesc, ticks: u64) -> (Vec<u8>, Session) {
    let a = s.spawn();
    let b = s.spawn();
    let file = File::default();
    s.server
        .core
        .start_replay(d, Box::new(file.clone()))
        .unwrap();
    for _ in 0..ticks {
        let t = s.tick + 1;
        s.server.world.insert_resource(Counter(t));
        for (k, e) in [a, b].into_iter().enumerate() {
            let x = (t as f32 * 0.5 + k as f32).rem_euclid(400.0);
            s.server.world.insert(e, Position { x, y: 1.0 }).unwrap();
        }
        if t == 10
            && let Some(net) = s.server.core.net_entity(a)
        {
            s.server.core.multicast(net, Wave { id: 7 }).unwrap();
        }
        s.step();
    }
    s.server.core.finish_replay().unwrap().unwrap();
    (file.bytes(), s)
}

fn hooked_session() -> Session {
    let mut s = Session::with_builder(0, |_| None, &rpc_builder());
    s.server
        .core
        .add_keyframe_source(SOURCE, counter_source)
        .unwrap();
    s
}

fn record_hooked() -> Vec<u8> {
    run(hooked_session(), desc(), TICKS).0
}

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

fn seen(world: &World) -> Vec<(u64, Vec<u8>)> {
    world
        .resource::<Seen>()
        .map(|s| s.0.clone())
        .unwrap_or_default()
}

/// R1 and the hook itself: the file is version 2 and names the source; a seek hands the sink
/// the records of the keyframe it starts at, after the entities, with the state the server
/// held then; sequential play hands it nothing past the first keyframe; and the entities are
/// what a file without the hook gives.
#[test]
fn a_seek_hands_the_sink_its_keyframe_s_records_and_play_does_not() {
    let bytes = record_hooked();
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        2,
        "format version 2"
    );
    let (mut client, mut world, registry) = player();
    client.add_keyframe_sink(SOURCE, counter_sink).unwrap();
    let mut reader = open(&bytes, &registry);
    assert_eq!(
        reader.header().keyframe_sources,
        [(keyframe_hook_id(SOURCE), SOURCE.to_string())]
    );
    assert_eq!(reader.keyframes().collect::<Vec<_>>(), [1, 21, 41]);
    assert!(reader.unhandled_sources(&client).is_empty());

    assert_eq!(reader.seek(&mut client, &mut world, 25).unwrap(), 25);
    let at_21 = vec![(21, 21u64.to_le_bytes().to_vec()); 2];
    assert_eq!(seen(&world), at_21, "the counter and the tick at 21");
    assert_eq!(reader.seek_report().keyframe_records, 2);
    assert!(reader.seek_report().keyframe_unhandled.is_empty());
    assert_eq!(client.state(&world).len(), 2, "the entities came first");

    // On from 25 to the end, through the keyframe at 41: no sink call.
    world.resource_mut::<Seen>().unwrap().0.clear();
    assert_eq!(
        reader.step_into(&mut client, &mut world, 100).unwrap(),
        (TICKS - 25) as u32
    );
    assert!(seen(&world).is_empty(), "sequential play");

    // Backwards: the keyframe at 1.
    assert_eq!(reader.seek(&mut client, &mut world, 3).unwrap(), 3);
    assert_eq!(seen(&world), vec![(1, 1u64.to_le_bytes().to_vec()); 2]);

    // The entities match a recording without the hook, tick for tick.
    let plain = run(
        Session::with_builder(0, |_| None, &rpc_builder()),
        desc(),
        TICKS,
    )
    .0;
    assert_eq!(
        u16::from_le_bytes([plain[4], plain[5]]),
        1,
        "format version 1"
    );
    let (mut a, mut aw, registry) = player();
    let (mut b, mut bw, _) = player();
    b.add_keyframe_sink(SOURCE, counter_sink).unwrap();
    let mut ra = open(&plain, &registry);
    let mut rb = open(&bytes, &registry);
    for t in [1u64, 20, 21, 33, 41, 60, 7] {
        ra.seek(&mut a, &mut aw, t).unwrap();
        rb.seek(&mut b, &mut bw, t).unwrap();
        let (sa, sb): (ReplicatedState, ReplicatedState) = (a.state(&aw), b.state(&bw));
        assert!(sa == sb, "tick {t}");
    }
}

/// R2: a client with no sink for the source plays the entities, skips its records and counts
/// them per source, and the reader names the source.
#[test]
fn a_record_with_no_sink_is_skipped_counted_and_named() {
    let bytes = record_hooked();
    let (mut client, mut world, registry) = player();
    let mut reader = open(&bytes, &registry);
    assert_eq!(reader.unhandled_sources(&client), [SOURCE]);
    assert_eq!(reader.seek(&mut client, &mut world, 45).unwrap(), 45);
    assert_eq!(
        reader.seek_report().keyframe_unhandled,
        [(keyframe_hook_id(SOURCE), 2)]
    );
    assert_eq!(reader.seek_report().keyframe_records, 0);
    assert_eq!(client.state(&world).len(), 2);
}

/// R2: a sink's error refuses the file, naming the source.
#[test]
fn a_sink_error_refuses_the_file_naming_the_source() {
    let bytes = record_hooked();
    let (mut client, mut world, registry) = player();
    client.add_keyframe_sink(SOURCE, refusing_sink).unwrap();
    let mut reader = open(&bytes, &registry);
    match reader.seek(&mut client, &mut world, 30) {
        Err(ReplicationError::ReplayFormat(why)) => {
            assert!(why.contains(SOURCE) && why.contains("cannot read"), "{why}")
        }
        other => panic!("{other:?}"),
    }
}

/// R4 and R6: hooks close once recording or playback starts; a second hook with the same id is
/// refused, as is an empty name or one that is not `module::Name`.
#[test]
fn hooks_close_when_recording_or_playback_starts_and_ids_are_unique() {
    let mut s = hooked_session();
    assert!(matches!(
        s.server.core.add_keyframe_source(SOURCE, counter_source),
        Err(ReplicationError::KeyframeHook(why)) if why.contains(SOURCE)
    ));
    assert!(matches!(
        s.server.core.add_keyframe_source("", counter_source),
        Err(ReplicationError::KeyframeHook(_))
    ));
    // D3: names are `module::Name`, as RPC names are.
    for bad in ["Counter", "test::", "::Counter", "test::::Counter"] {
        assert!(
            matches!(
                s.server.core.add_keyframe_source(bad, counter_source),
                Err(ReplicationError::KeyframeHook(why)) if why.contains("module::Name")
            ),
            "{bad:?}"
        );
    }
    s.server
        .core
        .start_replay(desc(), Box::new(File::default()))
        .unwrap();
    s.step();
    assert!(matches!(
        s.server
            .core
            .add_keyframe_source("test::Late", counter_source),
        Err(ReplicationError::KeyframeHooksClosed)
    ));
    let _ = s.server.core.finish_replay();

    let bytes = record_hooked();
    let (mut client, mut world, registry) = player();
    client.add_keyframe_sink(SOURCE, counter_sink).unwrap();
    assert!(matches!(
        client.add_keyframe_sink(SOURCE, counter_sink),
        Err(ReplicationError::KeyframeHook(_))
    ));
    open(&bytes, &registry)
        .seek(&mut client, &mut world, 5)
        .unwrap();
    assert!(matches!(
        client.add_keyframe_sink("test::Late", counter_sink),
        Err(ReplicationError::KeyframeHooksClosed)
    ));
}

/// R9: a source whose name reads as personal refuses to start until it is listed; listed
/// `public` it is recorded, listed in `exclude` it is not, and the file is then version 1.
#[test]
fn a_source_name_follows_the_replay_privacy_rule() {
    let personal = "test::PlayerName";
    let session = || {
        let mut s = Session::with_builder(0, |_| None, &rpc_builder());
        s.server
            .core
            .add_keyframe_source(personal, counter_source)
            .unwrap();
        s
    };
    let mut s = session();
    match s
        .server
        .core
        .start_replay(desc(), Box::new(File::default()))
    {
        Err(ReplicationError::ReplayPrivacy(names)) => assert_eq!(names, [personal]),
        other => panic!("{other:?}"),
    }

    let mut public = desc();
    public.public = vec![personal.into()];
    let (bytes, _) = run(session(), public, 30);
    let (_, _, registry) = player();
    assert_eq!(
        open(&bytes, &registry).header().keyframe_sources,
        [(keyframe_hook_id(personal), personal.to_string())]
    );

    let mut excluded = desc();
    excluded.exclude = vec![personal.into()];
    let (bytes, _) = run(session(), excluded, 30);
    assert_eq!(
        u16::from_le_bytes([bytes[4], bytes[5]]),
        1,
        "nothing hooked"
    );
    let (mut client, mut world, registry) = player();
    let mut reader = open(&bytes, &registry);
    assert!(reader.header().keyframe_sources.is_empty());
    reader.seek(&mut client, &mut world, 25).unwrap();
    assert!(reader.seek_report().keyframe_unhandled.is_empty());
}

/// R3: a source keeps to `repl.replay.keyframe_ext_max_bytes` per keyframe: a record past it
/// is refused and counted, and what fits is written.
#[test]
fn a_source_keeps_to_its_cap_per_keyframe() {
    let mut config = ReplicationConfig::default();
    config.replay_keyframe_ext_max_bytes = 64 << 10;
    let mut s = Session::configured(0, |_| None, WorldDesc::default(), &config);
    s.server
        .core
        .add_keyframe_source("test::Large", large_source)
        .unwrap();
    let a = s.spawn();
    s.server
        .core
        .start_replay(desc(), Box::new(File::default()))
        .unwrap();
    for t in 0..45u64 {
        s.server
            .world
            .insert(
                a,
                Position {
                    x: t as f32,
                    y: 0.0,
                },
            )
            .unwrap();
        s.step();
    }
    let status = s.server.core.replay_status().unwrap();
    let source = &status.keyframe_sources[0];
    assert_eq!(source.name, "test::Large");
    assert_eq!(source.last_bytes, 40 << 10);
    assert_eq!(source.most_bytes, 40 << 10);
    assert_eq!(
        source.refused,
        2 * 3,
        "two records refused at each of three keyframes"
    );
    assert_eq!(status.dropped_messages, 0);
    s.server.core.finish_replay().unwrap().unwrap();
}

/// R5: a seek clears the RPC inboxes, so an RPC delivered at the position before it does not
/// reach the game after it.
#[test]
fn a_seek_clears_the_rpc_inboxes() {
    let bytes = record_hooked();
    let (mut client, mut world, registry) = player();
    let mut reader = open(&bytes, &registry);
    reader.seek(&mut client, &mut world, 9).unwrap();
    reader.step_into(&mut client, &mut world, 3).unwrap();
    let inbox = |world: &World| {
        world
            .resource::<RpcInbox<Wave>>()
            .map_or(0, |inbox| inbox.received().len())
    };
    assert_eq!(inbox(&world), 1, "the wave of tick 10 was delivered");
    reader.seek(&mut client, &mut world, 5).unwrap();
    assert_eq!(inbox(&world), 0, "the seek back cleared it");
}

/// Used by one test only, so no other test's pin shares its address.
fn pinned_source(_: &World, tick: u64, out: &mut KeyframeOut) {
    out.push(&(tick ^ 0x5c31).to_le_bytes());
}

/// As [`pinned_source`].
fn pinned_sink(_: &mut World, tick: u64, record: &[u8]) -> Result<(), String> {
    if record.len() as u64 == tick ^ 0x5c31 {
        return Err("pinned".into());
    }
    Ok(())
}

/// SCRIPT-31: a keyframe source or sink pins its code while its server or client lives, so a
/// plugin host refuses to unmap the library it came from; the pin goes with the holder.
#[test]
fn each_keyframe_hook_pins_its_code_until_its_holder_drops() {
    use euc_kernel::code_pin::pins_in;
    let at = |f: usize| f..f + 1;
    let source = pinned_source as euc_replication::KeyframeSource as usize;
    let sink = pinned_sink as euc_replication::KeyframeSink as usize;

    let mut s = Session::with_builder(0, |_| None, &rpc_builder());
    s.server
        .core
        .add_keyframe_source("test::Pinned", pinned_source)
        .unwrap();
    assert_eq!(pins_in(at(source)), ["`test::Pinned` keyframe source"]);
    drop(s);
    assert!(pins_in(at(source)).is_empty());

    let (mut client, _world, _registry) = player();
    client
        .add_keyframe_sink("test::Pinned", pinned_sink)
        .unwrap();
    assert_eq!(pins_in(at(sink)), ["`test::Pinned` keyframe sink"]);
    drop(client);
    assert!(pins_in(at(sink)).is_empty());
}

/// A sink of a type no other test uses, so its pin's address is its own.
struct PinnedSink;

impl euc_replication::ReplicationSink for PinnedSink {
    fn accepts(&self, _: &euc_replication::RegisteredComponent, _: bool) -> bool {
        false
    }

    fn receive(
        &mut self,
        _: &mut World,
        _: euc_ecs::Entity,
        _: u64,
        _: euc_replication::SinkValue<'_>,
    ) {
    }

    fn remove(
        &mut self,
        _: &mut World,
        _: euc_ecs::Entity,
        _: u64,
        _: euc_replication::ComponentNetId,
        _: euc_replication::SinkRemoval,
    ) {
    }
}

/// A relevancy policy of a type no other test uses, as [`PinnedSink`].
struct PinnedPolicy(&'static str);

impl euc_replication::RelevancyPolicy for PinnedPolicy {
    type ClientState = ();

    fn name(&self) -> &'static str {
        self.0
    }

    fn filter(
        &self,
        _: &euc_replication::ClientView<'_>,
        _: &World,
        _: &mut [euc_replication::RelevancyCandidate],
        _: &mut euc_replication::RelevancyVerdicts,
        _: &mut (),
    ) {
    }
}

/// SCRIPT-32: a replication sink and a relevancy policy pin their type's code while the client
/// or server holds them, whether added directly or queued through the world, and the pin goes
/// with the holder.
#[test]
fn sinks_and_relevancy_policies_pin_their_code_until_their_holder_drops() {
    use euc_kernel::code_pin::{pins_in, CodePin};
    use euc_replication::ReplicationCommandsExt;
    let at = |pin: CodePin| pin.addr()..pin.addr() + 1;
    let sink = at(CodePin::of_type::<PinnedSink>("probe"));

    let (mut client, _world, _registry) = player();
    client.add_sink(Box::new(PinnedSink)).unwrap();
    client.add_sink(Box::new(PinnedSink)).unwrap();
    assert_eq!(
        pins_in(sink.clone()),
        ["replication client sink 0", "replication client sink 1"]
    );
    drop(client);
    assert!(pins_in(sink).is_empty());

    // A policy's pin is on the replication crate's wrapper of its type, which the test cannot
    // name, so it is found by its name.
    let policies = || {
        euc_kernel::code_pin::any()
            .into_iter()
            .filter(|name| name.starts_with("`pinned "))
            .collect::<Vec<_>>()
    };
    let mut s = Session::with_builder(0, |_| None, &rpc_builder());
    s.server.core.add_policy(PinnedPolicy("pinned direct"));
    assert_eq!(policies(), ["`pinned direct` relevancy policy"]);
    // Queued through the world, a policy is the world's until the server takes it at its next
    // send, and is pinned from then on.
    s.server
        .world
        .add_relevancy_policy(PinnedPolicy("pinned queued"));
    assert_eq!(policies(), ["`pinned direct` relevancy policy"]);
    s.step();
    assert!(s.server.core.policies().any(|name| name == "pinned queued"));
    assert_eq!(
        policies(),
        [
            "`pinned direct` relevancy policy",
            "`pinned queued` relevancy policy"
        ]
    );
    drop(s);
    assert!(policies().is_empty());
}

/// REPL-45: the trace the determinism step compares across processes and builds (VER-14). The
/// hooked session above, recorded for `EUC_DETERMINISM_TRACE_TICKS` ticks (`xtask determinism`
/// sets it from `verify.cross_build_ticks`; 600 without), then played back a tick at a time.
/// It writes to the file `EUC_DETERMINISM_TRACE` names one line per tick played: the tick and a
/// hash of the client's replicated state; then a line per keyframe, sought to, with that state
/// and what the counter sink was handed; then a last line with the finished version 2 file's
/// length and a hash of its bytes, so the step compares the file byte for byte. (The bytes
/// written so far are not traced per tick: the recording's writer thread decides when they
/// land.) Without that variable it does nothing. The hashes are std's `DefaultHasher` over the
/// bytes alone, with no length prefix, so a trace compares runs and builds within one toolchain
/// and target; it is not evidence across platforms or Rust releases.
#[test]
#[ignore = "xtask determinism runs it in two processes and two builds and compares the traces (REPL-45)"]
fn hooked_replay_trace() {
    use std::hash::{DefaultHasher, Hasher};

    let Ok(path) = std::env::var("EUC_DETERMINISM_TRACE") else {
        return;
    };
    let ticks: u64 = std::env::var("EUC_DETERMINISM_TRACE_TICKS")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(600);
    // A fixed hasher: SipHash with zero keys over the bytes alone, the same in every build of
    // one toolchain and target.
    let hash = |bytes: &[u8]| {
        let mut h = DefaultHasher::new();
        h.write(bytes);
        h.finish()
    };
    let (bytes, s) = run(hooked_session(), desc(), ticks);
    let mut reader = open(&bytes, &s.server.registry);
    assert_eq!(reader.header().format_version(), 2);
    let (mut client, mut world, _) = player();
    client.add_keyframe_sink(SOURCE, counter_sink).unwrap();
    let mut out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    let state = |client: &ReplicationClient, world: &World| {
        hash(format!("{:?}", client.state(world)).as_bytes())
    };
    while reader.step_into(&mut client, &mut world, 1).unwrap() == 1 {
        let tick = reader.tick().unwrap();
        writeln!(out, "{tick} state {:016x}", state(&client, &world)).unwrap();
    }
    let keyframes: Vec<u64> = reader.keyframes().collect();
    assert!(keyframes.len() > 1, "{keyframes:?}");
    for k in keyframes {
        reader.seek(&mut client, &mut world, k).unwrap();
        let sink = hash(format!("{:?}", seen(&world)).as_bytes());
        writeln!(
            out,
            "seek{k} state {:016x} sink {sink:016x}",
            state(&client, &world)
        )
        .unwrap();
    }
    writeln!(out, "end bytes {} file {:016x}", bytes.len(), hash(&bytes)).unwrap();
    out.flush().unwrap();
}
