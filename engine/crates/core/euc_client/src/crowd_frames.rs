//! Crowd bodies from animation's phases (CHAR-07). Animation (`euc_animation`, shared) runs a
//! demoted pedestrian as a [`PhaseOnly`]: one looping clip and a phase. Character rendering
//! (`euc_char_render`, client) draws a crowd body from a baked animation texture by clip key and
//! phase. The two may not depend on each other (CHAR-D5), so this client crate joins them, as
//! `character_poses` does for animated characters (CHAR-18):
//!
//! - [`bake_crowd_atlas`] bakes a skeleton's clips into an [`AnimTexture`] through animation's
//!   own sampler ([`PhaseOnly::sample_pose`] and `Pose::write_palette`), so the rows a crowd
//!   body draws are the poses the CPU reference gives at each frame.
//! - [`CROWD_FRAMES`] runs in `Extract` after `anim.palette` and keeps a [`CrowdFrame`] on every
//!   [`CrowdCharacter`] entity exactly while it has a `PhaseOnly`. The character feature draws
//!   an entity with a `CrowdFrame` as a crowd body and skips it as a character, so a pedestrian
//!   with both components is drawn by one path on every frame: the GPU skinning path while
//!   animation runs its graph, the crowd path while it runs a phase. Beside it the same system
//!   keeps a [`CrowdClipFade`] exactly while the `PhaseOnly` crossfades out of a clip (ANIM-27),
//!   so the crowd path draws both clips' rows mixed by the fade's weight.
//!
//! **Facing lives on the instance.** The atlas is baked in skeleton space with no facing, and
//! `CrowdFrame::facing` carries `ModelFacing`, which the character feature applies to the
//! member's instance, so one atlas serves entities facing any way.

use std::sync::Arc;

use euc_animation::{
    crowd_clip_key, AnimClip, AnimError, ModelFacing, PhaseOnly, Placement, Pose, Skeleton,
    SkinningPalette, PALETTE,
};
use euc_char_render::{AnimTexture, AnimTextureError, CrowdCharacter, CrowdClipFade, CrowdFrame};
use euc_ecs::{Entity, IntoSystem, QueryState, ScheduleLabel, With, World};
use euc_math::{Quat, WorldPos};
use euc_physics::TickAlpha;

/// The `Extract` system that writes crowd bodies' [`CrowdFrame`]s, after `anim.palette`.
pub const CROWD_FRAMES: &str = "client.crowd_frames";

/// Why [`bake_crowd_atlas`] refused.
#[derive(Debug, thiserror::Error)]
pub enum CrowdBakeError {
    /// A clip for another skeleton, or a clip animation could not sample.
    #[error("crowd bake: {0}")]
    Anim(#[from] AnimError),
    /// A rate, clip or size the animation texture refuses.
    #[error("crowd bake: {0}")]
    Texture(#[from] AnimTextureError),
}

/// Bakes `clips` of `skeleton` into an animation texture at `hz` frames a second
/// ([`euc_char_render::CROWD_BAKE_HZ`] is the spec's rate), in the order given.
///
/// A clip of `duration_s` seconds gets `max(1, round(duration_s × hz))` frames; frame `f` is the
/// clip at phase `f / frames`, sampled with [`PhaseOnly::sample_pose`] (the root held) and
/// written with `Pose::write_palette` at the origin with no facing and no camera: skeleton
/// space, times the inverse binds. Each clip's key is `crowd_clip_key(name, skeleton)`, which
/// equals [`PhaseOnly::clip_key`]. The same clips in the same order give the same bytes.
///
/// Refuses, and never panics on, a clip for another skeleton, a rate outside 1 to 120, and an
/// atlas past the texture's limits.
pub fn bake_crowd_atlas(
    skeleton: &Skeleton,
    clips: &[Arc<AnimClip>],
    hz: f32,
) -> Result<AnimTexture, CrowdBakeError> {
    let joints = u16::try_from(skeleton.len()).map_err(|_| {
        AnimTextureError::TooLarge(format!("{} joints do not fit a row", skeleton.len()))
    })?;
    let mut atlas = AnimTexture::new(joints, hz)?;
    let mut pose = Pose::default();
    let mut palette = SkinningPalette::default();
    let mut rows: Vec<[f32; 12]> = Vec::new();
    for clip in clips {
        if clip.skeleton != skeleton.hash {
            return Err(AnimError::SkeletonMismatch {
                clip: clip.skeleton,
                pose: skeleton.hash,
            }
            .into());
        }
        let wanted = (clip.duration_s * hz).round();
        if !(wanted.is_finite() && wanted <= f32::from(u16::MAX)) {
            return Err(AnimTextureError::TooLarge(format!(
                "clip {:?} of {} s at {hz} Hz is more than {} frames",
                clip.name,
                clip.duration_s,
                u16::MAX
            ))
            .into());
        }
        let frames = (wanted as u16).max(1);
        rows.clear();
        for f in 0..frames {
            let phase = f32::from(f) / f32::from(frames);
            PhaseOnly::new(Arc::clone(clip), phase, 1.0).sample_pose(skeleton, &mut pose)?;
            pose.write_palette(
                skeleton,
                Placement::new(WorldPos::ORIGIN, Quat::IDENTITY),
                WorldPos::ORIGIN,
                &mut palette,
            );
            if palette.current.len() != skeleton.len() {
                return Err(AnimError::Clip(format!(
                    "clip {:?} posed {} of {} joints",
                    clip.name,
                    palette.current.len(),
                    skeleton.len()
                ))
                .into());
            }
            rows.extend(palette.current.iter().map(|m| {
                let [a, b, c] = m.rows;
                [
                    a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3],
                ]
            }));
        }
        let key = crowd_clip_key(&clip.name, clip.skeleton);
        atlas.add_clip(key, clip.duration_s, frames, &rows)?;
    }
    Ok(atlas)
}

/// The frame's alpha between the last tick (0) and this one (1): 1 when there is no
/// [`TickAlpha`], or it is NaN or at least 1; 0 below 0. The same rule as animation's
/// `blend_alpha` (ANIM-16), which is private to it.
fn crowd_alpha(world: &World) -> f32 {
    match world.resource::<TickAlpha>() {
        Some(TickAlpha(a)) if *a < 1.0 => a.max(0.0),
        _ => 1.0,
    }
}

/// What [`write_crowd_frames`] reuses from frame to frame.
#[derive(Debug, Default)]
pub struct CrowdFrameScratch {
    entities: Vec<Entity>,
}

/// Writes the [`CrowdFrame`] of every entity with a [`CrowdCharacter`] and a [`PhaseOnly`]: the
/// clip's key, [`PhaseOnly::drawn_phase`] at the frame's alpha, and the entity's `ModelFacing`
/// (0 without one). Removes the `CrowdFrame` of every other `CrowdCharacter` entity, so the
/// character feature draws it as a crowd body exactly while animation runs it as a phase.
/// Beside each `CrowdFrame` it writes a [`CrowdClipFade`] from [`PhaseOnly::drawn_fade`] at the
/// same alpha while the `PhaseOnly` fades out of a clip, and removes it otherwise. Returns how
/// many `CrowdFrame`s it wrote.
pub fn write_crowd_frames(world: &mut World, scratch: &mut CrowdFrameScratch) -> u32 {
    scratch.entities.clear();
    scratch
        .entities
        .extend(QueryState::<Entity, With<CrowdCharacter>>::new(world).iter(world));
    scratch.entities.sort_by_key(|e| e.to_bits());
    let alpha = crowd_alpha(world);
    let mut written = 0;
    for &entity in &scratch.entities {
        let frame = world.get::<PhaseOnly>(entity).map(|p| {
            let frame = CrowdFrame {
                clip_key: p.clip_key(),
                phase: p.drawn_phase(alpha),
                facing: world.get::<ModelFacing>(entity).map_or(0.0, |f| f.0),
            };
            let fade = p.drawn_fade(alpha).map(|f| CrowdClipFade {
                clip_key: f.clip_key,
                phase: f.phase,
                weight: f.weight,
            });
            (frame, fade)
        });
        match frame {
            Some((frame, fade)) => {
                if let Some(old) = world.get_mut::<CrowdFrame>(entity) {
                    *old = frame;
                } else if world.insert(entity, frame).is_err() {
                    continue;
                }
                written += 1;
                match fade {
                    Some(fade) => {
                        if let Some(old) = world.get_mut::<CrowdClipFade>(entity) {
                            *old = fade;
                        } else {
                            let _ = world.insert(entity, fade);
                        }
                    }
                    None => remove_fade(world, entity),
                }
            }
            None => {
                if world.get::<CrowdFrame>(entity).is_some() {
                    let _ = world.remove::<CrowdFrame>(entity);
                }
                remove_fade(world, entity);
            }
        }
    }
    written
}

/// Removes `entity`'s [`CrowdClipFade`] if it has one.
fn remove_fade(world: &mut World, entity: Entity) {
    if world.get::<CrowdClipFade>(entity).is_some() {
        let _ = world.remove::<CrowdClipFade>(entity);
    }
}

/// Adds [`CROWD_FRAMES`] to `Extract`, after `anim.palette` and before the renderer's extract
/// reads the world, once per world. Install it with `euc_animation::AnimationPlugin`, beside
/// `install_character_poses`.
pub fn install_crowd_frames(world: &mut World) {
    if world.system_names().any(|n| n == CROWD_FRAMES) {
        return;
    }
    let mut scratch = CrowdFrameScratch::default();
    let system = (move |world: &mut World| {
        write_crowd_frames(world, &mut scratch);
    })
    .into_system()
    .named(CROWD_FRAMES)
    .after(PALETTE);
    // An exclusive system cannot conflict with itself.
    let _ = world.add_fn_system_to(ScheduleLabel::Extract, system);
}
