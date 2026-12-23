//! Scene overrides and sequences in the world (NARR-09): override sets load and are checked,
//! claims resolve by owner then order, `apply_layers` sets layers and puts them back, the
//! mission's claims follow its journal, a sequence's hold while it plays, and a mission's
//! `StartSequence` plays from the library.

use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::{World, WorldDesc};
use euc_gameplay::{MemorySaveStorage, SaveKind, Saves};
use euc_narrative::mission::{add_mission_system, retry_mission, start_mission, MissionDirector};
use euc_narrative::quest::{
    MissionJournal, MissionState, QuestEffect, QuestEvent, QuestGraph, QuestKey, QuestSource,
};
use euc_narrative::save::JournalSaves;
use euc_narrative::scene::{
    add_scene_system, add_sequence_system, mission_overrides, play_sequence, skip_sequence,
    ActiveSequence, LayerApply, LayerOverride, OverrideOwner, SceneChange, SceneOverrideDef,
    SceneOverrideLibrary, SceneOverrides, SequenceLibrary, SequenceSettings, SequenceStarter,
    SETTING_SKIP_ENABLED,
};
use euc_narrative::tracks::{EffectKey, SequenceEvent, Track};
use euc_narrative::{CameraShot, NarrativeError, Sequence, SEQUENCE_VERSION};
use euc_reflect::settings::SettingValue;
use euc_world::{
    DataLayer, DataLayerId, DataLayerKind, DataLayerTable, LayerCondition, LayerContext,
    LayerState, PartitionRole,
};

fn key(name: &str) -> QuestKey {
    QuestKey::from_name(name)
}

fn set(name: &str, layers: &[(&str, LayerState)], population: &[&str]) -> SceneOverrideDef {
    SceneOverrideDef {
        name: name.into(),
        layers: layers
            .iter()
            .map(|(l, s)| LayerOverride {
                layer: key(l),
                state: *s,
            })
            .collect(),
        population: population.iter().map(|p| key(p)).collect(),
    }
}

fn library() -> SceneOverrideLibrary {
    let mut lib = SceneOverrideLibrary::default();
    for def in [
        set(
            "override.street",
            &[("layer.night", LayerState::Active)],
            &["profile.quiet"],
        ),
        set(
            "override.alarm",
            &[
                ("layer.night", LayerState::Loaded),
                ("layer.alarm", LayerState::Active),
            ],
            &["profile.guards", "profile.quiet"],
        ),
        set(
            "override.cine",
            &[("layer.night", LayerState::Inactive)],
            &["profile.empty"],
        ),
        set(
            "override.a",
            &[("layer.a", LayerState::Active)],
            &["profile.a"],
        ),
        set("override.b", &[("layer.b", LayerState::Active)], &[]),
    ] {
        lib.insert(def).unwrap();
    }
    lib
}

fn shot(start_s: f64) -> CameraShot {
    CameraShot {
        start_s,
        position: [0.0, 2.0, 5.0],
        look_at: [0.0, 0.0, 0.0],
        fov_deg: 50.0,
        cut: true,
    }
}

/// A 4 s sequence with checkpoints at 1 s and 2 s, claiming `overrides`, keying a tag at 3 s.
fn sequence(name: &str, overrides: &[&str]) -> Sequence {
    Sequence {
        version: SEQUENCE_VERSION,
        name: name.into(),
        length_s: 4.0,
        shots: vec![shot(0.0)],
        checkpoints: vec![1.0, 2.0],
        rails: vec![],
        tracks: vec![Track::Events {
            keys: vec![EffectKey {
                t: 3.0,
                effect: QuestEffect::SetTag {
                    tag: key("tag.seq"),
                    on: true,
                },
            }],
        }],
        overrides: overrides.iter().map(|o| key(o)).collect(),
    }
}

/// A mission: start → objective on `zone.a` (pushes `override.a`) → checkpoint 1 → trigger on
/// `zone.b` (pushes `override.b`, starts `seq.a`) → trigger on `zone.c` → succeed.
const MISSION: &str = r#"(
    version: 1, title: 1, failure: Checkpoint,
    objectives: [(id: 1, text: 11)],
    nodes: [
        (id: 10, kind: Start),
        (id: 20, kind: Objective(objective: 1, on: Overlap("zone.a")), effects: [PushOverride("override.a")]),
        (id: 30, kind: Checkpoint(1)),
        (id: 40, kind: Trigger(on: Overlap("zone.b")), effects: [PushOverride("override.b"), StartSequence("seq.a")]),
        (id: 50, kind: Trigger(on: Overlap("zone.c"))),
        (id: 60, kind: Succeed),
    ],
    edges: [(10, 20), (20, 30), (30, 40), (40, 50), (50, 60)],
)"#;

fn graph() -> Arc<QuestGraph> {
    Arc::new(
        QuestSource::from_ron(MISSION)
            .unwrap()
            .cook(AssetId(0x5c))
            .unwrap(),
    )
}

/// A world with the mission, sequence and scene systems, the library and sequences.
fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    add_mission_system(&mut world);
    add_sequence_system(&mut world);
    add_scene_system(&mut world);
    world.insert_resource(library());
    let mut seqs = SequenceLibrary::default();
    seqs.insert(Arc::new(sequence("seq.a", &["override.cine"])));
    world.insert_resource(seqs);
    world.insert_resource(ActiveSequence::new(60, SequenceSettings::default()));
    world.insert_resource(SceneOverrides::new());
    world
}

fn scene(world: &World) -> &SceneOverrides {
    world.resource::<SceneOverrides>().unwrap()
}

fn claimed(world: &World) -> Vec<(OverrideOwner, QuestKey)> {
    scene(world).claims().to_vec()
}

fn run(world: &mut World, n: usize) {
    for _ in 0..n {
        world.run_schedule();
    }
}

#[test]
fn override_sets_load_and_refuse_bad_ones() {
    let lib = library();
    let text = lib.to_ron().unwrap();
    let back = SceneOverrideLibrary::from_ron(&text).unwrap();
    assert_eq!(back.len(), lib.len());
    for name in ["override.street", "override.alarm", "override.cine"] {
        assert_eq!(back.get(key(name)), lib.get(key(name)));
    }
    // Names in the source are hashed.
    let named = SceneOverrideLibrary::from_ron(
        r#"(version: 1, overrides: [(name: "override.x", layers: [(layer: "layer.x", state: Active)], population: ["profile.x"])])"#,
    )
    .unwrap();
    let x = named.get(key("override.x")).unwrap();
    assert_eq!(x.layers[0].layer, key("layer.x"));
    assert_eq!(x.population, vec![key("profile.x")]);

    assert!(matches!(
        SceneOverrideLibrary::from_ron("(version: 2, overrides: [])"),
        Err(NarrativeError::BadVersion(2))
    ));
    let refused = |def: SceneOverrideDef| {
        let mut lib = SceneOverrideLibrary::default();
        lib.insert(def).unwrap_err()
    };
    assert!(matches!(
        refused(set("", &[], &[])),
        NarrativeError::Invalid(_)
    ));
    let many: Vec<String> = (0..65).map(|i| format!("layer.{i}")).collect();
    let many_layers: Vec<(&str, LayerState)> = many
        .iter()
        .map(|l| (l.as_str(), LayerState::Active))
        .collect();
    let e = refused(set("override.many", &many_layers, &[]));
    assert!(e.to_string().contains("override.many"), "{e}");
    let e = refused(set(
        "override.twice",
        &[
            ("layer.x", LayerState::Active),
            ("layer.x", LayerState::Inactive),
        ],
        &[],
    ));
    assert!(e.to_string().contains("override.twice"), "{e}");
    let people: Vec<String> = (0..17).map(|i| format!("profile.{i}")).collect();
    let people: Vec<&str> = people.iter().map(String::as_str).collect();
    let e = refused(set("override.crowd", &[], &people));
    assert!(e.to_string().contains("override.crowd"), "{e}");
    let mut lib = library();
    let e = lib.insert(set("override.street", &[], &[])).unwrap_err();
    assert!(e.to_string().contains("override.street"), "{e}");
    // A repeated name in a source is refused too.
    assert!(SceneOverrideLibrary::from_ron(
        r#"(version: 1, overrides: [(name: "a"), (name: "a")])"#
    )
    .is_err());
}

#[test]
fn claims_resolve_by_owner_then_order() {
    let g = graph();
    let mut world = world();
    let director = MissionDirector::new(g.clone(), vec![]);
    start_mission(&mut world, director, 1);
    // The game claims the street; the mission pushes the alarm; a sequence plays the cine.
    world
        .resource_mut::<SceneOverrides>()
        .unwrap()
        .claim(0, &[key("override.street")]);
    run(&mut world, 1);
    assert_eq!(
        scene(&world).layer(key("layer.night")),
        Some(LayerState::Active)
    );
    // A later set in one owner's list beats an earlier one, and population is the union in
    // first-claim order.
    world.resource_mut::<SceneOverrides>().unwrap().claim(
        0,
        &[
            key("override.street"),
            key("override.alarm"),
            key("override.nope"),
        ],
    );
    run(&mut world, 1);
    let s = scene(&world);
    assert_eq!(s.layer(key("layer.night")), Some(LayerState::Loaded));
    assert_eq!(s.layer(key("layer.alarm")), Some(LayerState::Active));
    assert_eq!(
        s.population(),
        &[key("profile.quiet"), key("profile.guards")]
    );
    assert_eq!(s.unknown(), &[key("override.nope")]);
    // The mission (zone.a pushes override.a) and a sequence over the game.
    world.send_event(QuestEvent::Overlap(key("zone.a")));
    run(&mut world, 2);
    assert!(claimed(&world).contains(&(OverrideOwner::Mission, key("override.a"))));
    play_sequence(
        &mut world,
        Arc::new(sequence("seq.game", &["override.cine"])),
    )
    .unwrap();
    run(&mut world, 1);
    let s = scene(&world);
    assert_eq!(
        s.layer(key("layer.night")),
        Some(LayerState::Inactive),
        "the sequence wins"
    );
    assert_eq!(
        s.claims().last(),
        Some(&(OverrideOwner::Sequence, key("override.cine")))
    );
    let order: Vec<OverrideOwner> = s.claims().iter().map(|c| c.0).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted, "claims in owner order");
    // The sequence plays out: the game's claim wins again.
    run(&mut world, 4 * 60 + 2);
    assert_eq!(
        scene(&world).layer(key("layer.night")),
        Some(LayerState::Loaded)
    );
    // A set the mission claims beats the game's for the same layer.
    let mut over = SceneOverrides::new();
    over.claim(3, &[key("override.street")]);
    over.claim(1, &[key("override.alarm")]);
    let journal = world.resource::<MissionJournal>().unwrap().clone();
    let mut changes = Vec::new();
    over.resolve(Some(&library()), Some((&g, &journal)), &[], &mut changes);
    assert_eq!(
        over.claims()[..2],
        [
            (OverrideOwner::Game(1), key("override.alarm")),
            (OverrideOwner::Game(3), key("override.street")),
        ],
        "game slots ascending"
    );
    assert_eq!(over.layer(key("layer.night")), Some(LayerState::Active));
}

fn layer(id: u32, name: &str, condition: LayerCondition, replicated: bool) -> DataLayer {
    DataLayer {
        id: DataLayerId(id),
        name: name.into(),
        kind: DataLayerKind::Mission,
        priority: 0,
        replicated,
        condition,
    }
}

fn table(role: PartitionRole) -> DataLayerTable {
    DataLayerTable::new(
        role,
        vec![
            layer(1, "layer.manual", LayerCondition::Manual, false),
            layer(2, "layer.cond", LayerCondition::Always, false),
            layer(3, "layer.rep", LayerCondition::Manual, true),
            layer(4, "layer.held", LayerCondition::Always, false),
        ],
    )
    .unwrap()
}

fn layer_lib() -> SceneOverrideLibrary {
    let mut lib = SceneOverrideLibrary::default();
    lib.insert(set(
        "override.all",
        &[
            ("layer.manual", LayerState::Active),
            ("layer.cond", LayerState::Inactive),
            ("layer.rep", LayerState::Active),
            ("layer.held", LayerState::Active),
            ("layer.none", LayerState::Active),
        ],
        &[],
    ))
    .unwrap();
    lib
}

#[test]
fn apply_layers_sets_and_puts_back() {
    let lib = layer_lib();
    let mut t = table(PartitionRole::Server);
    t.set_state(DataLayerId(1), LayerState::Loaded, 0).unwrap();
    t.evaluate(0, &LayerContext::default());
    // Layer 4 is held by an override before any claim.
    t.set_state(DataLayerId(4), LayerState::Loaded, 0).unwrap();
    assert_eq!(t.state(DataLayerId(2)), LayerState::Active);

    let mut s = SceneOverrides::new();
    s.claim(0, &[key("override.all")]);
    s.resolve(Some(&lib), None, &[], &mut Vec::new());
    let done = s.apply_layers(&mut t, 1);
    assert_eq!(done.set, 4);
    assert_eq!(done.unknown, vec![key("layer.none")]);
    assert!(done.refused.is_empty());
    assert_eq!(t.state(DataLayerId(1)), LayerState::Active);
    assert_eq!(t.state(DataLayerId(2)), LayerState::Inactive);
    assert_eq!(t.state(DataLayerId(3)), LayerState::Active);
    assert_eq!(t.state(DataLayerId(4)), LayerState::Active);
    // A second call with no change does nothing.
    assert_eq!(s.apply_layers(&mut t, 2), LayerApply::default());

    s.release(0);
    s.resolve(Some(&lib), None, &[], &mut Vec::new());
    let done = s.apply_layers(&mut t, 3);
    assert_eq!(done.restored, 4);
    assert_eq!(
        t.state(DataLayerId(1)),
        LayerState::Loaded,
        "manual: put back"
    );
    assert!(
        !t.is_overridden(DataLayerId(2)),
        "conditioned: override cleared"
    );
    t.evaluate(4, &LayerContext::default());
    assert_eq!(
        t.state(DataLayerId(2)),
        LayerState::Active,
        "its condition decides"
    );
    assert_eq!(t.state(DataLayerId(3)), LayerState::Inactive);
    assert_eq!(
        t.state(DataLayerId(4)),
        LayerState::Loaded,
        "held before: put back"
    );
    assert!(t.is_overridden(DataLayerId(4)));

    // On a client the replicated layer is refused and the rest apply.
    let mut t = table(PartitionRole::Client);
    let mut s = SceneOverrides::new();
    s.claim(0, &[key("override.all")]);
    s.resolve(Some(&lib), None, &[], &mut Vec::new());
    let done = s.apply_layers(&mut t, 1);
    assert_eq!(done.set, 3);
    assert_eq!(done.refused.len(), 1);
    assert_eq!(done.refused[0].0, key("layer.rep"));
    assert_eq!(t.state(DataLayerId(1)), LayerState::Active);
    assert_eq!(t.state(DataLayerId(3)), LayerState::Inactive);
}

#[test]
fn scene_changes_report_layers_and_population() {
    let lib = library();
    let mut s = SceneOverrides::new();
    let mut changes = Vec::new();
    s.claim(0, &[key("override.street")]);
    s.resolve(Some(&lib), None, &[], &mut changes);
    assert_eq!(
        changes,
        vec![
            SceneChange::Layer {
                layer: key("layer.night"),
                state: Some(LayerState::Active)
            },
            SceneChange::Population {
                name: key("profile.quiet"),
                on: true
            },
        ]
    );
    // A change: the alarm on top.
    changes.clear();
    s.claim(0, &[key("override.street"), key("override.alarm")]);
    s.resolve(Some(&lib), None, &[], &mut changes);
    let (alarm, night) = (key("layer.alarm"), key("layer.night"));
    let mut layers = vec![
        SceneChange::Layer {
            layer: alarm,
            state: Some(LayerState::Active),
        },
        SceneChange::Layer {
            layer: night,
            state: Some(LayerState::Loaded),
        },
    ];
    if night < alarm {
        layers.reverse();
    }
    layers.push(SceneChange::Population {
        name: key("profile.guards"),
        on: true,
    });
    assert_eq!(changes, layers);
    // A release: layers by key, then population off, then on.
    changes.clear();
    s.claim(0, &[key("override.cine")]);
    s.resolve(Some(&lib), None, &[], &mut changes);
    let mut layers = vec![
        SceneChange::Layer {
            layer: alarm,
            state: None,
        },
        SceneChange::Layer {
            layer: night,
            state: Some(LayerState::Inactive),
        },
    ];
    if night < alarm {
        layers.reverse();
    }
    let mut off = vec![key("profile.quiet"), key("profile.guards")];
    off.sort();
    layers.extend(
        off.into_iter()
            .map(|name| SceneChange::Population { name, on: false }),
    );
    layers.push(SceneChange::Population {
        name: key("profile.empty"),
        on: true,
    });
    assert_eq!(changes, layers);
    // Nothing changed: nothing reported.
    changes.clear();
    s.resolve(Some(&lib), None, &[], &mut changes);
    assert!(changes.is_empty());
}

#[test]
fn mission_overrides_follow_the_journal() {
    let g = graph();
    let mut world = world();
    let mut saves = Saves::new(MemorySaveStorage::new());
    saves.autosave_interval_secs = 0.0;
    saves.checkpoint_saves = false;
    saves
        .participants
        .push(Arc::new(JournalSaves::from_graphs([g.clone()])));
    world.insert_resource(saves);
    start_mission(&mut world, MissionDirector::new(g.clone(), vec![]), 1);
    let mission_claims = |world: &World| {
        let mut out = Vec::new();
        mission_overrides(&g, world.resource::<MissionJournal>().unwrap(), &mut out);
        out
    };
    run(&mut world, 1);
    assert!(mission_claims(&world).is_empty());
    world.send_event(QuestEvent::Overlap(key("zone.a")));
    run(&mut world, 2);
    assert_eq!(mission_claims(&world), vec![key("override.a")]);
    assert_eq!(
        claimed(&world),
        vec![(OverrideOwner::Mission, key("override.a"))]
    );
    // Saved at the checkpoint.
    Saves::save_now(&world, "cp", SaveKind::Checkpoint).unwrap();
    world.send_event(QuestEvent::Overlap(key("zone.b")));
    run(&mut world, 2);
    assert_eq!(
        mission_claims(&world),
        vec![key("override.a"), key("override.b")]
    );
    // Failing releases them all.
    world.resource_mut::<MissionJournal>().unwrap().fail();
    run(&mut world, 1);
    assert!(mission_claims(&world).is_empty());
    assert!(!claimed(&world)
        .iter()
        .any(|c| c.0 == OverrideOwner::Mission));
    // A retry to the checkpoint brings back what was latched before it.
    world.resource_mut::<Saves>().unwrap().checkpoint_slot = "none".into();
    retry_mission(&mut world).unwrap();
    run(&mut world, 1);
    assert_eq!(mission_claims(&world), vec![key("override.a")]);
    assert_eq!(
        claimed(&world),
        vec![(OverrideOwner::Mission, key("override.a"))]
    );
    // A success releases them.
    world.send_event(QuestEvent::Overlap(key("zone.b")));
    run(&mut world, 2);
    world.send_event(QuestEvent::Overlap(key("zone.c")));
    run(&mut world, 2);
    assert_eq!(
        world.resource::<MissionJournal>().unwrap().state,
        MissionState::Succeeded
    );
    assert!(!claimed(&world)
        .iter()
        .any(|c| c.0 == OverrideOwner::Mission));
    // A loaded journal claims what it has latched.
    Saves::load_now(&mut world, "cp").unwrap();
    run(&mut world, 1);
    let mission: Vec<_> = claimed(&world)
        .into_iter()
        .filter(|c| c.0 == OverrideOwner::Mission)
        .collect();
    assert_eq!(mission, vec![(OverrideOwner::Mission, key("override.a"))]);
}

#[test]
fn sequence_overrides_hold_while_it_plays_and_pop_on_skip() {
    let mut world = world();
    let cine = (OverrideOwner::Sequence, key("override.cine"));
    play_sequence(&mut world, Arc::new(sequence("seq.b", &["override.cine"]))).unwrap();
    run(&mut world, 1);
    assert_eq!(claimed(&world), vec![cine]);
    // A skip to a middle checkpoint keeps them.
    assert!(skip_sequence(&mut world));
    run(&mut world, 1);
    assert_eq!(claimed(&world), vec![cine]);
    assert!(skip_sequence(&mut world));
    run(&mut world, 1);
    assert_eq!(claimed(&world), vec![cine]);
    // Past the last checkpoint: released on the next scene run.
    assert!(skip_sequence(&mut world));
    run(&mut world, 1);
    assert!(claimed(&world).is_empty());
    assert!(!skip_sequence(&mut world), "nothing plays");
    // Playing to the end releases them.
    play_sequence(&mut world, Arc::new(sequence("seq.b", &["override.cine"]))).unwrap();
    run(&mut world, 60);
    assert_eq!(claimed(&world), vec![cine]);
    run(&mut world, 3 * 60 + 2);
    assert!(claimed(&world).is_empty());
    // With skipping off, a skip does nothing and they stay.
    world
        .resource_mut::<ActiveSequence>()
        .unwrap()
        .settings
        .skip_enabled = false;
    play_sequence(&mut world, Arc::new(sequence("seq.b", &["override.cine"]))).unwrap();
    run(&mut world, 1);
    assert!(!skip_sequence(&mut world));
    run(&mut world, 1);
    assert_eq!(claimed(&world), vec![cine]);
}

fn sent<T: euc_ecs::Event + Clone>(world: &World) -> Vec<T> {
    world.read_events::<T>()
}

#[test]
fn start_sequence_effects_play_from_the_library() {
    let mut world = world();
    let started = |world: &World| {
        let a = world.resource::<ActiveSequence>().unwrap();
        (
            a.sequencer.sequence().map(|s| s.name.clone()),
            a.started_by(),
            a.missing(),
        )
    };
    world.insert_resource(MissionJournal::new(&graph(), 1));
    world.resource_mut::<MissionJournal>().unwrap().state = MissionState::Active;
    // Sent before a run, an event is read on the run after (the ECS's one-run lag).
    world.send_event(QuestEffect::StartSequence(key("seq.a")));
    run(&mut world, 2);
    assert_eq!(
        started(&world),
        (Some("seq.a".into()), Some(SequenceStarter::Mission), 0)
    );
    // Two in one run: the last plays.
    let mut seqs = SequenceLibrary::default();
    seqs.insert(Arc::new(sequence("seq.a", &[])));
    seqs.insert(Arc::new(sequence("seq.c", &[])));
    world.insert_resource(seqs);
    world.send_event(QuestEffect::StartSequence(key("seq.a")));
    world.send_event(QuestEffect::StartSequence(key("seq.c")));
    run(&mut world, 2);
    assert_eq!(started(&world).0.as_deref(), Some("seq.c"));
    // An unknown key: counted, nothing new plays.
    world.send_event(QuestEffect::StartSequence(key("seq.nope")));
    run(&mut world, 2);
    assert_eq!(started(&world).0.as_deref(), Some("seq.c"));
    assert_eq!(started(&world).2, 1);
    // A sequence's effect keys arrive as QuestEffect events.
    let mut seen = false;
    for _ in 0..4 * 60 {
        run(&mut world, 1);
        if sent::<QuestEffect>(&world).contains(&QuestEffect::SetTag {
            tag: key("tag.seq"),
            on: true,
        }) {
            assert!(
                sent::<SequenceEvent>(&world).contains(&SequenceEvent::Effect(
                    QuestEffect::SetTag {
                        tag: key("tag.seq"),
                        on: true
                    }
                ))
            );
            seen = true;
            break;
        }
    }
    assert!(seen, "the effect key fired");
}

#[test]
fn a_failed_mission_stops_its_sequence_and_pops_its_overrides() {
    let g = graph();
    let mut world = world();
    start_mission(&mut world, MissionDirector::new(g.clone(), vec![]), 1);
    world.send_event(QuestEvent::Overlap(key("zone.a")));
    run(&mut world, 2);
    world.send_event(QuestEvent::Overlap(key("zone.b")));
    // Mission run, then the sequence plays on the next run, then the scene claims it.
    run(&mut world, 3);
    let a = world.resource::<ActiveSequence>().unwrap();
    assert_eq!(a.started_by(), Some(SequenceStarter::Mission));
    assert!(claimed(&world).contains(&(OverrideOwner::Sequence, key("override.cine"))));
    world.resource_mut::<MissionJournal>().unwrap().fail();
    run(&mut world, 1);
    assert!(!world
        .resource::<ActiveSequence>()
        .unwrap()
        .sequencer
        .is_playing());
    assert!(
        sent::<SequenceEvent>(&world).is_empty(),
        "fires nothing more"
    );
    run(&mut world, 1);
    assert!(claimed(&world).is_empty());
    for _ in 0..4 * 60 {
        run(&mut world, 1);
        assert!(sent::<SequenceEvent>(&world).is_empty());
    }

    // A game-started sequence plays on through a failed mission.
    play_sequence(&mut world, Arc::new(sequence("seq.b", &[]))).unwrap();
    run(&mut world, 2);
    assert!(world
        .resource::<ActiveSequence>()
        .unwrap()
        .sequencer
        .is_playing());

    // A mission that succeeds lets its sequence finish.
    let mut world = self::world();
    start_mission(&mut world, MissionDirector::new(g.clone(), vec![]), 1);
    for zone in ["zone.a", "zone.b", "zone.c"] {
        world.send_event(QuestEvent::Overlap(key(zone)));
        run(&mut world, 2);
    }
    assert_eq!(
        world.resource::<MissionJournal>().unwrap().state,
        MissionState::Succeeded
    );
    assert!(world
        .resource::<ActiveSequence>()
        .unwrap()
        .sequencer
        .is_playing());
    let mut ended = false;
    for _ in 0..4 * 60 + 2 {
        run(&mut world, 1);
        ended |= sent::<SequenceEvent>(&world).contains(&SequenceEvent::Ended);
    }
    assert!(ended, "it plays to its end");
}

#[test]
fn sequences_at_version_3_round_trip_and_older_ones_load() {
    let seq = sequence("seq.r", &["override.cine"]);
    let back = Sequence::from_ron(&seq.to_ron().unwrap()).unwrap();
    assert_eq!(back, seq);
    for version in [1, 2] {
        let mut old = sequence("seq.old", &[]);
        old.version = version;
        if version == 1 {
            old.tracks.clear();
        }
        let back = Sequence::from_ron(&old.to_ron().unwrap()).unwrap();
        assert_eq!(back, old);
        assert!(back.overrides.is_empty());
    }
    let mut bad = sequence("seq.bad", &["override.cine"]);
    bad.version = 2;
    let e = Sequence::from_ron(&bad.to_ron().unwrap()).unwrap_err();
    assert!(e.to_string().contains("seq.bad"), "{e}");
    let mut newer = sequence("seq.new", &[]);
    newer.version = SEQUENCE_VERSION + 1;
    assert!(matches!(
        newer.validate(),
        Err(NarrativeError::BadVersion(_))
    ));
}

#[test]
fn skip_setting_is_read() {
    let with = |v: Option<bool>| {
        SequenceSettings::from_values(|k| {
            (k == SETTING_SKIP_ENABLED)
                .then_some(v.map(SettingValue::Bool))
                .flatten()
        })
    };
    assert!(!with(Some(false)).skip_enabled);
    assert!(with(Some(true)).skip_enabled);
    assert!(with(None).skip_enabled);
    assert!(SequenceSettings::default().skip_enabled);
}
