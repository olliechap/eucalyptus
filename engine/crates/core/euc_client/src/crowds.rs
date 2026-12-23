//! Baked crowds from game animation (CHAR-07). Character rendering draws far characters from clips
//! baked once and shared ([`CrowdClips`]), and may not link animation (CHAR-D5), so the game
//! client joins them as it does poses ([`crate::install_character_poses`]):
//!
//! - [`CrowdBake`] samples `euc_animation` clips into a [`CrowdClips`] at load time, and
//!   [`Crowds::add`] uploads it and remembers what is in it;
//! - [`CROWD_PLAYBACKS`] runs in `Extract` and says what each character plays from it
//!   ([`CrowdPlayback`]): the two clips with the most of its graph's pose, or a [`PhaseOnly`]
//!   entity's clip. A game does nothing when a character crosses between its own pose and the
//!   shared clips.
//!
//! **Smooth between evaluations.** A far graph is evaluated every 2nd or 4th tick
//! (`euc_animation::AnimLod`) and its drawn pose runs from the evaluation before the latest to
//! the latest. So do the phases and weights here, by the same clock ([`AnimLodState::since`] and
//! [`TickAlpha`]), so a body neither steps nor jumps in time when it changes LOD.
//!
//! **What a crowd body does not show**: a layer or montage that covers part of the body, additive
//! nodes, more than two clips at once, inverse kinematics, and anything a game writes into the
//! pose itself. Put [`KeepOwnPose`] on a character that needs one of those however far it is (a
//! ragdoll): it draws the crowd mesh in its own pose.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::{
    AnimClip, AnimGraphInstance, AnimLodState, BoundGraph, ModelFacing, PhaseOnly, Placement,
    PlayingClip, Pose, Skeleton, SkinningPalette, PALETTE,
};
use euc_char_render::{
    CharacterError, Characters, CrowdAnimationId, CrowdClips, CrowdPlayback, SkinnedCharacter,
};
use euc_ecs::{Component, Entity, IntoSystem, QueryState, Resource, ScheduleLabel, Without, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::TickAlpha;
use euc_rhi::Device;

use crate::CHARACTER_POSES;

/// The `Extract` system that writes [`CrowdPlayback`]s, before [`CHARACTER_POSES`].
pub const CROWD_PLAYBACKS: &str = "client.crowd_playbacks";

/// The rate [`CrowdBake`] samples clips at unless told another. Bodies are drawn between the
/// samples, so it need not be the frame rate.
pub const CROWD_BAKE_HZ: f32 = 30.0;

/// Keeps a character out of the baked crowd: it is drawn in its own pose at every LOD.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeepOwnPose;

impl Component for KeepOwnPose {}

/// Clips to bake for one skeleton.
#[derive(Clone, Debug)]
pub struct CrowdBake {
    skeleton: Arc<Skeleton>,
    facing: f32,
    hz: f32,
    /// Each clip and whether its root is held.
    clips: Vec<(Arc<AnimClip>, bool)>,
}

impl CrowdBake {
    /// No clips yet, for characters whose [`ModelFacing`] is `facing` (0 without one).
    pub fn new(skeleton: Arc<Skeleton>, facing: f32) -> Self {
        Self {
            skeleton,
            facing,
            hz: CROWD_BAKE_HZ,
            clips: Vec::new(),
        }
    }

    /// Every clip `graph` plays, with its root held where the graph gives it as root motion.
    pub fn of_graph(graph: &BoundGraph, facing: f32) -> Self {
        let mut bake = Self::new(Arc::clone(&graph.skeleton), facing);
        for (i, clip) in graph.clips().iter().enumerate() {
            let (held, moving) = graph.clip_roots(i as u16);
            for (wanted, root_held) in [(held, true), (moving, false)] {
                if wanted {
                    bake = bake.clip(Arc::clone(clip), root_held);
                }
            }
        }
        bake
    }

    /// Adds a clip, as a [`PhaseOnly`] entity plays; `root_held` keeps its root where it starts,
    /// for a clip whose motion the entity's movement gives. The same `Arc` already in it is left out:
    /// a clip is known by its `Arc`, since imported clips may share a name.
    #[must_use]
    pub fn clip(mut self, clip: Arc<AnimClip>, root_held: bool) -> Self {
        let has = |(c, held): &(Arc<AnimClip>, bool)| Arc::ptr_eq(c, &clip) && *held == root_held;
        if !self.clips.iter().any(has) {
            self.clips.push((clip, root_held));
        }
        self
    }

    /// Samples clips `hz` times a second instead of [`CROWD_BAKE_HZ`]: fewer for less memory,
    /// more for a fast attack that loses its extremes.
    #[must_use]
    pub fn at_hz(mut self, hz: f32) -> Self {
        self.hz = hz;
        self
    }

    /// The clips' palettes in the model space `client.character_poses` writes. A clip with a
    /// held root is named `<clip> (root held)`.
    pub fn bake(&self) -> Result<CrowdClips, CharacterError> {
        if !(self.hz.is_finite() && self.hz > 0.0) {
            return Err(CharacterError::InvalidCrowd(format!(
                "{} samples a second",
                self.hz
            )));
        }
        let mut out = CrowdClips::new(self.skeleton.len() as u32);
        let turn = Quat::from_axis_angle(Vec3::UP, self.facing);
        let placement = Placement::new(WorldPos::ORIGIN, turn);
        let mut pose = Pose::default();
        let mut palette = SkinningPalette::default();
        for (clip, root_held) in &self.clips {
            let steps = (clip.duration_s * self.hz).ceil().max(0.0) as u32;
            let mut rows = Vec::with_capacity((steps as usize + 1) * self.skeleton.len());
            for k in 0..=steps {
                let t = clip.duration_s * k as f32 / steps.max(1) as f32;
                clip.sample(&self.skeleton, t, &mut pose)
                    .map_err(|e| CharacterError::InvalidCrowd(format!("{}: {e}", clip.name)))?;
                if *root_held {
                    clip.strip_root(&self.skeleton, t, &mut pose);
                }
                pose.write_palette(&self.skeleton, placement, WorldPos::ORIGIN, &mut palette);
                rows.extend(palette.current.iter().map(|m| {
                    let [a, b, c] = m.rows;
                    [
                        a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3],
                    ]
                }));
            }
            let name = if *root_held {
                format!("{} (root held)", clip.name)
            } else {
                clip.name.clone()
            };
            out.push(&name, &rows)?;
        }
        Ok(out)
    }
}

/// What the bridge knows of a baked set.
#[derive(Clone, Debug)]
struct Baked {
    skeleton: u64,
    facing: f32,
    /// The set's clips in order, and whether each one's root is held.
    clips: Vec<(Arc<AnimClip>, bool)>,
}

impl Baked {
    fn index(&self, clip: &Arc<AnimClip>, root_held: bool) -> Option<u16> {
        let is = |(c, held): &(Arc<AnimClip>, bool)| Arc::ptr_eq(c, clip) && *held == root_held;
        self.clips.iter().position(is).map(|i| i as u16)
    }
}

/// The baked clip sets of a world's characters, and the renderer's handle to them. A resource
/// [`install_crowds`] adds.
#[derive(Clone)]
pub struct Crowds {
    characters: Characters,
    sets: BTreeMap<CrowdAnimationId, Baked>,
}

impl Resource for Crowds {}

impl Crowds {
    pub fn new(characters: Characters) -> Self {
        Self {
            characters,
            sets: BTreeMap::new(),
        }
    }

    pub fn characters(&self) -> &Characters {
        &self.characters
    }

    /// Bakes and uploads `bake`'s clips. Give the id to every mesh whose characters play them
    /// (`euc_char_render::CharacterLods::animation`): one set serves every mesh of a skeleton.
    pub fn add(
        &mut self,
        device: &Device,
        bake: &CrowdBake,
    ) -> Result<CrowdAnimationId, CharacterError> {
        let id = self.characters.add_crowd_animation(device, bake.bake()?)?;
        let baked = Baked {
            skeleton: bake.skeleton.hash,
            facing: bake.facing,
            clips: bake.clips.clone(),
        };
        self.sets.insert(id, baked);
        Ok(id)
    }
}

/// A clip of the set in a character's pose.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    clip: u16,
    phase: f32,
    weight: f32,
    looping: bool,
}

/// A character's last two evaluations, as the set's clips.
#[derive(Clone, Debug, Default)]
struct Track {
    set: Option<CrowdAnimationId>,
    evaluation: u32,
    /// Evaluations between the two: more than 1 when a frame took longer than one.
    missed: u32,
    before: Vec<Part>,
    latest: Vec<Part>,
    /// The frame it was last written.
    frame: u64,
}

/// What [`write_crowd_playbacks`] keeps from frame to frame.
#[derive(Clone, Debug, Default)]
pub struct CrowdScratch {
    /// By entity bits.
    tracks: BTreeMap<u64, (Entity, Track)>,
    playing: Vec<PlayingClip>,
    mixed: Vec<Part>,
    playbacks: Vec<(Entity, CrowdPlayback)>,
    frame: u64,
}

/// Merges `playing` into the set's clips, the heaviest phase winning for a clip played twice.
/// Clips the set lacks are left out.
fn parts(playing: &mut [PlayingClip], graph: &BoundGraph, set: &Baked, out: &mut Vec<Part>) {
    out.clear();
    playing.sort_unstable_by(|a, b| a.clip.cmp(&b.clip).then(b.weight.total_cmp(&a.weight)));
    for p in playing.iter() {
        let clip = graph.clips().get(usize::from(p.clip));
        let Some(clip) = clip.and_then(|c| set.index(c, p.root_held)) else {
            continue;
        };

        match out.iter_mut().find(|o| o.clip == clip) {
            Some(o) => o.weight += p.weight,
            None => out.push(Part {
                clip,
                phase: p.phase,
                weight: p.weight,
                looping: p.looping,
            }),
        }
    }
}

/// `u` of the way from the evaluation before the latest to the latest, `missed` evaluations
/// apart: each clip's phase runs forward, round its end when it loops, and the two heaviest
/// clips are played.
fn between(
    before: &[Part],
    latest: &[Part],
    missed: u32,
    u: f32,
    mixed: &mut Vec<Part>,
) -> Option<CrowdPlayback> {
    let u = u.clamp(0.0, 1.0);
    // Of a longer step, only its last evaluation is left to draw.
    let u = 1.0 - (1.0 - u) / missed.max(1) as f32;
    mixed.clear();
    mixed.extend(latest.iter().map(|l| {
        let Some(b) = before.iter().find(|b| b.clip == l.clip) else {
            return Part {
                weight: l.weight * u,
                ..*l
            };
        };
        let step = if l.looping {
            (l.phase - b.phase).rem_euclid(1.0)
        } else {
            // One that went back started again.
            (l.phase - b.phase).max(0.0)
        };
        let phase = l.phase - step * (1.0 - u);
        Part {
            phase: if l.looping && phase < 0.0 {
                phase + 1.0
            } else {
                phase
            },
            weight: b.weight + (l.weight - b.weight) * u,
            ..*l
        }
    }));
    let gone = before
        .iter()
        .filter(|b| !latest.iter().any(|l| l.clip == b.clip));
    mixed.extend(gone.map(|b| Part {
        weight: b.weight * (1.0 - u),
        ..*b
    }));
    mixed.sort_unstable_by(|a, b| b.weight.total_cmp(&a.weight).then(a.clip.cmp(&b.clip)));
    let first = mixed.first()?;
    let playback = CrowdPlayback::new(first.clip, first.phase);
    Some(match mixed.get(1) {
        Some(second) if second.weight > 0.0 => {
            let share = second.weight / (first.weight + second.weight);
            playback.blended(second.clip, second.phase, share)
        }
        _ => playback,
    })
}

/// Writes the [`CrowdPlayback`] of every [`SkinnedCharacter`] whose mesh has a set from
/// [`Crowds::add`] and which has an [`AnimGraphInstance`] or a [`PhaseOnly`] (module docs), and
/// takes it away from one that has stopped, plays only clips the set lacks, turned
/// [`ModelFacing`] or carries [`KeepOwnPose`]. A playback a game writes on any other entity is
/// left alone. Returns how many it wrote.
pub fn write_crowd_playbacks(world: &mut World, scratch: &mut CrowdScratch) -> u32 {
    let Some(crowds) = world.resource::<Crowds>() else {
        return 0;
    };
    scratch.frame += 1;
    let frame = scratch.frame;
    let alpha = world.resource::<TickAlpha>().map_or(1.0, |a| a.0);
    let alpha = if alpha < 1.0 { alpha.max(0.0) } else { 1.0 };
    let set_of = |c: &SkinnedCharacter, facing: Option<&ModelFacing>| {
        let id = crowds.characters.mesh_crowd_animation(c.mesh)?;
        let set = crowds.sets.get(&id)?;
        (facing.map_or(0.0, |f| f.0) == set.facing).then_some((id, set))
    };
    scratch.playbacks.clear();
    let mut graphs = QueryState::<
        (
            Entity,
            &SkinnedCharacter,
            &AnimGraphInstance,
            Option<&ModelFacing>,
            Option<&AnimLodState>,
        ),
        Without<KeepOwnPose>,
    >::new(world);
    for (entity, character, instance, facing, lod) in graphs.iter(world) {
        let Some((id, set)) = set_of(character, facing) else {
            continue;
        };
        let graph = instance.graph();
        if graph.skeleton.hash != set.skeleton {
            continue;
        }
        let track = &mut scratch
            .tracks
            .entry(entity.to_bits())
            .or_insert_with(|| (entity, Track::default()))
            .1;
        // One seen for the first time, or after a while without, starts at its latest.
        let fresh = track.set != Some(id) || track.frame + 1 != frame;
        let evaluation = instance.evaluations();
        if fresh || track.evaluation != evaluation {
            instance.playing(&mut scratch.playing);
            std::mem::swap(&mut track.before, &mut track.latest);
            parts(&mut scratch.playing, graph, set, &mut track.latest);
            track.missed = evaluation.wrapping_sub(track.evaluation);
            if fresh {
                track.before.clone_from(&track.latest);
                track.missed = 1;
            }
            track.set = Some(id);
            track.evaluation = evaluation;
        }
        let u = lod.map_or(alpha, |l| (l.since as f32 + alpha) / l.lod.period() as f32);
        let playback = between(
            &track.before,
            &track.latest,
            track.missed,
            u,
            &mut scratch.mixed,
        );
        if let Some(playback) = playback {
            track.frame = frame;
            scratch.playbacks.push((entity, playback));
        }
    }
    let dt = world
        .resource::<euc_physics::PhysicsWorld>()
        .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
    let mut phases = QueryState::<
        (Entity, &SkinnedCharacter, &PhaseOnly, Option<&ModelFacing>),
        (Without<KeepOwnPose>, Without<AnimGraphInstance>),
    >::new(world);
    for (entity, character, crowd, facing) in phases.iter(world) {
        let Some((id, set)) = set_of(character, facing) else {
            continue;
        };
        let clip = &crowd.clip;
        if clip.skeleton != set.skeleton {
            continue;
        }
        // Its movement moves it, so a held root is the one to draw when both are there.
        let Some(index) = set.index(clip, true).or_else(|| set.index(clip, false)) else {
            continue;
        };
        // The phase was advanced this tick: draw it between the last tick and this one.
        let step = dt * crowd.rate / clip.duration_s.max(1e-6);
        let phase = (crowd.phase - step * (1.0 - alpha)).rem_euclid(1.0);
        let track = &mut scratch
            .tracks
            .entry(entity.to_bits())
            .or_insert_with(|| (entity, Track::default()))
            .1;
        (track.set, track.frame) = (Some(id), frame);
        scratch
            .playbacks
            .push((entity, CrowdPlayback::new(index, phase)));
    }
    let written = scratch.playbacks.len() as u32;
    for (entity, playback) in scratch.playbacks.drain(..) {
        match world.get_mut::<CrowdPlayback>(entity) {
            Some(p) => *p = playback,
            None => {
                let _ = world.insert(entity, playback);
            }
        }
    }
    scratch.tracks.retain(|_, (entity, track)| {
        let kept = track.frame == frame;
        if !kept && world.is_alive(*entity) {
            let _ = world.remove::<CrowdPlayback>(*entity);
        }
        kept
    });
    written
}

/// Adds the [`Crowds`] resource, for the characters of `characters`
/// (`euc_char_render::CharacterFeature::characters`), and [`CROWD_PLAYBACKS`] to `Extract`,
/// after `anim.palette` and before [`CHARACTER_POSES`]; the system once per world. Install it
/// beside [`crate::install_character_poses`], then bake with [`Crowds::add`].
pub fn install_crowds(world: &mut World, characters: Characters) {
    world.insert_resource(Crowds::new(characters));
    if world.system_names().any(|n| n == CROWD_PLAYBACKS) {
        return;
    }
    let mut scratch = CrowdScratch::default();
    let system = (move |world: &mut World| {
        write_crowd_playbacks(world, &mut scratch);
    })
    .into_system()
    .named(CROWD_PLAYBACKS)
    .after(PALETTE)
    .before(CHARACTER_POSES);
    // An exclusive system cannot conflict with itself.
    let _ = world.add_fn_system_to(ScheduleLabel::Extract, system);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(clip: u16, phase: f32, weight: f32, looping: bool) -> Part {
        Part {
            clip,
            phase,
            weight,
            looping,
        }
    }

    fn mix(before: &[Part], latest: &[Part], missed: u32, u: f32) -> Option<CrowdPlayback> {
        between(before, latest, missed, u, &mut Vec::new())
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn a_looping_phase_runs_round_its_end() {
        let (before, latest) = ([part(3, 0.9, 1.0, true)], [part(3, 0.1, 1.0, true)]);
        let at = |u| mix(&before, &latest, 1, u).unwrap();
        assert!(close(at(0.0).phase, 0.9));
        assert!(close(at(0.25).phase, 0.95));
        assert!(close(at(0.75).phase, 0.05));
        assert!(close(at(1.0).phase, 0.1));
        // Two evaluations in one frame: it draws the last of them.
        let at = |u| mix(&before, &latest, 2, u).unwrap();
        assert!(close(at(0.5).phase, 0.05));
        // One that does not loop starts again at once.
        let once = [part(3, 0.1, 1.0, false)];
        assert!(close(mix(&before, &once, 1, 0.5).unwrap().phase, 0.1));
    }

    #[test]
    fn a_crossfade_plays_its_two_heaviest_clips() {
        let before = [part(0, 0.2, 1.0, true)];
        let latest = [
            part(0, 0.3, 0.5, true),
            part(1, 0.6, 0.3, true),
            part(2, 0.6, 0.2, true),
        ];
        let p = mix(&before, &latest, 1, 1.0).unwrap();
        assert_eq!((p.clip, p.blend_clip), (0, 1));
        assert!(close(p.blend, 0.3 / 0.8), "{p:?}");
        // The clip coming in starts from nothing.
        let p = mix(&before, &latest, 1, 0.0).unwrap();
        assert_eq!((p.clip, p.blend), (0, 0.0));
        // One that has gone fades out.
        let p = mix(&latest, &before, 1, 0.5).unwrap();
        assert_eq!((p.clip, p.blend_clip), (0, 1));
        assert!(close(p.blend, 0.15 / 0.9), "{p:?}");
        assert_eq!(mix(&[], &[], 1, 0.5), None);
    }
}
