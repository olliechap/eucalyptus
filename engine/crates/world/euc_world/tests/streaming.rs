//! WPART-03's gate: every cell state and transition, with timeouts, cancellation and retry,
//! on a scripted IO with latency, jitter, out-of-order completion and failures.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_math::{Rng, StreamId};
use euc_world::{
    payload_kind_hash, ActivationBudget, CellActivator, CellId, CellState, CellStreamer,
    CellTransition, DataLayerId, DataLayerKind, GridDesc, IoEvent, LoadedPayload, ManifestLayer,
    PayloadRecord, ScriptedIo, StepProgress, StreamConfig, WorldError, WorldManifest,
};
use euc_world_cook::ManifestBuilder;

const ENTITIES: u64 = payload_kind_hash("entities");
const TERRAIN: u64 = payload_kind_hash("terrain");
const NIGHT: DataLayerId = DataLayerId(1);

fn cell(x: u32, y: u32) -> CellId {
    CellId::new(0, x, y, 0).unwrap()
}

fn entities_asset(c: CellId) -> AssetId {
    AssetId(0x1_0000_0000 + (u128::from(c.y()) << 16) + u128::from(c.x()))
}

fn terrain_asset(c: CellId) -> AssetId {
    AssetId(0x2_0000_0000 + (u128::from(c.y()) << 16) + u128::from(c.x()))
}

fn night_asset(c: CellId) -> AssetId {
    AssetId(0x3_0000_0000 + (u128::from(c.y()) << 16) + u128::from(c.x()))
}

fn record(kind: u64, layer: Option<DataLayerId>, asset: AssetId, bytes: u32) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer,
        asset,
        level: 0,
        stored_bytes: bytes,
        raw_bytes: bytes,
    }
}

/// A world of `cells`, each with an entities payload whose first two bytes say how many
/// entities it holds, a terrain payload, and a night-layer payload. `night_only` cells have
/// only the night payload.
fn world(cells: &[(CellId, u16)], night_only: &[CellId]) -> (WorldManifest, ScriptedIo) {
    let mut builder = ManifestBuilder::new(GridDesc::default());
    builder.add_layer(ManifestLayer {
        id: NIGHT,
        kind: DataLayerKind::TimeOfDay,
        priority: 0,
        replicated: false,
    });
    let mut io = ScriptedIo::new(7);
    for &(c, entities) in cells {
        builder.add_payload(c, record(ENTITIES, None, entities_asset(c), 1_000));
        builder.add_payload(c, record(TERRAIN, None, terrain_asset(c), 5_000));
        builder.add_payload(c, record(ENTITIES, Some(NIGHT), night_asset(c), 300));
        io.insert(entities_asset(c), 0, entities.to_le_bytes());
        io.insert(terrain_asset(c), 0, [0u8, 0]);
        io.insert(night_asset(c), 0, 10u16.to_le_bytes());
    }
    for &c in night_only {
        builder.add_payload(c, record(ENTITIES, Some(NIGHT), night_asset(c), 300));
        io.insert(night_asset(c), 0, 10u16.to_le_bytes());
    }
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    (manifest, io)
}

/// An activator that "spawns" the entity counts the payloads carry, as fast as the budget
/// allows, and checks it is driven correctly.
#[derive(Default)]
struct FakeActivator {
    /// Entities live for each cell, and how many the cell has in all once known.
    live: BTreeMap<CellId, (u32, u32)>,
    /// Cells whose activation finished and that have not been deactivated since.
    active: BTreeMap<CellId, u32>,
    /// Cells that may not start deactivating.
    held: Vec<CellId>,
    /// Cells whose activation is refused.
    refuse: Vec<CellId>,
    /// Misuse seen: a description of each.
    errors: Vec<String>,
    activate_calls: u32,
}

fn entity_total(payloads: &[LoadedPayload]) -> u32 {
    payloads
        .iter()
        .filter(|p| p.record.kind == ENTITIES)
        .map(|p| u32::from(u16::from_le_bytes([p.bytes[0], p.bytes[1]])))
        .sum()
}

impl CellActivator for FakeActivator {
    fn activate(
        &mut self,
        cell: CellId,
        payloads: &[LoadedPayload],
        budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        self.activate_calls += 1;
        if self.refuse.contains(&cell) {
            return Err(WorldError::PayloadDecode {
                cell,
                kind: "entities",
                reason: "refused by the test".to_string(),
            });
        }
        if self.active.contains_key(&cell) {
            self.errors.push(format!("{cell} activated while active"));
        }
        let total = entity_total(payloads);
        let entry = self.live.entry(cell).or_insert((0, total));
        if entry.1 != total {
            self.errors
                .push(format!("{cell} payloads changed mid-activation"));
        }
        let spawn = (total - entry.0).min(budget.entities_left);
        entry.0 += spawn;
        budget.entities_left -= spawn;
        if entry.0 == total {
            self.active.insert(cell, total);
            Ok(StepProgress::Done)
        } else {
            Ok(StepProgress::Working)
        }
    }

    fn deactivate(&mut self, cell: CellId, budget: &mut ActivationBudget) -> StepProgress {
        self.active.remove(&cell);
        let Some(entry) = self.live.get_mut(&cell) else {
            // Nothing was spawned: activation never started or was refused at once.
            return StepProgress::Done;
        };
        let despawn = entry.0.min(budget.entities_left);
        entry.0 -= despawn;
        budget.entities_left -= despawn;
        if entry.0 == 0 {
            self.live.remove(&cell);
            StepProgress::Done
        } else {
            StepProgress::Working
        }
    }

    fn may_deactivate(&self, cell: CellId) -> bool {
        !self.held.contains(&cell)
    }
}

struct Rig {
    streamer: CellStreamer,
    io: ScriptedIo,
    activator: FakeActivator,
    tick: u64,
    log: Vec<CellTransition>,
}

impl Rig {
    fn new(cells: &[(CellId, u16)], night_only: &[CellId], config: StreamConfig) -> Self {
        let (manifest, io) = world(cells, night_only);
        Self {
            streamer: CellStreamer::new(manifest, config),
            io,
            activator: FakeActivator::default(),
            tick: 0,
            log: Vec::new(),
        }
    }

    fn step(&mut self) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.streamer
            .update(self.tick, &mut self.io, &mut self.activator);
        self.log.extend(self.streamer.drain_transitions());
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn path(&self, c: CellId) -> Vec<(u64, CellState)> {
        self.log
            .iter()
            .filter(|t| t.cell == c)
            .map(|t| (t.tick, t.to))
            .collect()
    }

    fn states(&self, c: CellId) -> Vec<CellState> {
        self.path(c).into_iter().map(|(_, s)| s).collect()
    }
}

use CellState::*;

#[test]
fn a_wanted_cell_walks_every_state_and_back() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, 100)], &[], StreamConfig::default());
    rig.io.set_latency(2, 0);
    assert_eq!(rig.streamer.state(a), Unloaded);
    assert!(rig.streamer.set_wanted(a, true, None));
    assert!(rig.streamer.is_wanted(a));
    rig.run(6);
    // Requested on tick 1; both reads are back on tick 3; then one transition a tick.
    assert_eq!(
        rig.path(a),
        [(1, Requested), (3, Loaded), (4, Activating), (5, Active)]
    );
    assert_eq!(rig.streamer.state(a), Active);
    assert_eq!(rig.activator.active.get(&a), Some(&100));
    // Base content only: the night layer is off, so two reads.
    assert_eq!(rig.streamer.counters().requests, 2);
    assert_eq!(rig.streamer.counters().reads_done, 2);
    assert_eq!(rig.io.requests_for(night_asset(a)), 0);
    assert_eq!(rig.streamer.cells_in_state(Active).collect::<Vec<_>>(), [a]);
    assert_eq!(rig.streamer.resident_cells(), 1);

    rig.streamer.set_wanted(a, false, None);
    rig.run(4);
    assert_eq!(
        rig.path(a)[4..],
        [(7, Deactivating), (8, Unloading), (9, Unloaded)]
    );
    assert!(rig.activator.live.is_empty() && rig.activator.active.is_empty());
    assert_eq!(rig.streamer.state(a), Unloaded);
    assert_eq!(rig.streamer.resident_cells(), 0);
    let counters = rig.streamer.counters();
    assert_eq!((counters.activated, counters.deactivated), (1, 1));
    assert!(rig.activator.errors.is_empty());
    // Every transition goes from the state the one before went to.
    for pair in rig.log.windows(2) {
        assert_eq!(pair[0].to, pair[1].from);
    }
}

#[test]
fn a_cell_the_manifest_does_not_have_is_never_wanted() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, 1)], &[], StreamConfig::default());
    assert!(!rig.streamer.set_wanted(cell(11, 10), true, None));
    assert!(!rig.streamer.set_wanted(cell(11, 10), false, None));
    assert!(!rig.streamer.is_wanted(cell(11, 10)));
    rig.run(5);
    assert!(rig.log.is_empty());
    assert_eq!(rig.io.log().len(), 0);
}

#[test]
fn a_cell_with_nothing_to_read_goes_straight_to_loaded() {
    let a = cell(3, 3);
    let mut rig = Rig::new(&[], &[a], StreamConfig::default());
    rig.streamer.set_wanted(a, true, None);
    rig.run(3);
    assert_eq!(
        rig.path(a),
        [(1, Requested), (1, Loaded), (2, Activating), (3, Active)]
    );
    assert_eq!(rig.io.log().len(), 0);
    assert_eq!(rig.activator.active.get(&a), Some(&0));
}

#[test]
fn a_layers_payloads_are_read_only_while_the_layer_is_on() {
    let a = cell(3, 3);
    let b = cell(4, 3);
    let mut rig = Rig::new(&[(a, 5), (b, 5)], &[], StreamConfig::default());
    rig.streamer.set_layer_loaded(NIGHT, true);
    rig.streamer.set_wanted(a, true, None);
    rig.run(4);
    assert_eq!(rig.io.requests_for(night_asset(a)), 1);
    // 5 base entities and the layer's 10.
    assert_eq!(rig.activator.active.get(&a), Some(&15));
    rig.streamer.set_layer_loaded(NIGHT, false);
    rig.streamer.set_wanted(b, true, None);
    rig.run(4);
    assert_eq!(rig.io.requests_for(night_asset(b)), 0);
    assert_eq!(rig.activator.active.get(&b), Some(&5));
}

#[test]
fn unwanting_a_requested_cell_cancels_its_reads() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, 100)], &[], StreamConfig::default());
    rig.io.set_latency(10, 0);
    rig.streamer.set_wanted(a, true, None);
    rig.run(3);
    assert_eq!(rig.streamer.state(a), Requested);
    assert_eq!(rig.streamer.in_flight_bytes(), 6_000);
    assert_eq!(rig.io.outstanding(), 2);
    rig.streamer.set_wanted(a, false, None);
    rig.step();
    assert_eq!(rig.states(a), [Requested, Unloaded]);
    assert_eq!(rig.io.outstanding(), 0);
    assert_eq!(rig.streamer.in_flight_bytes(), 0);
    assert_eq!(rig.streamer.counters().cancelled, 2);
    let cancels = rig
        .io
        .log()
        .iter()
        .filter(|e| matches!(e, IoEvent::Cancelled { tick: 4, .. }))
        .count();
    assert_eq!(cancels, 2);
    rig.run(20);
    assert_eq!(rig.activator.activate_calls, 0);
    assert_eq!(rig.streamer.cells_in_state(Unloaded).count(), 0);
}

#[test]
fn unwanting_a_loaded_cell_drops_it_without_activating() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, 100)], &[], StreamConfig::default());
    rig.streamer.set_wanted(a, true, None);
    rig.run(2);
    assert_eq!(rig.streamer.state(a), Loaded);
    assert_eq!(rig.streamer.resident_cells(), 1);
    rig.streamer.set_wanted(a, false, None);
    rig.step();
    assert_eq!(rig.states(a), [Requested, Loaded, Unloaded]);
    assert_eq!(rig.activator.activate_calls, 0);
}

#[test]
fn unwanting_an_activating_cell_undoes_the_part_done() {
    let a = cell(10, 10);
    let config = StreamConfig {
        activate_slice_entities: 100,
        ..StreamConfig::default()
    };
    let mut rig = Rig::new(&[(a, 450)], &[], config);
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    assert_eq!(rig.streamer.state(a), Activating);
    assert_eq!(rig.activator.live.get(&a), Some(&(200, 450)));
    rig.streamer.set_wanted(a, false, None);
    rig.run(2);
    assert_eq!(rig.streamer.state(a), Deactivating);
    // 200 entities at 100 a tick: the second deactivate call finishes.
    rig.run(3);
    assert_eq!(
        rig.states(a),
        [
            Requested,
            Loaded,
            Activating,
            Deactivating,
            Unloading,
            Unloaded
        ]
    );
    assert!(rig.activator.live.is_empty());
    assert_eq!(rig.streamer.counters().activated, 0);
    assert_eq!(rig.streamer.counters().deactivated, 1);
}

#[test]
fn wanting_a_cell_again_while_it_deactivates_reloads_it_afterwards() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, 10)], &[], StreamConfig::default());
    rig.streamer.set_wanted(a, true, None);
    rig.run(4);
    rig.streamer.set_wanted(a, false, None);
    rig.step();
    assert_eq!(rig.streamer.state(a), Deactivating);
    rig.streamer.set_wanted(a, true, None);
    rig.run(8);
    assert_eq!(
        rig.states(a),
        [
            Requested,
            Loaded,
            Activating,
            Active,
            Deactivating,
            Unloading,
            Unloaded,
            Requested,
            Loaded,
            Activating,
            Active
        ]
    );
    assert!(rig.activator.errors.is_empty());
    assert_eq!(rig.io.requests_for(entities_asset(a)), 2);
}

#[test]
fn activation_is_sliced_and_the_soonest_cell_goes_first() {
    let a = cell(1, 1);
    let b = cell(2, 1);
    let config = StreamConfig {
        activate_slice_entities: 2_000,
        ..StreamConfig::default()
    };
    let mut rig = Rig::new(&[(a, 5_000), (b, 3_000)], &[], config);
    // `b` is due sooner, so it is visited first although its id is higher.
    rig.streamer.set_wanted(a, true, Some(500));
    rig.streamer.set_wanted(b, true, Some(100));
    rig.run(4);
    // Tick 4 is the first activating tick: all 2,000 go to b.
    assert_eq!(rig.activator.live.get(&b), Some(&(2_000, 3_000)));
    assert_eq!(rig.activator.live.get(&a), Some(&(0, 5_000)));
    rig.step();
    // Tick 5: b's last 1,000, then 1,000 for a.
    assert_eq!(rig.streamer.state(b), Active);
    assert_eq!(rig.activator.live.get(&a), Some(&(1_000, 5_000)));
    rig.run(2);
    assert_eq!(rig.streamer.state(a), Active);
    // Never more than the slice in one tick: 8,000 entities took 4 ticks.
    assert_eq!(rig.path(b).last(), Some(&(5, Active)));
    assert_eq!(rig.path(a).last(), Some(&(7, Active)));
}

#[test]
fn a_failed_read_is_retried_with_a_doubling_backoff() {
    let a = cell(10, 10);
    let config = StreamConfig {
        retry_backoff_ticks: 4,
        max_retries: 3,
        ..StreamConfig::default()
    };
    let mut rig = Rig::new(&[(a, 10)], &[], config);
    rig.io.set_latency(1, 0);
    rig.io.fail_next(terrain_asset(a), 2);
    rig.streamer.set_wanted(a, true, None);
    rig.run(30);
    assert_eq!(rig.streamer.state(a), Active);
    // Asked on tick 1, failed on 2, asked again 4 ticks later (6), failed on 7, asked again 8
    // ticks later (15), back on 16.
    let asked: Vec<u64> = rig
        .io
        .log()
        .iter()
        .filter_map(|e| match e {
            IoEvent::Requested { asset, tick, .. } if *asset == terrain_asset(a) => Some(*tick),
            _ => None,
        })
        .collect();
    assert_eq!(asked, [1, 6, 15]);
    assert_eq!(
        rig.states(a),
        [Requested, Unloaded, Requested, Unloaded, Requested, Loaded, Activating, Active]
    );
    let counters = rig.streamer.counters();
    assert_eq!(counters.read_failures, 2);
    assert_eq!(counters.cells_failed, 0);
    assert_eq!(rig.streamer.failure(a), None);
    // A failed read gives up the cell's other read, or drops its bytes: nothing is left over.
    assert_eq!(rig.io.outstanding(), 0);
    assert_eq!(rig.io.requests_for(entities_asset(a)), 3);
}

#[test]
fn a_cell_out_of_retries_fails_until_it_is_wanted_again() {
    let a = cell(10, 10);
    let config = StreamConfig {
        retry_backoff_ticks: 1,
        max_retries: 2,
        ..StreamConfig::default()
    };
    let mut rig = Rig::new(&[(a, 10)], &[], config);
    rig.io.fail_next(entities_asset(a), 3);
    rig.streamer.set_wanted(a, true, None);
    rig.run(40);
    assert_eq!(rig.streamer.state(a), Unloaded);
    assert_eq!(rig.streamer.failure(a), Some("injected read failure"));
    assert_eq!(rig.streamer.counters().cells_failed, 1);
    // The first attempt and two retries, then nothing more however long it waits.
    assert_eq!(rig.io.requests_for(entities_asset(a)), 3);
    assert_eq!(
        rig.streamer.cells_in_state(Unloaded).collect::<Vec<_>>(),
        [a]
    );
    // Setting wanted again without unwanting changes nothing.
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    assert_eq!(rig.io.requests_for(entities_asset(a)), 3);
    // Unwanted, the cell is forgotten; wanted again, it loads (the failures are used up).
    rig.streamer.set_wanted(a, false, None);
    rig.step();
    assert_eq!(rig.streamer.failure(a), None);
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    assert_eq!(rig.streamer.state(a), Active);
}

#[test]
fn a_read_that_never_comes_back_times_out_and_is_retried() {
    let a = cell(10, 10);
    let config = StreamConfig {
        request_timeout_ticks: 20,
        retry_backoff_ticks: 5,
        ..StreamConfig::default()
    };
    let mut rig = Rig::new(&[(a, 10)], &[], config);
    rig.io.set_stalled(terrain_asset(a), true);
    rig.streamer.set_wanted(a, true, None);
    rig.run(21);
    // Asked on tick 1, so 20 ticks later is tick 21.
    assert_eq!(rig.path(a), [(1, Requested), (21, Unloaded)]);
    assert_eq!(rig.streamer.counters().timeouts, 1);
    // The stalled read was cancelled; the one that came back was dropped.
    assert_eq!(rig.io.outstanding(), 0);
    assert_eq!(rig.streamer.counters().cancelled, 1);
    rig.io.set_stalled(terrain_asset(a), false);
    rig.run(10);
    assert_eq!(rig.streamer.state(a), Active);
    assert_eq!(rig.path(a)[2], (26, Requested));
}

#[test]
fn a_held_cell_stays_active_until_it_may_go() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, 10)], &[], StreamConfig::default());
    rig.streamer.set_wanted(a, true, None);
    rig.run(4);
    rig.activator.held.push(a);
    rig.streamer.set_wanted(a, false, None);
    rig.run(50);
    assert_eq!(rig.streamer.state(a), Active);
    assert_eq!(rig.activator.active.get(&a), Some(&10));
    rig.activator.held.clear();
    rig.run(3);
    assert_eq!(rig.streamer.state(a), Unloaded);
}

#[test]
fn a_cell_the_activator_refuses_is_undone_and_not_retried() {
    let a = cell(10, 10);
    let mut rig = Rig::new(&[(a, 10)], &[], StreamConfig::default());
    rig.activator.refuse.push(a);
    rig.streamer.set_wanted(a, true, None);
    rig.run(30);
    assert_eq!(
        rig.states(a),
        [
            Requested,
            Loaded,
            Activating,
            Deactivating,
            Unloading,
            Unloaded
        ]
    );
    assert!(rig
        .streamer
        .failure(a)
        .unwrap()
        .contains("refused by the test"));
    assert_eq!(rig.io.requests_for(entities_asset(a)), 1);
    assert_eq!(rig.streamer.counters().cells_failed, 1);
    rig.activator.refuse.clear();
    rig.streamer.set_wanted(a, false, None);
    rig.step();
    rig.streamer.set_wanted(a, true, None);
    rig.run(5);
    assert_eq!(rig.streamer.state(a), Active);
}

/// One seeded run of the integration gate: cells wanted and unwanted at random over slow,
/// jittery, failing IO. Returns the transition log.
fn soak(seed: u64) -> Vec<CellTransition> {
    let mut rng = Rng::stream(seed, StreamId(9));
    let cells: Vec<(CellId, u16)> = (0..24)
        .map(|i| (cell(100 + i % 6, 100 + i / 6), rng.range_u32(0..700) as u16))
        .collect();
    let config = StreamConfig {
        request_timeout_ticks: 40,
        max_retries: 2,
        retry_backoff_ticks: 2,
        activate_slice_entities: 400,
    };
    let mut rig = Rig::new(&cells, &[], config);
    // 50 to 500 ms at 60 Hz, out of order.
    rig.io.set_latency(3, 27);
    for &(c, _) in &cells {
        if rng.range_u32(0..6) == 0 {
            rig.io.fail_next(terrain_asset(c), rng.range_u32(1..5));
        }
    }
    let stalled = cells[rng.range_u32(0..24) as usize].0;
    rig.io.set_stalled(entities_asset(stalled), true);
    for tick in 0..400u32 {
        for _ in 0..rng.range_u32(0..4) {
            let (c, _) = cells[rng.range_u32(0..24) as usize];
            let due = (rng.range_u32(0..3) == 0).then(|| u64::from(tick + rng.range_u32(0..120)));
            rig.streamer.set_wanted(c, rng.range_u32(0..3) != 0, due);
        }
        if tick == 200 {
            rig.io.set_stalled(entities_asset(stalled), false);
        }
        rig.step();
        // No double spawn and nothing left behind: what is live is exactly what the states say.
        for &(c, entities) in &cells {
            let live = rig.activator.live.get(&c).map_or(0, |l| l.0);
            match rig.streamer.state(c) {
                Active => {
                    assert_eq!(live, u32::from(entities), "seed {seed} tick {tick} {c}");
                    assert!(rig.activator.active.contains_key(&c));
                }
                Unloaded | Requested | Loaded | Unloading => {
                    assert_eq!(live, 0, "seed {seed} tick {tick} {c}");
                    assert!(!rig.activator.active.contains_key(&c));
                }
                Activating | Deactivating => assert!(live <= u32::from(entities)),
            }
        }
        assert!(
            rig.activator.errors.is_empty(),
            "{:?}",
            rig.activator.errors
        );
    }
    // Want nothing and let it settle: every read is finished or cancelled, nothing is live.
    for &(c, _) in &cells {
        rig.streamer.set_wanted(c, false, None);
    }
    rig.run(60);
    assert_eq!(rig.io.outstanding(), 0, "seed {seed}");
    assert_eq!(rig.streamer.in_flight_bytes(), 0);
    assert_eq!(rig.streamer.resident_cells(), 0);
    assert!(rig.activator.live.is_empty() && rig.activator.active.is_empty());
    for state in [
        Unloaded,
        Requested,
        Loaded,
        Activating,
        Active,
        Deactivating,
        Unloading,
    ] {
        assert_eq!(rig.streamer.cells_in_state(state).count(), 0, "seed {seed}");
    }
    for pair in rig.log.windows(2) {
        if pair[0].cell == pair[1].cell {
            assert_eq!(pair[0].to, pair[1].from);
        }
    }
    rig.log
}

#[test]
fn a_thousand_runs_on_slow_jittery_failing_io_never_double_spawn_or_leak() {
    let mut active_seen = 0usize;
    for seed in 0..1_000 {
        let log = soak(seed);
        active_seen += log.iter().filter(|t| t.to == Active).count();
    }
    // The runs do real work: cells reach Active many times in every run on average.
    assert!(active_seen > 10_000, "{active_seen}");
}

#[test]
fn the_same_seed_gives_the_same_transitions() {
    assert_eq!(soak(4242), soak(4242));
    assert_ne!(soak(4242), soak(4243));
}
