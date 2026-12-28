//! Missions in the game (GAME-11): the mission system feeds gameplay events to the journal,
//! fails the mission on the game's rules, and retries from the last checkpoint with the world as
//! it was there; the bot plays the sample heist to the end through the world.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::{
    send_damage, ActiveGameMode, AttributeSet, AttributeSetDef, CombatPlugin, ControllerKind,
    DamageRequest, DamageSource, DamageTaker, GameplayPlugin, HitZone, LifeState, MatchState,
    MemorySaveStorage, PlayerController, PlayerId, RespawnRequest, RespawnRules, SaveError,
    SaveKind, SaveStorage, Saves, TagRegistry, TagTable,
};
use euc_math::Vec3;
use euc_narrative::mission::{
    add_mission_system, retry_mission, start_mission, FailRule, MissionDirector, MissionEnded,
    MissionRetried,
};
use euc_narrative::quest::{
    MissionJournal, MissionState, NodeState, QuestEffect, QuestEvent, QuestGraph, QuestKey,
    QuestSource,
};
use euc_narrative::runner::MissionRunner;
use euc_narrative::save::JournalSaves;
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, SimJobs};

const HEIST: &str = include_str!("data/heist.mquest");
const SET: &str = r#"(
    name: "character",
    attributes: [(name: "health", default: 100.0, min: Some(0.0), max: Some(100.0))],
)"#;

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn heist(source: &str) -> Arc<QuestGraph> {
    Arc::new(
        QuestSource::from_ron(source)
            .unwrap()
            .cook(AssetId(0x51))
            .unwrap(),
    )
}

struct Game {
    world: World,
    graph: Arc<QuestGraph>,
    player: Entity,
    escort: Entity,
}

fn body(world: &mut World) -> Entity {
    let e = world.spawn();
    world
        .insert(
            e,
            AttributeSet::new(&AttributeSetDef::from_ron(SET).unwrap()),
        )
        .unwrap();
    world.insert(e, DamageTaker::default()).unwrap();
    e
}

/// A world with combat, saves, one player and an escort, playing `source`.
fn game(source: &str, saves: bool) -> Game {
    let mut world = World::new(WorldDesc::default());
    let tags = TagTable {
        tags: vec!["Damage".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&tags).unwrap());
    CombatPlugin.install(&mut world);
    add_mission_system(&mut world);
    let graph = heist(source);
    if saves {
        let mut s = Saves::new(MemorySaveStorage::new());
        s.autosave_interval_secs = 0.0;
        s.participants
            .push(Arc::new(JournalSaves::from_graphs([graph.clone()])));
        world.insert_resource(s);
    }
    let player = body(&mut world);
    let controller = world.spawn();
    world
        .insert(
            controller,
            PlayerController {
                player: PlayerId(1),
                kind: ControllerKind::LocalHuman,
                pawn: Some(player),
                camera_rig: None,
            },
        )
        .unwrap();
    let escort = body(&mut world);
    let rules = vec![FailRule::PlayerKilled, FailRule::Lost(escort)];
    let effects = start_mission(
        &mut world,
        MissionDirector::new(graph.clone(), rules),
        0x5eed,
    );
    assert_eq!(
        effects,
        [QuestEffect::SetLayer {
            layer: key("heist_layer"),
            loaded: true
        }]
    );
    Game {
        world,
        graph,
        player,
        escort,
    }
}

fn hurt(world: &mut World, target: Entity, amount: f32) {
    let damage_type = world
        .resource::<TagRegistry>()
        .unwrap()
        .get("Damage")
        .unwrap();
    send_damage(
        world,
        DamageRequest {
            instigator: None,
            target,
            amount,
            damage_type,
            hit_zone: HitZone::Body,
            impulse: Vec3::new(0.0, 0.0, -1.0),
            source: DamageSource::Weapon { shot_seq: 1 },
        },
    );
}

/// Raises gameplay events, then runs ticks until the mission system has seen them.
fn raise(world: &mut World, events: &[QuestEvent]) {
    for &e in events {
        world.send_event(e);
    }
    world.run_fixed_ticks(2);
}

fn journal(world: &World) -> &MissionJournal {
    world.resource::<MissionJournal>().unwrap()
}

fn health(world: &World, e: Entity) -> f32 {
    world
        .get::<AttributeSet>(e)
        .unwrap()
        .current("health")
        .unwrap()
}

fn to_checkpoint(g: &mut Game) {
    raise(
        &mut g.world,
        &[
            QuestEvent::Overlap(key("vault_door")),
            QuestEvent::Item {
                item: key("coin"),
                count: 3,
            },
        ],
    );
    assert_eq!(journal(&g.world).checkpoint, Some(1));
}

#[test]
fn fail_then_retry_restores_checkpoint() {
    let mut g = game(HEIST, true);
    hurt(&mut g.world, g.player, 30.0);
    g.world.run_fixed_ticks(1);
    to_checkpoint(&mut g);
    // The game's save system writes the checkpoint save the mission asked for.
    Saves::save_now(&g.world, "checkpoint", SaveKind::Checkpoint).unwrap();
    let at_checkpoint = journal(&g.world).to_save_bytes();

    // Past the checkpoint the player is killed: the mission fails, and says it can retry.
    hurt(&mut g.world, g.player, 100.0);
    g.world.run_fixed_ticks(2);
    assert_eq!(journal(&g.world).state, MissionState::Failed);
    assert_eq!(
        g.world.read_events::<MissionEnded>(),
        [MissionEnded {
            state: MissionState::Failed,
            can_retry: true
        }]
    );
    assert_eq!(
        g.world.resource::<ActiveGameMode>().unwrap().state,
        MatchState::Ended
    );

    // The retry puts the journal back at the checkpoint, the player alive at the health they
    // had there, and asks for a respawn.
    let retried = retry_mission(&mut g.world).unwrap();
    assert_eq!(retried, MissionRetried { from: Some(1) });
    let j = journal(&g.world);
    assert_eq!(j.state, MissionState::Active);
    assert_eq!(j.to_save_bytes(), at_checkpoint);
    assert_eq!(j.node(&g.graph, 50), Some(NodeState::Armed));
    assert_eq!(health(&g.world, g.player), 70.0);
    assert_eq!(
        g.world.get::<DamageTaker>(g.player).unwrap().state,
        LifeState::Alive
    );
    assert!(g.world.get::<RespawnRequest>(g.player).is_some());
    assert_eq!(
        g.world.resource::<ActiveGameMode>().unwrap().state,
        MatchState::InProgress
    );
    assert_eq!(g.world.resource::<MissionDirector>().unwrap().retries, 1);
    g.world.run_fixed_ticks(1);
    assert_eq!(
        g.world.read_events::<QuestEffect>(),
        [QuestEffect::SetLayer {
            layer: key("heist_layer"),
            loaded: true
        }]
    );
    assert_eq!(
        g.world.read_events::<MissionRetried>(),
        [MissionRetried { from: Some(1) }]
    );
    assert!(
        retry_mission(&mut g.world).is_err(),
        "only a failed mission"
    );

    // The quiet way out finishes it this time.
    raise(
        &mut g.world,
        &[QuestEvent::Chose {
            choice: 7,
            option: 1,
        }],
    );
    raise(&mut g.world, &[QuestEvent::Overlap(key("exit"))]);
    assert_eq!(journal(&g.world).state, MissionState::Succeeded);
}

#[test]
fn losing_the_escort_fails_and_policies_decide_the_retry() {
    // Without a checkpoint save the journal still rewinds to its checkpoint.
    let mut g = game(HEIST, false);
    to_checkpoint(&mut g);
    hurt(&mut g.world, g.escort, 500.0);
    g.world.run_fixed_ticks(2);
    assert_eq!(journal(&g.world).state, MissionState::Failed);
    assert_eq!(
        retry_mission(&mut g.world).unwrap(),
        MissionRetried { from: Some(1) }
    );

    // Restart goes back to the start.
    let mut g = game(
        &HEIST.replace("failure: Checkpoint", "failure: Restart"),
        false,
    );
    to_checkpoint(&mut g);
    raise(
        &mut g.world,
        &[QuestEvent::Chose {
            choice: 7,
            option: 0,
        }],
    );
    assert_eq!(journal(&g.world).state, MissionState::Failed);
    assert_eq!(
        retry_mission(&mut g.world).unwrap(),
        MissionRetried { from: None }
    );
    assert_eq!(journal(&g.world).checkpoint, None);
    assert_eq!(journal(&g.world).node(&g.graph, 21), Some(NodeState::Armed));

    // Abandon does not retry, and says so when it ends.
    let mut g = game(
        &HEIST.replace("failure: Checkpoint", "failure: Abandon"),
        false,
    );
    hurt(&mut g.world, g.player, 500.0);
    g.world.run_fixed_ticks(2);
    assert_eq!(
        g.world.read_events::<MissionEnded>(),
        [MissionEnded {
            state: MissionState::Failed,
            can_retry: false
        }]
    );
    assert!(retry_mission(&mut g.world).is_err());

    // Someone else dying is not a rule.
    let mut g = game(HEIST, false);
    let stranger = body(&mut g.world);
    hurt(&mut g.world, stranger, 500.0);
    g.world.run_fixed_ticks(2);
    assert_eq!(journal(&g.world).state, MissionState::Active);
}

#[test]
fn the_bot_plays_the_sample_mission_to_the_end() {
    let mut g = game(HEIST, false);
    let choices = BTreeMap::from([(7, 1)]);
    let mut seen = Vec::new();
    for _ in 0..16 {
        let mut bot = MissionRunner::new(g.graph.clone(), 0, choices.clone());
        bot.journal = journal(&g.world).clone();
        let Some((_, event)) = bot.next_event() else {
            break;
        };
        g.world.send_event(event);
        g.world.run_fixed_ticks(1);
        g.world.run_fixed_ticks(1);
        seen.extend(g.world.read_events::<QuestEffect>());
        if !g.world.read_events::<MissionEnded>().is_empty() {
            break;
        }
    }
    assert_eq!(journal(&g.world).state, MissionState::Succeeded);
    assert!(seen.contains(&QuestEffect::Checkpoint(1)));
    assert!(seen.contains(&QuestEffect::GiveItem {
        item: key("gold"),
        count: 5
    }));
    assert_eq!(
        g.world.resource::<ActiveGameMode>().unwrap().state,
        MatchState::Ended
    );
}

/// The heist with a medkit handed out by a gate right after the checkpoint, in the same event.
fn with_medkit() -> String {
    HEIST
        .replace(
            "(id: 50, kind: Branch(choice: 7)),",
            "(id: 45, kind: Gate(Any), effects: [GiveItem(item: \"medkit\", count: 1), StartSequence(\"briefing\")]),\n        (id: 50, kind: Branch(choice: 7)),",
        )
        .replace("(40, 50)", "(40, 45), (45, 50)")
}

fn medkit() -> QuestEffect {
    QuestEffect::GiveItem {
        item: key("medkit"),
        count: 1,
    }
}

#[test]
fn retries_never_apply_an_effect_twice() {
    for saves in [true, false] {
        let mut g = game(&with_medkit(), saves);
        raise(
            &mut g.world,
            &[
                QuestEvent::Overlap(key("vault_door")),
                QuestEvent::Item {
                    item: key("coin"),
                    count: 3,
                },
            ],
        );
        // The medkit came with the checkpoint, before its save was written.
        assert!(g.world.read_events::<QuestEffect>().contains(&medkit()));
        if saves {
            Saves::save_now(&g.world, "checkpoint", SaveKind::Checkpoint).unwrap();
        }
        hurt(&mut g.world, g.player, 500.0);
        g.world.run_fixed_ticks(2);
        assert_eq!(
            retry_mission(&mut g.world).unwrap(),
            MissionRetried { from: Some(1) }
        );
        g.world.run_fixed_ticks(1);
        // Neither the medkit nor the briefing again: only the layer load.
        assert_eq!(
            g.world.read_events::<QuestEffect>(),
            [QuestEffect::SetLayer {
                layer: key("heist_layer"),
                loaded: true
            }],
            "saves: {saves}"
        );
        assert_eq!(
            journal(&g.world).node(&g.graph, 45),
            Some(NodeState::Latched)
        );
        assert_eq!(journal(&g.world).node(&g.graph, 50), Some(NodeState::Armed));
    }
}

/// Writes `game`'s checkpoint slot with a save whose playtime is `marker`, so a test can tell
/// whether a retry applied it.
fn write_checkpoint_from(g: &mut Game, from: &mut World, marker: f64) {
    from.resource_mut::<Saves>().unwrap().playtime_secs = marker;
    Saves::save_now(from, "checkpoint", SaveKind::Checkpoint).unwrap();
    let bytes = from
        .resource::<Saves>()
        .unwrap()
        .storage
        .read("checkpoint")
        .unwrap();
    let saves = g.world.resource::<Saves>().unwrap();
    saves.storage.write("checkpoint", &bytes).unwrap();
}

#[test]
fn a_retry_ignores_a_checkpoint_save_of_another_mission() {
    let mut g = game(HEIST, true);
    g.world.resource_mut::<Saves>().unwrap().checkpoint_saves = false;
    // Another mission under way in another world, saved into this game's checkpoint slot.
    let other = Arc::new(
        QuestSource::from_ron(HEIST)
            .unwrap()
            .cook(AssetId(0x52))
            .unwrap(),
    );
    assert_ne!(other.mission(), g.graph.mission());
    let mut elsewhere = World::new(WorldDesc::default());
    let mut s = Saves::new(MemorySaveStorage::new());
    s.participants
        .push(Arc::new(JournalSaves::from_graphs([other.clone()])));
    elsewhere.insert_resource(s);
    let mut j = MissionJournal::new(&other, 7);
    j.apply_event(&other, QuestEvent::Start, &mut Vec::new())
        .unwrap();
    elsewhere.insert_resource(j);
    write_checkpoint_from(&mut g, &mut elsewhere, 1234.0);

    to_checkpoint(&mut g);
    hurt(&mut g.world, g.player, 500.0);
    g.world.run_fixed_ticks(2);
    assert_eq!(
        retry_mission(&mut g.world).unwrap(),
        MissionRetried { from: Some(1) }
    );
    assert_eq!(journal(&g.world).mission, g.graph.mission());
    assert_eq!(journal(&g.world).checkpoint, Some(1));
    assert!(
        g.world.resource::<Saves>().unwrap().playtime_secs < 1000.0,
        "the other mission's save was not applied"
    );
}

#[test]
fn a_retry_ignores_a_checkpoint_save_from_before_the_checkpoint() {
    let mut g = game(HEIST, true);
    // A save from before checkpoint 1; the checkpoint's own save never came (saves at
    // checkpoints are off, or it is still pending).
    g.world.resource_mut::<Saves>().unwrap().playtime_secs = 1234.0;
    Saves::save_now(&g.world, "checkpoint", SaveKind::Checkpoint).unwrap();
    let saves = g.world.resource_mut::<Saves>().unwrap();
    saves.playtime_secs = 0.0;
    saves.checkpoint_saves = false;
    to_checkpoint(&mut g);
    hurt(&mut g.world, g.player, 500.0);
    g.world.run_fixed_ticks(2);
    assert_eq!(
        retry_mission(&mut g.world).unwrap(),
        MissionRetried { from: Some(1) }
    );
    assert_eq!(journal(&g.world).checkpoint, Some(1));
    assert!(g.world.resource::<Saves>().unwrap().playtime_secs < 1000.0);
}

#[derive(Default)]
struct Slow {
    slots: MemorySaveStorage,
    /// Whether the retry has begun, and whether a read came since.
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

/// Holds every write until the retry has begun. Then a read that did not wait for the write has
/// a fifth of a second to come first, and finds nothing.
impl SaveStorage for Slow {
    fn write(&self, slot: &str, bytes: &[u8]) -> Result<(), SaveError> {
        let state = self.state.lock().unwrap();
        let state = self.changed.wait_while(state, |s| !s.0).unwrap();
        let early = Duration::from_millis(200);
        let held = self.changed.wait_timeout_while(state, early, |s| !s.1);
        drop(held.unwrap());
        self.slots.write(slot, bytes)
    }

    fn read(&self, slot: &str) -> Result<Vec<u8>, SaveError> {
        let found = self.slots.read(slot);
        self.state.lock().unwrap().1 = true;
        self.changed.notify_all();
        found
    }
}

#[test]
fn a_retry_waits_for_the_checkpoint_save() {
    let mut g = game(HEIST, true);
    let storage = Arc::new(Slow::default());
    g.world.resource_mut::<Saves>().unwrap().storage = storage.clone();
    g.world.insert_resource(SimJobs::new(2));
    let physics = PhysicsPlugin::new(PhysicsWorldDesc::default());
    physics.install(&mut g.world).unwrap();
    let respawn = RespawnRules {
        kill_height: -100.0,
    };
    GameplayPlugin { respawn }.install(&mut g.world).unwrap();
    to_checkpoint(&mut g);
    // The save asked for at the checkpoint is being written, and no reader finds it yet.
    let saves = g.world.resource_mut::<Saves>().unwrap();
    assert!(saves.is_saving("checkpoint"));
    assert!(storage.slots.read("checkpoint").is_err());
    saves.playtime_secs = 1234.0;
    hurt(&mut g.world, g.player, 500.0);
    g.world.run_fixed_ticks(2);
    assert_eq!(journal(&g.world).state, MissionState::Failed);
    storage.state.lock().unwrap().0 = true;
    storage.changed.notify_all();
    assert_eq!(
        retry_mission(&mut g.world).unwrap(),
        MissionRetried { from: Some(1) }
    );
    let playtime = g.world.resource::<Saves>().unwrap().playtime_secs;
    assert!(playtime < 1000.0, "the checkpoint's save was not applied");
}
