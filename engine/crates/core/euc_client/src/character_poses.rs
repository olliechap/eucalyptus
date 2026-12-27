//! Animated poses in the character draw (CHAR-18). Animation (`euc_animation`, shared) and
//! character rendering (`euc_char_render`, client) may not depend on each other, so the game
//! client joins them: [`CHARACTER_POSES`] runs in `Extract` after `anim.palette` and writes each
//! animated [`SkinnedCharacter`]'s [`CharacterPose`] from the pose animation draws this frame.
//!
//! **The space change, made here only.** `CharacterPose` rows are in model space: the space of
//! the character's instance, which the character feature places at the entity's drawn transform
//! (`euc_physics::drawn_transform`) with the `SkinnedCharacter`'s scale. Animation's
//! `SkinningPalette` is the same pose placed at `drawn_placement_of` (that drawn transform
//! turned by `ModelFacing`) with translations relative to `PaletteCamera`. So the rows are the
//! drawn pose's palette at `model_placement_of` (the origin turned by `ModelFacing`) relative to
//! the origin, and `instance × rows` is `PaletteCamera + SkinningPalette::current` up to
//! rounding (and scaled about the entity's origin when its scale is not 1).
//!
//! The rows are composed from the drawn pose (`euc_animation::drawn_pose`, between the last two
//! tick poses at the frame's `TickAlpha`, ANIM-16) rather than converted back from the palette:
//! a palette made with no `PaletteCamera` holds world coordinates in `f32`, and taking the root
//! back out of them would lose precision far from the origin and never give the tick's pose bit
//! for bit at alpha 1. A snap needs nothing here: `drawn_pose` then draws the current pose, and
//! the character feature teleports the instance after posing it, so the joints have no motion
//! on that frame (REND-28).

use std::sync::Arc;

use euc_animation::{
    drawn_pose, model_placement_of, AnimGraphInstance, MotionMatcher, Pose, Skeleton,
    SkinningPalette, PALETTE,
};
use euc_char_render::{CharacterPose, SkinnedCharacter};
use euc_ecs::{Entity, IntoSystem, QueryState, ScheduleLabel, With, World};
use euc_math::WorldPos;

/// The `Extract` system that writes animated characters' [`CharacterPose`]s, after
/// `anim.palette`.
pub const CHARACTER_POSES: &str = "client.character_poses";

/// The skeleton an entity's pose is on, as `anim.palette` finds it: its graph's, or its motion
/// database's when a matcher poses it with no graph.
pub(crate) fn skeleton_of(world: &World, entity: Entity) -> Option<Arc<Skeleton>> {
    let graph = world.get::<AnimGraphInstance>(entity);
    graph.map(|i| Arc::clone(&i.graph().skeleton)).or_else(|| {
        let matcher = world.get::<MotionMatcher>(entity)?;
        Some(Arc::clone(matcher.database().skeleton()))
    })
}

/// A palette's rows as character rendering takes them.
pub(crate) fn flat_rows(palette: &SkinningPalette) -> impl Iterator<Item = [f32; 12]> + '_ {
    palette.current.iter().map(|m| {
        let [a, b, c] = m.rows;
        [
            a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3],
        ]
    })
}

/// What [`write_character_poses`] reuses from frame to frame, so it allocates only when a
/// skeleton grows.
#[derive(Debug, Default)]
pub struct CharacterPoseScratch {
    entities: Vec<Entity>,
    pose: Pose,
    palette: SkinningPalette,
}

/// Writes the [`CharacterPose`] of every entity with a [`SkinnedCharacter`], a [`Pose`], a
/// graph or a motion matcher, and a [`SkinningPalette`] (animation draws it: ANIM-16 keeps its
/// previous pose) from the pose drawn this frame, in model space (module docs). Other
/// characters, and a `CharacterPose` a game writes for them, are left alone. Returns how many
/// it wrote.
pub fn write_character_poses(world: &mut World, scratch: &mut CharacterPoseScratch) -> u32 {
    scratch.entities.clear();
    scratch.entities.extend(
        QueryState::<Entity, (With<SkinnedCharacter>, With<Pose>, With<SkinningPalette>)>::new(
            world,
        )
        .iter(world),
    );
    scratch.entities.sort_by_key(|e| e.to_bits());
    let mut written = 0;
    for &entity in &scratch.entities {
        let Some(skeleton) = skeleton_of(world, entity) else {
            continue;
        };
        if !drawn_pose(world, entity, &mut scratch.pose) {
            continue;
        }
        let placement = model_placement_of(world, entity);
        scratch
            .pose
            .write_palette(&skeleton, placement, WorldPos::ORIGIN, &mut scratch.palette);
        let rows = flat_rows(&scratch.palette);
        match world.get_mut::<CharacterPose>(entity) {
            Some(pose) => {
                pose.rows.clear();
                pose.rows.extend(rows);
            }
            None => {
                let pose = CharacterPose {
                    rows: rows.collect(),
                };
                if world.insert(entity, pose).is_err() {
                    continue;
                }
            }
        }
        written += 1;
    }
    written
}

/// Adds [`CHARACTER_POSES`] to `Extract`, after `anim.palette` and before the renderer's
/// extract reads the world, once per world. Install it with `euc_animation::AnimationPlugin`.
pub fn install_character_poses(world: &mut World) {
    if world.system_names().any(|n| n == CHARACTER_POSES) {
        return;
    }
    let mut scratch = CharacterPoseScratch::default();
    let system = (move |world: &mut World| {
        write_character_poses(world, &mut scratch);
    })
    .into_system()
    .named(CHARACTER_POSES)
    .after(PALETTE);
    // An exclusive system cannot conflict with itself.
    let _ = world.add_fn_system_to(ScheduleLabel::Extract, system);
}
