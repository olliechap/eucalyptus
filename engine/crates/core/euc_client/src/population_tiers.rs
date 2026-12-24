//! Population tiers on characters and crowd bodies (CHAR-29). Population (`euc_population`,
//! shared) gives each live member a [`PopTier`]; character rendering (`euc_char_render`, client)
//! picks a character's or crowd body's row of the LOD table from its [`CharacterTier`]
//! component. The two may not depend on each other, so this client crate joins them, as
//! `crowd_frames` and `character_poses` do for animation:
//!
//! - [`POPULATION_TIERS`] runs in `Extract` and writes the `CharacterTier` of every entity with a
//!   [`PopulationMember`] and a [`SkinnedCharacter`] or [`CrowdCharacter`]
//!   ([`character_tier`]), so a Minimal pedestrian's crowd body is an impostor at any distance
//!   and a Reduced one never takes LOD0.
//! - An entity the game marked [`CharacterTier::Player`] keeps it: the pawn is the game's.
//! - It never removes a `CharacterTier`: population despawns a demoted member, and a game that
//!   takes an entity out of population sets its tier itself.
//!
//! Animation is not touched. A Minimal pedestrian stays a crowd body near the camera only if the
//! game pins it (`AnimLodPin(AnimLod::PhaseOnly)` in its `MemberHooks`), as animation's spec
//! says; otherwise, while animation runs its graph, it draws its own mesh.

use euc_char_render::{CharacterTier, CrowdCharacter, SkinnedCharacter};
use euc_ecs::{Entity, IntoSystem, QueryState, ScheduleLabel, World};
use euc_population::{PopTier, PopulationMember};

/// The `Extract` system that writes population members' [`CharacterTier`]s.
pub const POPULATION_TIERS: &str = "client.population_tiers";

/// The LOD table row of a population tier. A live entity should never be `Virtual`; if one is,
/// it draws as the cheapest live tier.
pub fn character_tier(tier: PopTier) -> CharacterTier {
    match tier {
        PopTier::Active => CharacterTier::Active,
        PopTier::Reduced => CharacterTier::Reduced,
        PopTier::Minimal | PopTier::Virtual => CharacterTier::Minimal,
    }
}

/// What [`write_population_tiers`] reuses from frame to frame.
#[derive(Debug, Default)]
pub struct PopulationTierScratch {
    entities: Vec<(Entity, PopTier)>,
}

/// Writes the [`CharacterTier`] of every entity with a [`PopulationMember`] and a
/// [`SkinnedCharacter`] or [`CrowdCharacter`], in entity order, as [`character_tier`] of its
/// member's tier: inserted when missing, written only when it differs, and left alone when it is
/// `Player`. Returns how many it wrote, so a steady frame returns 0.
pub fn write_population_tiers(world: &mut World, scratch: &mut PopulationTierScratch) -> u32 {
    scratch.entities.clear();
    scratch.entities.extend(
        QueryState::<(Entity, &PopulationMember)>::new(world)
            .iter(world)
            .map(|(e, m)| (e, m.tier)),
    );
    // Vehicles and other members that draw as neither are skipped.
    scratch.entities.retain(|(e, _)| {
        world.get::<SkinnedCharacter>(*e).is_some() || world.get::<CrowdCharacter>(*e).is_some()
    });
    scratch.entities.sort_by_key(|(e, _)| e.to_bits());
    let mut written = 0;
    for &(entity, tier) in &scratch.entities {
        let wanted = character_tier(tier);
        match world.get_mut::<CharacterTier>(entity) {
            Some(t) if *t == CharacterTier::Player || *t == wanted => {}
            Some(t) => {
                *t = wanted;
                written += 1;
            }
            None => {
                if world.insert(entity, wanted).is_ok() {
                    written += 1;
                }
            }
        }
    }
    written
}

/// Adds [`POPULATION_TIERS`] to `Extract`, once per world. Install it beside
/// `euc_population::install_population` and the other client bridges
/// (`install_character_poses`, `install_crowd_frames`). It is exclusive and needs no order: it
/// reads only what population wrote on the tick, and writes only `CharacterTier`, which only the
/// character feature's extract reads, after the schedule.
pub fn install_population_tiers(world: &mut World) {
    if world.system_names().any(|n| n == POPULATION_TIERS) {
        return;
    }
    let mut scratch = PopulationTierScratch::default();
    let system = (move |world: &mut World| {
        write_population_tiers(world, &mut scratch);
    })
    .into_system()
    .named(POPULATION_TIERS);
    // An exclusive system cannot conflict with itself.
    let _ = world.add_fn_system_to(ScheduleLabel::Extract, system);
}
