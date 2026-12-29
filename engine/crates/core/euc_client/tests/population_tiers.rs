//! Population tiers on characters and crowd bodies (CHAR-29): `client.population_tiers` writes
//! each population member's `CharacterTier` from its `PopulationMember.tier`, leaves a game's
//! `Player` alone, follows population's retiers, and adds no ambiguity to `Extract`. The GPU
//! test returns early with no adapter. Generated data only.

use euc_char_render::{
    AnimTexture, CharacterFeature, CharacterId, CharacterLod, CharacterTier, CrowdCharacter,
    CrowdFrame, CrowdId, CrowdMeshId, SkinProfile, SkinnedCharacter,
};
use euc_client::{
    character_tier, install_character_poses, install_crowd_frames, install_population_tiers,
    write_population_tiers, PopulationTierScratch, POPULATION_TIERS,
};
use euc_ecs::{Entity, ExecutorMode, ScheduleLabel, World, WorldDesc};
use euc_math::{DVec3, Rng, Vec3, WorldPos};
use euc_physics::WorldTransform;
use euc_population::{
    install_population, population_tick, ActivityRef, AgentId, AgentKind, ArchetypeId, Errand,
    LiveMembers, MemberHooks, NoRouter, PopTier, PopulationConfig, PopulationDriver,
    PopulationMember, PopulationSources, TierSource, VirtualAgent, VirtualAgentStore,
    VirtualPlanner,
};
use euc_renderer::{FrameInput, MaterialId, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;
use euc_world::GridDesc;

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn member(tier: PopTier) -> PopulationMember {
    PopulationMember {
        id: AgentId(1),
        kind: AgentKind::Pedestrian,
        tier,
        archetype: ArchetypeId(0),
        notable: false,
        appearance_seed: 7,
        activity: ActivityRef(0),
        last_seen_tick: 0,
    }
}

fn character() -> SkinnedCharacter {
    SkinnedCharacter::new(euc_char_render::CharacterMeshId(0), MaterialId(0))
}

fn crowd() -> CrowdCharacter {
    CrowdCharacter::new(CrowdMeshId(0), MaterialId(0))
}

#[test]
fn tiers_follow_population_members() {
    let mut world = World::new(WorldDesc::default());
    let mut scratch = PopulationTierScratch::default();
    let tiers = [
        PopTier::Active,
        PopTier::Reduced,
        PopTier::Minimal,
        PopTier::Virtual,
    ];
    let mut members = Vec::new();
    for (k, tier) in tiers.iter().enumerate() {
        let e = world.spawn();
        world.insert(e, member(*tier)).unwrap();
        if k % 2 == 0 {
            world.insert(e, character()).unwrap();
        } else {
            world.insert(e, crowd()).unwrap();
        }
        members.push((e, *tier));
    }
    // A vehicle: a member with neither component.
    let vehicle = world.spawn();
    world.insert(vehicle, member(PopTier::Active)).unwrap();
    // A game's own character with a tier and no member.
    let own = world.spawn();
    world.insert(own, character()).unwrap();
    world.insert(own, CharacterTier::Reduced).unwrap();
    // The player's pawn, taken over from population.
    let pawn = world.spawn();
    world.insert(pawn, member(PopTier::Minimal)).unwrap();
    world.insert(pawn, character()).unwrap();
    world.insert(pawn, CharacterTier::Player).unwrap();

    assert_eq!(write_population_tiers(&mut world, &mut scratch), 4);
    for (e, tier) in &members {
        assert_eq!(world.get::<CharacterTier>(*e), Some(&character_tier(*tier)));
    }
    assert_eq!(character_tier(PopTier::Virtual), CharacterTier::Minimal);
    assert_eq!(
        world.get::<CharacterTier>(members[3].0),
        Some(&CharacterTier::Minimal)
    );
    assert!(world.get::<CharacterTier>(vehicle).is_none());
    assert_eq!(
        world.get::<CharacterTier>(own),
        Some(&CharacterTier::Reduced)
    );
    assert_eq!(
        world.get::<CharacterTier>(pawn),
        Some(&CharacterTier::Player)
    );
    // Nothing changed: nothing written.
    assert_eq!(write_population_tiers(&mut world, &mut scratch), 0);

    // The pawn handed back: its member's tier on the next run.
    world.remove::<CharacterTier>(pawn).unwrap();
    assert_eq!(write_population_tiers(&mut world, &mut scratch), 1);
    assert_eq!(
        world.get::<CharacterTier>(pawn),
        Some(&CharacterTier::Minimal)
    );
    // A retier is written on the next run.
    world
        .get_mut::<PopulationMember>(members[0].0)
        .unwrap()
        .tier = PopTier::Minimal;
    assert_eq!(write_population_tiers(&mut world, &mut scratch), 1);
    assert_eq!(
        world.get::<CharacterTier>(members[0].0),
        Some(&CharacterTier::Minimal)
    );
    assert_eq!(write_population_tiers(&mut world, &mut scratch), 0);
}

/// Stays where it is for a long time.
struct Stay;

impl VirtualPlanner for Stay {
    fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
        Errand {
            activity: agent.activity,
            destination: agent.pos,
            dwell_s: 100_000.0,
        }
    }
}

/// The game's hooks: every member is a crowd pedestrian.
struct Pedestrians;

impl MemberHooks for Pedestrians {
    fn spawned(&self, world: &mut World, entity: Entity, _: &PopulationMember, _: WorldPos) {
        let _ = world.insert(entity, crowd());
    }
}

fn population_world() -> World {
    let mut world = World::new(WorldDesc::default());
    install_population(
        &mut world,
        GridDesc::default(),
        PopulationConfig::default(),
        PopulationDriver::new(Stay, Pedestrians),
    )
    .unwrap();
    install_population_tiers(&mut world);
    world
}

fn set_source(world: &mut World, pos: WorldPos) {
    world.resource_mut::<PopulationSources>().unwrap().0 = vec![TierSource {
        pos,
        view: None,
        velocity_mps: Vec3::ZERO,
    }];
}

fn live(world: &World) -> Option<Entity> {
    world.resource::<LiveMembers>().unwrap().entity(AgentId(1))
}

#[test]
fn population_tick_retiers_reach_the_character_tier() {
    let mut world = population_world();
    world
        .resource_mut::<VirtualAgentStore>()
        .unwrap()
        .insert(VirtualAgent::new(
            AgentId(1),
            AgentKind::Pedestrian,
            ArchetypeId(2),
            77,
            at(0.0, 0.0),
            ActivityRef(3),
            u64::MAX,
        ))
        .unwrap();
    // 300 m: Minimal.
    set_source(&mut world, at(300.0, 0.0));
    population_tick(&mut world, 0, &mut NoRouter, None);
    world.run_label(ScheduleLabel::Extract);
    let e = live(&world).expect("promoted");
    assert_eq!(world.get::<CharacterTier>(e), Some(&CharacterTier::Minimal));
    // Within the Active distance: after the 2 s dwell, Active on the frame after the retier.
    set_source(&mut world, at(30.0, 0.0));
    let mut retiered_at = None;
    for t in 1..=240 {
        population_tick(&mut world, t, &mut NoRouter, None);
        world.run_label(ScheduleLabel::Extract);
        if world.get::<PopulationMember>(e).unwrap().tier == PopTier::Active {
            retiered_at = Some(t);
            break;
        }
        assert_eq!(world.get::<CharacterTier>(e), Some(&CharacterTier::Minimal));
    }
    assert!(retiered_at.is_some(), "population retiers it");
    assert_eq!(world.get::<CharacterTier>(e), Some(&CharacterTier::Active));
    // The source leaves; the member is demoted, and `Extract` still runs.
    set_source(&mut world, at(-5000.0, 0.0));
    for t in 241..400 {
        population_tick(&mut world, t, &mut NoRouter, None);
        world.run_label(ScheduleLabel::Extract);
    }
    assert!(!world.is_alive(e));
}

#[test]
fn installs_once_and_adds_no_ambiguity() {
    let mut world = World::new(WorldDesc::default());
    install_population_tiers(&mut world);
    install_population_tiers(&mut world);
    assert_eq!(
        world
            .system_names()
            .filter(|n| *n == POPULATION_TIERS)
            .count(),
        1
    );
    let mut world = World::new(WorldDesc::default());
    world.set_executor(ExecutorMode::Deterministic);
    euc_animation::AnimationPlugin {
        config: euc_animation::AnimConfig {
            deterministic: true,
            ..euc_animation::AnimConfig::default()
        },
    }
    .install(&mut world);
    install_character_poses(&mut world);
    install_crowd_frames(&mut world);
    install_population_tiers(&mut world);
    let e = world.spawn();
    world.insert(e, member(PopTier::Reduced)).unwrap();
    world.insert(e, crowd()).unwrap();
    world.run_label(ScheduleLabel::Extract);
    assert_eq!(world.get::<CharacterTier>(e), Some(&CharacterTier::Reduced));
    let report = world.schedule_report(ScheduleLabel::Extract);
    assert!(report.ambiguities.is_empty(), "{:?}", report.ambiguities);
    assert!(
        !report
            .unresolved
            .iter()
            .any(|(n, _)| *n == POPULATION_TIERS),
        "{:?}",
        report.unresolved
    );
}

#[test]
fn a_member_s_tier_reaches_the_character_feature() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    let crowds = feature.crowds();
    r.add_feature(Box::new(feature)).expect("feature");
    let material = r
        .scene_mut()
        .add_material(SkinProfile::with_albedo([0.5, 0.5, 0.5]).standard_material());
    let mut cube = MeshData::cube(0.5);
    cube.joints = vec![[0; 4]; cube.positions.len()];
    cube.weights = vec![[1.0, 0.0, 0.0, 0.0]; cube.positions.len()];
    let mesh = characters.add_mesh(&device, r.scene_mut(), &cube).unwrap();
    let mut atlas = AnimTexture::new(1, 30.0).unwrap();
    let still = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    atlas.add_clip(5, 2.0 / 30.0, 2, &[still, still]).unwrap();
    let atlas = crowds.add_atlas(&device, atlas).unwrap();
    let crowd_mesh = crowds
        .add_mesh(&device, r.scene_mut(), &cube, atlas)
        .unwrap();

    let mut world = World::new(WorldDesc::default());
    install_population_tiers(&mut world);
    let e = world.spawn();
    world.insert(e, member(PopTier::Minimal)).unwrap();
    world
        .insert(e, SkinnedCharacter::new(mesh, material))
        .unwrap();
    world
        .insert(e, WorldTransform::at(WorldPos(DVec3::new(0.0, 0.0, -4.0))))
        .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 32, 32)
        .looking_at(WorldPos(DVec3::new(0.0, 0.0, -10.0)));
    let frame = |r: &mut Renderer, world: &mut World| {
        world.run_label(ScheduleLabel::Extract);
        r.extract(world);
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .expect("frame");
    };
    frame(&mut r, &mut world);
    assert_eq!(
        characters.tier(CharacterId(0)),
        Some(CharacterTier::Minimal)
    );
    assert_eq!(characters.lod(CharacterId(0)), Some(CharacterLod::Impostor));
    // As a crowd body, the member's tier too.
    world
        .insert(e, CrowdCharacter::new(crowd_mesh, material))
        .unwrap();
    world
        .insert(
            e,
            CrowdFrame {
                clip_key: 5,
                phase: 0.0,
                facing: 0.0,
            },
        )
        .unwrap();
    frame(&mut r, &mut world);
    assert_eq!(crowds.tier(CrowdId(0)), Some(CharacterTier::Minimal));
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}
