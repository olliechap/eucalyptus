//! The impact table (VFX-09): coverage of every physics surface, fallback order, binding, and
//! the latency from a hit to its effect. CPU only, except `impact_spawns_in_the_hit_frame`
//! (its feature's material runtime needs a device), which returns early without an adapter.

mod common;

use std::sync::{Arc, Mutex};

use euc_audio_types::SoundEventId;
use euc_ecs::{ScheduleLabel, SystemDesc, World, WorldDesc};
use euc_materials::Decals;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{MaterialTable, PhysicsMaterial, SurfaceType};
use euc_renderer::MaterialId;
use euc_vfx::{
    physics_surfaces, DecalPool, DecalSet, DecalVariant, ImpactEvent, ImpactHandle, ImpactKind,
    ImpactPlugin, ImpactSound, ImpactTable, ImpactTableError, ImpactTableIssue, ImpactTableSource,
    Impacts, VfxSeed, VfxSystem, VfxSystemId, EXAMPLE_IMPACT_TABLE,
};

const SMALL: ImpactKind = ImpactKind::from_name("small");
const LARGE: ImpactKind = ImpactKind::from_name("large");
const DEFAULT: SurfaceType = SurfaceType(0);
const HARD: SurfaceType = SurfaceType(1);
const SOFT: SurfaceType = SurfaceType(2);

fn materials(surfaces: &[u16]) -> MaterialTable {
    let mut table = MaterialTable::new();
    for (i, &s) in surfaces.iter().enumerate() {
        table
            .add(PhysicsMaterial {
                name: format!("m{i}"),
                surface: SurfaceType(s),
                ..PhysicsMaterial::default()
            })
            .unwrap();
    }
    table
}

fn example() -> ImpactTableSource {
    ImpactTableSource::from_ron(EXAMPLE_IMPACT_TABLE).expect("example parses")
}

fn issues(source: &ImpactTableSource, surfaces: &[SurfaceType]) -> Vec<ImpactTableIssue> {
    ImpactTable::validate(source, surfaces, &[])
}

#[test]
fn impact_table_covers_every_surface() {
    // The example covers the physics surfaces it names, every pair answered.
    let surfaces = physics_surfaces(&materials(&[1, 2, 2]));
    assert_eq!(surfaces, [DEFAULT, HARD, SOFT]);
    let table = ImpactTable::cook(&example(), &surfaces, &[]).expect("example cooks");
    for (kind, _) in table.kinds() {
        for (surface, _) in table.surfaces() {
            let hit = table.lookup(kind, surface, 0.0);
            assert!(
                hit.vfx.is_some() && hit.sound.is_some(),
                "{kind:?} {surface:?}"
            );
        }
    }

    // A physics surface the table does not name is refused, even with a default.
    let mut with_default = example();
    with_default.default = Some(Default::default());
    let surfaces = physics_surfaces(&materials(&[1, 7]));
    assert_eq!(
        issues(&with_default, &surfaces),
        [ImpactTableIssue::MissingSurface(SurfaceType(7))]
    );
    match ImpactTable::cook(&with_default, &surfaces, &[]) {
        Err(ImpactTableError::Invalid(found)) => {
            assert_eq!(found, [ImpactTableIssue::MissingSurface(SurfaceType(7))])
        }
        other => panic!("cooked a table missing a surface: {other:?}"),
    }

    // A named surface no entry, fallback or default answers is refused, for each kind.
    let mut gap = example();
    gap.surfaces.insert("glass".into(), 3);
    assert_eq!(
        issues(&gap, &[]),
        [
            ImpactTableIssue::MissingEntry {
                kind: "large".into(),
                surface: "glass".into()
            },
            ImpactTableIssue::MissingEntry {
                kind: "small".into(),
                surface: "glass".into()
            },
        ]
    );
    // A fallback covers it.
    gap.surface_fallbacks.insert("glass".into(), "hard".into());
    assert!(issues(&gap, &[SurfaceType(3)]).is_empty());
}

#[test]
fn the_cook_refuses_a_broken_table() {
    let mut bad = example();
    bad.version = 2;
    bad.surfaces.insert("hard2".into(), 1);
    bad.kinds.push("small".into());
    bad.entries.push(bad.entries[0].clone());
    bad.entries[1].kind = "huge".into();
    bad.entries[2].surface = "wood".into();
    bad.entries[3].cue.energy_curve = vec![(5.0, 1.0), (1.0, 2.0)];
    bad.kind_fallbacks.insert("small".into(), "large".into());
    let found = issues(&bad, &[]);
    for want in [
        ImpactTableIssue::UnsupportedVersion(2),
        ImpactTableIssue::DuplicateSurfaceId {
            id: 1,
            names: ["hard".into(), "hard2".into()],
        },
        ImpactTableIssue::DuplicateKind("small".into()),
        ImpactTableIssue::DuplicateEntry {
            kind: "small".into(),
            surface: "default".into(),
        },
        ImpactTableIssue::UnknownKind("huge".into()),
        ImpactTableIssue::UnknownSurface("wood".into()),
        ImpactTableIssue::BadEnergyCurve {
            kind: "large".into(),
            surface: "default".into(),
        },
        ImpactTableIssue::FallbackCycle("small".into()),
        ImpactTableIssue::FallbackCycle("large".into()),
    ] {
        assert!(found.contains(&want), "missing {want:?} in {found:?}");
    }
    assert!(matches!(
        ImpactTable::from_ron("(version: ", &[], &[]),
        Err(ImpactTableError::Parse(_))
    ));
}

#[test]
fn impact_table_covers_every_kind() {
    // Kinds gameplay sends must be named, with or without a default.
    let sent = [SMALL, LARGE, ImpactKind::from_name("huge")];
    let missing = [ImpactTableIssue::MissingKind(ImpactKind::from_name("huge"))];
    assert_eq!(ImpactTable::validate(&example(), &[], &sent), missing);
    let mut with_default = example();
    with_default.default = Some(Default::default());
    assert_eq!(ImpactTable::validate(&with_default, &[], &sent), missing);
    assert!(ImpactTable::validate(&example(), &[HARD], &sent[..2]).is_empty());
    assert!(matches!(
        ImpactTable::from_ron(EXAMPLE_IMPACT_TABLE, &[], &sent),
        Err(ImpactTableError::Invalid(_))
    ));
}

#[test]
fn lookups_keep_the_surface_and_relax_the_kind_first() {
    let table = ImpactTable::cook(&example(), &[], &[]).unwrap();
    // Exact entries.
    assert_eq!(table.lookup(SMALL, HARD, 0.0).vfx, Some("impact.sparks"));
    assert_eq!(table.lookup(SMALL, SOFT, 0.0).decals, None);
    // `large` on `hard`: the surface is kept and the kind relaxed, so (small, hard) wins over
    // (large, default).
    let hit = table.lookup(LARGE, HARD, 0.0);
    assert_eq!(hit.vfx, Some("impact.sparks"));
    assert_eq!(hit.sound, Some(SoundEventId::from_name("impact.hard")));
    // `large` on `soft` likewise takes (small, soft); on `default` its own entry.
    assert_eq!(
        table.lookup(LARGE, SOFT, 0.0).sound,
        Some(SoundEventId::from_name("impact.soft"))
    );
    let own = table.lookup(LARGE, DEFAULT, 0.0);
    assert_eq!(own.decals, Some("impact.scorch"));
    assert_eq!(own.sound, Some(SoundEventId::from_name("impact.large")));
    // The kind's own entry on the parent surface comes only after every kind on the surface:
    // with (small, hard) gone, (large, hard) falls to (large, default).
    let mut thin = example();
    thin.entries
        .retain(|e| !(e.kind == "small" && e.surface == "hard"));
    let table_thin = ImpactTable::cook(&thin, &[], &[]).unwrap();
    assert_eq!(
        table_thin.lookup(LARGE, HARD, 0.0).decals,
        Some("impact.scorch")
    );
    // The energy curve scales it; entries without one stay at 1.
    assert_eq!(table.lookup(LARGE, DEFAULT, 100.0).scale, 0.5);
    assert!((table.lookup(LARGE, DEFAULT, 1050.0).scale - 1.0).abs() < 1e-6);
    assert_eq!(table.lookup(LARGE, DEFAULT, 1e6).scale, 1.5);
    assert_eq!(table.lookup(SMALL, HARD, 1e6).scale, 1.0);
    // A kind or surface the table does not name gets the default, here nothing.
    let unknown = table.lookup(ImpactKind::from_name("other"), HARD, 0.0);
    assert_eq!((unknown.vfx, unknown.sound), (None, None));
    let mut with_default = example();
    with_default.default = Some(euc_vfx::ImpactCue {
        sound: Some("impact.fallback".into()),
        ..Default::default()
    });
    let table = ImpactTable::cook(&with_default, &[], &[]).unwrap();
    assert_eq!(
        table.lookup(SMALL, SurfaceType(99), 0.0).sound,
        Some(SoundEventId::from_name("impact.fallback"))
    );
    // A batch is one lookup per hit, in order.
    let hits: Vec<ImpactEvent> = [(SMALL, HARD), (LARGE, SOFT), (SMALL, SOFT)]
        .iter()
        .map(|&(k, s)| ImpactEvent::new(k, s, WorldPos::ORIGIN, Vec3::Y, VfxSeed(1)))
        .collect();
    let mut out = Vec::new();
    table.lookup_batch(&hits, &mut out);
    let effects: Vec<_> = out.iter().map(|r| r.vfx).collect();
    assert_eq!(
        effects,
        [
            Some("impact.sparks"),
            Some("impact.dust"),
            Some("impact.dust")
        ]
    );
}

#[test]
fn binding_names_every_unresolved_asset() {
    let table = ImpactTable::cook(&example(), &[], &[]).unwrap();
    assert_eq!(
        table.effect_names(),
        ["impact.dust", "impact.sparks"].map(String::from)
    );
    let err = Impacts::bind(
        table,
        |name| (name == "impact.dust").then_some(VfxSystemId(0)),
        |_| None,
    )
    .err()
    .expect("unbound names refused");
    let ImpactTableError::Invalid(found) = err else {
        panic!("{err:?}")
    };
    assert_eq!(
        found,
        [
            ImpactTableIssue::UnboundEffect("impact.sparks".into()),
            ImpactTableIssue::UnboundDecals("impact.mark".into()),
            ImpactTableIssue::UnboundDecals("impact.scorch".into()),
        ]
    );
}

fn effect() -> VfxSystem {
    VfxSystem::from_ron(
        "(version: 1, name: \"impact\", category: Impacts, bounds_m: 1.0, emitters: [(name: \
         \"e\", max_particles: 64, modules: [SpawnBurst(at_s: 0.0, count: 16), Lifetime(min_s: 0.5, max_s: \
         0.5)])])",
    )
    .expect("asset")
}

fn marks() -> DecalSet {
    DecalSet::one(DecalVariant::new(MaterialId(10), Vec3::new(0.1, 0.1, 0.05)))
}

/// One frame's schedule runs, in order.
const FRAME: [ScheduleLabel; 5] = [
    ScheduleLabel::PreTick,
    ScheduleLabel::Tick,
    ScheduleLabel::PostTick,
    ScheduleLabel::Extract,
    ScheduleLabel::Frame,
];

#[derive(Clone, Copy)]
struct Fired;
impl euc_ecs::Component for Fired {}

#[test]
fn impact_spawns_in_the_hit_frame() {
    let Some((_, _, feature)) = common::renderer() else {
        return;
    };
    let vfx = feature.vfx();
    let system = vfx.load(&effect()).unwrap();
    let table = ImpactTable::cook(&example(), &[DEFAULT, HARD, SOFT], &[SMALL, LARGE]).unwrap();
    let impacts = Impacts::bind(table, |_| Some(system), |_| Some(marks())).unwrap();
    let handle = ImpactHandle::new(impacts, Some(DecalPool::new(Decals::new(), 64)));
    let mut world = World::new(WorldDesc::default());
    ImpactPlugin {
        vfx: vfx.clone(),
        impacts: handle.clone(),
    }
    .install(&mut world);
    let hit_at = WorldPos(DVec3::new(2.0, 0.5, -1.0));
    // Gameplay hits once, in Tick, on a wall facing +X.
    let target = world.spawn();
    world.add_scheduled_system(
        ScheduleLabel::Tick,
        SystemDesc {
            name: "test.hit",
            reads: &[],
            writes: &[],
        },
        move |world| {
            if world.get::<Fired>(target).is_none() {
                let mut hit = ImpactEvent::new(SMALL, HARD, hit_at, Vec3::X, VfxSeed(9));
                hit.energy_j = 400.0;
                world.send_event(hit);
                world.insert(target, Fired).unwrap();
            }
        },
    );
    // The audio bridge's side: collect the cues in every run, as events last one run.
    let heard = Arc::new(Mutex::new(Vec::<ImpactSound>::new()));
    for label in FRAME {
        let sink = heard.clone();
        world.add_scheduled_system(
            label,
            SystemDesc {
                name: "test.audio",
                reads: &[],
                writes: &[],
            },
            move |world| {
                sink.lock()
                    .unwrap()
                    .extend(world.read_events::<ImpactSound>());
            },
        );
    }
    for label in FRAME {
        world.run_label(label);
    }
    // Fired once, within the frame of the hit.
    assert_eq!(handle.stats().fired, 1);
    assert_eq!(handle.stats().effects, 1);
    assert_eq!(vfx.stats().running, 1);
    let heard = heard.lock().unwrap().clone();
    assert_eq!(heard.len(), 1);
    assert_eq!(heard[0].sound, SoundEventId::from_name("impact.hard"));
    assert_eq!(heard[0].position, hit_at);
    assert_eq!(handle.with_decals(|pool| pool.unwrap().len()), 1);
    // The frame's first step spawns the burst at the hit, with +Z out of the wall.
    let jobs = vfx.with_world(|w| w.plan_step());
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].fresh && jobs[0].spawn > 0, "{:?}", jobs[0]);
    assert!(jobs[0].position.distance(hit_at) < 1e-9);
    let z = jobs[0].rotation.rotate(Vec3::new(0.0, 0.0, 1.0));
    assert!((z - Vec3::X).length() < 1e-5, "{z:?}");
    assert_ne!(jobs[0].rotation, Quat::IDENTITY);
    // The next frame fires nothing new.
    for label in FRAME {
        world.run_label(label);
    }
    assert_eq!(handle.stats().fired, 1);
}

#[test]
fn a_failed_part_does_not_stop_the_burst() {
    let Some((_, _, feature)) = common::renderer() else {
        return;
    };
    let vfx = feature.vfx();
    let system = vfx.load(&effect()).unwrap();
    let table = ImpactTable::cook(&example(), &[], &[]).unwrap();
    let mut impacts = Impacts::bind(table, |_| Some(system), |_| Some(marks())).unwrap();
    let mut pool = DecalPool::new(Decals::new(), 64);
    // A zero normal: no decal, the effect still spawns facing +Z and the cue still returns.
    let hit = ImpactEvent::new(SMALL, DEFAULT, WorldPos::ORIGIN, Vec3::ZERO, VfxSeed(3));
    let outcome = impacts.fire(&hit, &vfx, Some(&mut pool));
    assert!(outcome.spawned_vfx && !outcome.placed_decal);
    assert_eq!(
        outcome.sound,
        Some(SoundEventId::from_name("impact.default"))
    );
    assert_eq!(impacts.stats().failed, 1);
    // The large kind's energy scales its mark.
    let mut big = ImpactEvent::new(LARGE, DEFAULT, WorldPos::ORIGIN, Vec3::Y, VfxSeed(4));
    big.energy_j = 2000.0;
    let outcome = impacts.fire(&big, &vfx, Some(&mut pool));
    assert!(outcome.placed_decal);
    assert_eq!(outcome.scale, 1.5);
    assert_eq!(pool.len(), 1);
}

#[test]
fn a_zero_scale_leaves_no_mark_and_fails_nothing() {
    let Some((_, _, feature)) = common::renderer() else {
        return;
    };
    let vfx = feature.vfx();
    let system = vfx.load(&effect()).unwrap();
    // Below 100 J the curve is 0: no mark at that energy.
    let mut source = example();
    for entry in &mut source.entries {
        entry.cue.energy_curve = vec![(100.0, 0.0), (1000.0, 1.0)];
    }
    let table = ImpactTable::cook(&source, &[], &[]).unwrap();
    let mut impacts = Impacts::bind(table, |_| Some(system), |_| Some(marks())).unwrap();
    let mut pool = DecalPool::new(Decals::new(), 64);
    let mut hit = ImpactEvent::new(SMALL, HARD, WorldPos::ORIGIN, Vec3::Y, VfxSeed(5));
    hit.energy_j = 50.0;
    let outcome = impacts.fire(&hit, &vfx, Some(&mut pool));
    assert_eq!(outcome.scale, 0.0);
    assert!(!outcome.placed_decal);
    assert_eq!(impacts.stats().failed, 0);
    assert_eq!(pool.len(), 0);
    hit.energy_j = 1000.0;
    assert!(impacts.fire(&hit, &vfx, Some(&mut pool)).placed_decal);
}

#[test]
fn a_table_over_the_index_limit_is_refused() {
    use euc_vfx::{ImpactCue, ImpactEntrySource, MAX_IMPACT_TABLE_ENTRIES};
    let table = |cues: usize| ImpactTableSource {
        version: example().version,
        name: "big".into(),
        surfaces: (0..cues).map(|i| (format!("s{i}"), i as u16)).collect(),
        kinds: vec!["k".into()],
        entries: (0..cues)
            .map(|i| ImpactEntrySource {
                kind: "k".into(),
                surface: format!("s{i}"),
                cue: ImpactCue::default(),
            })
            .collect(),
        ..ImpactTableSource::default()
    };
    assert!(ImpactTable::cook(&table(MAX_IMPACT_TABLE_ENTRIES), &[], &[]).is_ok());
    assert_eq!(
        issues(&table(MAX_IMPACT_TABLE_ENTRIES + 1), &[]),
        [ImpactTableIssue::TooLarge {
            what: "cues".into(),
            count: MAX_IMPACT_TABLE_ENTRIES + 1
        }]
    );
}
