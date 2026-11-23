//! The seeds of the replication fuzz targets in `engine/fuzz` (REPL-28, REPL-34): the RPC
//! decoders' and the `SpawnBatch` decoder's. The replay reader's are written by
//! `tests/replay.rs`, beside the recording they come from. Each seed is checked against the
//! same entry its target calls, with the same registry (`rpc_builder`), and the checked-in
//! files must match what this file writes today. `EUC_FUZZ_BLESS=1` rewrites them; a plain run
//! never writes into the repository.

mod common;

use std::path::{Path, PathBuf};

use common::rpcs::*;
use common::*;
use euc_replication::{fuzz, NetEntity, Replicated, ReplicationChannels, Rpc};
use euc_transport::{BitWriter, NetCodec};

/// The first byte of an RPC seed: bit 0 says the message came on the events channel; the
/// rest of the seed is the message. The targets read their inputs the same way.
const ON_EVENTS: u8 = 1;

fn seed_dir(target: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fuzz/seeds")
        .join(target)
}

/// Checks (or, under `EUC_FUZZ_BLESS`, writes) one target's seeds.
pub fn check_seeds(target: &str, seeds: &[(&str, Vec<u8>)]) {
    let dir = seed_dir(target);
    let bless = std::env::var_os("EUC_FUZZ_BLESS").is_some();
    for (name, bytes) in seeds {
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

fn id<R: Rpc>(registry: &euc_replication::ReplicationRegistry) -> u16 {
    registry
        .rpcs()
        .find(|r| r.name == R::NAME)
        .map(|r| r.id)
        .unwrap()
}

fn with_flags(flags: u8, message: Vec<u8>) -> Vec<u8> {
    let mut out = vec![flags];
    out.extend(message);
    out
}

fn encoded<T: NetCodec>(value: &T) -> impl FnOnce(&mut BitWriter<'_>) + '_ {
    move |w| value.encode(w).unwrap()
}

/// REPL-34: the server's RPC receive. A well-formed message of each client-to-server RPC, on
/// its channel (a reliable one on events), and one the validator refuses; each seed is what the entry accepts or
/// refuses today.
#[test]
fn the_server_rpc_seeds_are_current() {
    let (mut world, registry) = world_with(&rpc_builder());
    let seeds = vec![
        (
            "chat",
            with_flags(
                ON_EVENTS,
                rpc_message(1, id::<Chat>(&registry), None, encoded(&Chat { seq: 7 })),
            ),
        ),
        (
            "aim",
            with_flags(
                0,
                rpc_message(2, id::<Aim>(&registry), None, encoded(&Aim { pitch: -45 })),
            ),
        ),
        (
            "reload_refused",
            with_flags(
                ON_EVENTS,
                rpc_message(
                    3,
                    id::<Reload>(&registry),
                    None,
                    encoded(&Reload { slot: 3 }),
                ),
            ),
        ),
        (
            "spray",
            with_flags(
                ON_EVENTS,
                rpc_message(
                    4,
                    id::<Spray>(&registry),
                    None,
                    encoded(&Spray { count: 9 }),
                ),
            ),
        ),
        (
            "upload",
            with_flags(
                ON_EVENTS,
                rpc_message(
                    5,
                    id::<Upload>(&registry),
                    None,
                    encoded(&Upload(Words(12))),
                ),
            ),
        ),
    ];
    let outcomes: Vec<bool> = seeds
        .iter()
        .map(|(_, s)| {
            fuzz::server_rpc(&registry, &mut world, s[0] & ON_EVENTS != 0, &s[1..], 1).is_ok()
        })
        .collect();
    assert_eq!(outcomes, [true, true, false, true, true]);
    check_seeds("server_rpc", &seeds);
}

/// REPL-34: the client's RPC receive, one message of each server-to-client RPC.
#[test]
fn the_client_rpc_seeds_are_current() {
    let (mut world, registry) = world_with(&rpc_builder());
    let seeds = vec![
        (
            "hint",
            with_flags(
                ON_EVENTS,
                rpc_message(1, id::<Hint>(&registry), None, encoded(&Hint { id: 3 })),
            ),
        ),
        (
            "ping",
            with_flags(
                0,
                rpc_message(2, id::<Ping>(&registry), None, encoded(&Ping { n: 99 })),
            ),
        ),
        (
            "wave_about_an_entity",
            with_flags(
                ON_EVENTS,
                rpc_message(
                    3,
                    id::<Wave>(&registry),
                    Some(NetEntity::new(4, 0).unwrap()),
                    encoded(&Wave { id: 1 }),
                ),
            ),
        ),
        (
            "download",
            with_flags(
                ON_EVENTS,
                rpc_message(
                    4,
                    id::<Download>(&registry),
                    None,
                    encoded(&Download(Words(12))),
                ),
            ),
        ),
    ];
    for (name, s) in &seeds {
        // Each decodes; whether it is delivered depends on the client's state, which a fresh
        // client lacks for an entity it does not hold.
        let _ = (
            name,
            fuzz::client_rpc(&registry, &mut world, s[0] & ON_EVENTS != 0, &s[1..]),
        );
    }
    assert!(fuzz::client_rpc(&registry, &mut world, true, &seeds[0].1[1..]).is_ok());
    check_seeds("client_rpc", &seeds);
}

/// A `SpawnBatch` of `nets`, each entry one `Label` (REPL-10's wire layout, as
/// `tests/alloc.rs` writes it).
fn batch(count: u16, nets: &[u32], label: u64) -> Vec<u8> {
    message(|w| {
        w.write_bits(9, 8).unwrap();
        w.write_bits(5, 64).unwrap();
        w.write_bits(0, 32).unwrap();
        w.write_bits(0, 32).unwrap();
        w.write_bits(u64::from(count), 16).unwrap();
        for &n in nets {
            let mut body = vec![0u8; 64];
            let mut b = BitWriter::new(&mut body);
            b.write_bits(u64::from(NetEntity::new(n, 0).unwrap().to_bits()), 32)
                .unwrap();
            b.write_bits(0, 16).unwrap();
            b.write_bool(false).unwrap();
            b.write_bool(false).unwrap();
            b.write_varuint(1).unwrap();
            b.write_varuint(label >> 32).unwrap();
            b.write_bits(label & 0xffff_ffff, 32).unwrap();
            let bits = b.bits_written();
            w.write_varuint(bits).unwrap();
            let mut r = euc_transport::BitReader::new(&body);
            let mut left = bits;
            while left > 0 {
                let n = left.min(32);
                w.write_bits(r.read_bits(n as u32).unwrap(), n as u32)
                    .unwrap();
                left -= n;
            }
        }
    })
}

/// REPL-34: the client's `SpawnBatch` decoder: three entities, one, and a count the entries do
/// not fill.
#[test]
fn the_client_batch_seeds_are_current() {
    let (mut world, registry) = world_with(&rpc_builder());
    let channels = ReplicationChannels::from_layout(&layout()).unwrap();
    let label = u64::from(registry.net_id::<Label>().unwrap().index()) << 32 | 7;
    let seeds = vec![
        ("three", batch(3, &[1, 2, 3], label)),
        ("one", batch(1, &[40], label)),
        ("count_past_the_entries", batch(9, &[1, 2], label)),
    ];
    let spawned: Vec<Option<usize>> = seeds
        .iter()
        .map(|(_, s)| fuzz::client_batch(&registry, channels, &mut world, s).ok())
        .collect();
    assert_eq!(spawned, [Some(3), Some(1), None]);
    let _ = <Label as Replicated>::NAME;
    check_seeds("client_batch", &seeds);
}
