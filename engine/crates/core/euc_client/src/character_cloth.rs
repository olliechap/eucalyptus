//! Garments driven by animation (CHAR-41). A [`CharacterCloth`] is stepped by whoever owns it;
//! for a character that animation poses, that is [`CHARACTER_CLOTH`], a `Tick` system after
//! animation's last. Animation is shared, character rendering client only and the wind another
//! module's, so the game client joins them, as it does for poses (`character_poses`).
//!
//! **The pose is the tick's.** The garment's palette is the entity's `Pose` in model space
//! (`euc_animation::model_placement_of`). `CharacterPose` is the wrong one here: it is what the
//! last frame drew, between two ticks.
//!
//! **Only what is seen is simulated.** [`Characters::cloth_uses`] says which garments the last
//! prepared frame could draw. The rest are carried: they hang as they did, with their pins on the
//! body, and nothing is solved. A garment that no frame has drawn yet is stepped, so it hangs
//! right the first time it is seen.
//!
//! Cosmetic: the system writes [`CharacterCloth`]s and [`CharacterClothStats`] only. No server
//! runs it, and nothing it writes is hashed, saved or replicated.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use euc_animation::{
    model_placement_of, placement_of, Pose, RagdollRig, Skeleton, SkinningPalette, SOCKETS,
};
use euc_char_render::{
    CharacterCloth, CharacterClothDesc, CharacterError, CharacterMeshId, Characters, ClothPart,
    ClothPose, ClothUse, CrowdFrame, SkinnedCharacter, SkinningMethod,
};
use euc_ecs::{
    Component, Entity, IntoSystem, QueryState, Resource, ScheduleLabel, With, Without, World,
};
use euc_math::{Quat, Transform, Vec3, WorldPos};
use euc_physics::{
    drawn_snaps, ClothCollider, ClothQuality, ClothShape, PhysicsWorld, SimJobs, WorldTransform,
    CLOTH_CARRY_DISTANCE_M, CLOTH_QUALITY_SETTING,
};
use euc_reflect::settings::SettingValue;
use euc_weather::{WindField, WorldClock};

use crate::character_poses::{flat_rows, skeleton_of};

/// The `Tick` system that steps garments, after `anim.sockets`. A game's system that changes a
/// pose after animation goes before it.
pub const CHARACTER_CLOTH: &str = "client.character_cloth";

/// A capsule of the body a garment rests on. Its ends are in the space of its joint, turned and
/// moved with it and in metres whatever the joint's own scale, as a ragdoll bone's are. The
/// character's scale applies to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothCapsule {
    pub joint: u16,
    /// The centres of the two round ends.
    pub from: Vec3,
    pub to: Vec3,
    pub radius: f32,
}

/// What a character's garment rests on, and how much of the wind reaches it. A garment without
/// one hangs through the body, in the full wind.
#[derive(Clone, Debug, PartialEq)]
pub struct ClothBody {
    pub capsules: Vec<ClothCapsule>,
    /// 1 in the open, 0 indoors: the game sets it.
    pub wind_share: f32,
}

impl Component for ClothBody {}

impl ClothBody {
    /// These capsules, in the full wind.
    pub fn new(capsules: Vec<ClothCapsule>) -> Self {
        Self {
            capsules,
            wind_share: 1.0,
        }
    }

    /// The capsules of a ragdoll rig, which most characters already have.
    pub fn from_ragdoll(rig: &RagdollRig) -> Self {
        let bones = rig.joints.iter().zip(&rig.desc.bones);
        Self::new(
            bones
                .map(|(&joint, bone)| ClothCapsule {
                    joint,
                    from: bone.from,
                    to: bone.to,
                    radius: bone.radius,
                })
                .collect(),
        )
    }
}

/// The player's cloth quality, `physics.cloth_quality`, published by a settings listener and read
/// each tick. Clones share it.
#[derive(Clone, Debug, Default)]
pub struct ClothQualityFeed {
    /// 0 is `High`, so an empty feed gives the setting's default.
    quality: Arc<AtomicU8>,
}

impl ClothQualityFeed {
    pub fn publish(&self, quality: ClothQuality) {
        let code = match quality {
            ClothQuality::High => 0,
            ClothQuality::Low => 1,
            ClothQuality::Medium => 2,
            ClothQuality::Ultra => 3,
        };
        self.quality.store(code, Ordering::Relaxed);
    }

    /// Publishes the setting read by key. Its signature is a settings listener's:
    /// `move |get| feed.publish_from(get)`.
    pub fn publish_from(&self, get: &dyn Fn(&str) -> Option<SettingValue>) {
        self.publish(ClothQuality::from_value(
            get(CLOTH_QUALITY_SETTING).as_ref(),
        ));
    }

    /// The last published; `High` before the first.
    pub fn latest(&self) -> ClothQuality {
        match self.quality.load(Ordering::Relaxed) {
            1 => ClothQuality::Low,
            2 => ClothQuality::Medium,
            3 => ClothQuality::Ultra,
            _ => ClothQuality::High,
        }
    }
}

/// What the last tick did with the world's garments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CharacterClothStats {
    /// Simulated.
    pub stepped: u32,
    /// Moved with a character nobody saw, without simulation.
    pub carried: u32,
    /// Refused, and left as they were.
    pub errors: u32,
    /// Which entity's garment was refused, the first by entity, and why.
    pub last_error: Option<String>,
}

impl Resource for CharacterClothStats {}

/// What the tick did with one garment.
#[derive(Debug, Default)]
enum Outcome {
    #[default]
    Stepped,
    Carried,
    Refused(String),
}

/// One garment: what this tick gives it, and what the next tick needs of this one.
#[derive(Debug, Default)]
struct Job {
    /// The tick that last filled it. One that missed a tick is forgotten.
    tick: u64,
    snaps: u32,
    position: WorldPos,
    rotation: Quat,
    scale: Vec3,
    rows: Vec<[f32; 12]>,
    colliders: Vec<ClothCollider>,
    wind: Vec3,
    /// How the character is skinned, and so its garment's pins.
    skinning: SkinningMethod,
    /// Simulate it, and not only carry it.
    step: bool,
    /// It did not get here by moving: carry it before it is stepped.
    carry: bool,
    outcome: Outcome,
}

impl Job {
    /// Does the tick's work on `cloth`.
    fn run(&mut self, cloth: &mut CharacterCloth, dt: f32, quality: ClothQuality) {
        if matches!(self.outcome, Outcome::Refused(_)) {
            cloth.hold();
            return;
        }
        let pose = ClothPose {
            position: self.position,
            rotation: self.rotation,
            scale: self.scale,
            rows: &self.rows,
        };
        cloth.set_skinning(self.skinning);
        let mut work = || {
            if self.carry || !self.step {
                cloth.teleport(&pose)?;
            }
            if self.step {
                cloth.sim_mut().set_quality(quality);
                cloth.step(&pose, dt, self.wind, &self.colliders)?;
            }
            let finite = |p: &Vec3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
            if !cloth.positions().iter().all(finite) {
                cloth.reset(&pose)?;
            }
            Ok::<(), CharacterError>(())
        };
        self.outcome = match work() {
            Ok(()) if self.step => Outcome::Stepped,
            Ok(()) => Outcome::Carried,
            Err(e) => Outcome::Refused(e.to_string()),
        };
    }

    /// Sets the colliders from `body`'s capsules on the joints `model`. Each one's velocity is
    /// its centre's move since the last tick, and nothing when the garment is carried here.
    fn collide(&mut self, body: &ClothBody, model: &[Transform], facing: Quat, dt: f32) {
        let last = self.colliders.len();
        self.colliders.truncate(body.capsules.len());
        for (i, capsule) in body.capsules.iter().enumerate() {
            let Some(joint) = model.get(capsule.joint as usize) else {
                self.outcome = Outcome::Refused(format!(
                    "a capsule on joint {} of a skeleton of {}",
                    capsule.joint,
                    model.len()
                ));
                return;
            };
            let end = |p: Vec3| {
                let p = joint.translation + joint.rotation.rotate(p);
                facing.rotate(p * self.scale.x)
            };
            let (from, to) = (end(capsule.from), end(capsule.to));
            let position = self.position.offset((from + to) * 0.5);
            let along = to - from;
            let velocity = match self.colliders.get(i) {
                Some(before) if i < last && !self.carry => {
                    position.relative_to(before.position) / dt
                }
                _ => Vec3::ZERO,
            };
            let collider = ClothCollider {
                shape: ClothShape::Capsule {
                    half_height: along.length() * 0.5,
                    radius: capsule.radius * self.scale.x,
                },
                position,
                rotation: from_up(along),
                velocity,
            };
            match self.colliders.get_mut(i) {
                Some(slot) => *slot = collider,
                None => self.colliders.push(collider),
            }
        }
    }
}

/// The turn that lays a capsule, which stands along y, along `d`. Either way round is the same
/// capsule, so the shorter turn is taken.
fn from_up(d: Vec3) -> Quat {
    let d = d.normalize_or_zero();
    let d = if d.y < 0.0 { d * -1.0 } else { d };
    if d == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    // Half way from y to d, which is never more than a right angle away: y × d and 1 + y · d.
    Quat {
        x: d.z,
        y: 0.0,
        z: -d.x,
        w: 1.0 + d.y,
    }
    .normalize_or_identity()
}

type Dressed = (
    With<CharacterCloth>,
    With<SkinnedCharacter>,
    With<Pose>,
    Without<CrowdFrame>,
);

/// What the system keeps from tick to tick. Warm ticks allocate two lists of references and what
/// the job system needs, whatever the number of garments.
struct Scratch {
    tick: u64,
    dressed: QueryState<Entity, Dressed>,
    cloths: QueryState<(Entity, &'static mut CharacterCloth), Dressed>,
    entities: Vec<Entity>,
    uses: Vec<ClothUse>,
    palette: SkinningPalette,
    model: Vec<Transform>,
    jobs: BTreeMap<u64, Job>,
}

impl Scratch {
    fn new(world: &World) -> Self {
        Self {
            tick: 0,
            dressed: QueryState::new(world),
            cloths: QueryState::new(world),
            entities: Vec::new(),
            uses: Vec::new(),
            palette: SkinningPalette::default(),
            model: Vec::new(),
            jobs: BTreeMap::new(),
        }
    }

    /// How the last prepared frame used `entity`'s garment; `None` before one had it.
    fn last_use(&self, entity: Entity) -> Option<ClothUse> {
        self.uses
            .binary_search_by_key(&entity.to_bits(), |u| u.entity.to_bits())
            .ok()
            .map(|at| self.uses[at])
    }

    /// Copies what `entity`'s garment needs from the world.
    fn prepare(
        &mut self,
        world: &World,
        entity: Entity,
        dt: f32,
        method: impl Fn(CharacterMeshId) -> Option<SkinningMethod>,
    ) {
        let (Some(skeleton), Some(pose), Some(character)) = (
            skeleton_of(world, entity),
            world.get::<Pose>(entity),
            world.get::<SkinnedCharacter>(entity),
        ) else {
            return;
        };
        let used = self.last_use(entity);
        let at = transform_of(world, entity);
        let snaps = drawn_snaps(world, entity);
        let new = !self.jobs.contains_key(&entity.to_bits());
        let job = self.jobs.entry(entity.to_bits()).or_default();
        job.carry = new
            || matches!(job.outcome, Outcome::Refused(_))
            || job.snaps != snaps
            || job.position.distance(at.position) > CLOTH_CARRY_DISTANCE_M;
        job.tick = self.tick;
        job.snaps = snaps;
        job.step = used.is_none_or(|u| u.shown);
        // Before its first frame, what its mesh is set to.
        let last = used.map(|u| u.skinning);
        let method = last.or_else(|| method(character.mesh));
        job.skinning = method.unwrap_or_default();
        job.position = at.position;
        job.rotation = at.rotation;
        job.scale = character.scale;
        job.outcome = Outcome::Stepped;
        rows_of(
            world,
            entity,
            &skeleton,
            pose,
            &mut self.palette,
            &mut job.rows,
        );

        let body = world.get::<ClothBody>(entity);
        match body {
            Some(body) => {
                self.model.clear();
                self.model.resize(skeleton.len(), Transform::IDENTITY);
                pose.model_transforms(&skeleton, &mut self.model);
                let facing = placement_of(world, entity).rotation;
                job.collide(body, &self.model, facing, dt);
            }
            None => job.colliders.clear(),
        }
        job.wind = Vec3::ZERO;
        let share = body.map_or(1.0, |b| b.wind_share);
        if let Some(field) = world.resource::<WindField>().filter(|_| share != 0.0) {
            let seconds = world.resource::<WorldClock>().map_or(0.0, |c| c.seconds());
            job.wind = field.sample(at.position, 0.0, seconds).velocity_m_s * share;
        }
    }

    fn run(&mut self, world: &mut World, characters: &Characters, quality: ClothQuality) {
        self.tick += 1;
        self.entities.clear();
        self.entities.extend(self.dressed.iter(world));
        characters.cloth_uses(&mut self.uses);
        let dt = world
            .resource::<PhysicsWorld>()
            .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
        for i in 0..self.entities.len() {
            self.prepare(world, self.entities[i], dt, |mesh| {
                characters.mesh_skinning(mesh)
            });
        }
        let tick = self.tick;
        self.jobs.retain(|_, job| job.tick == tick);

        let jobs = world.resource::<SimJobs>().map(|j| Arc::clone(&j.0));
        let mut cloths: Vec<_> = Vec::with_capacity(self.entities.len());
        cloths.extend(self.cloths.iter_mut(world));
        cloths.sort_unstable_by_key(|(entity, _)| entity.to_bits());
        let mut cloths = cloths.into_iter().peekable();
        let mut work = Vec::with_capacity(self.jobs.len());
        for (entity, job) in &mut self.jobs {
            // Both are in entity order. A garment without a job has no skeleton.
            while cloths.next_if(|(e, _)| e.to_bits() < *entity).is_some() {}
            if let Some((_, cloth)) = cloths.next_if(|(e, _)| e.to_bits() == *entity) {
                work.push((job, cloth));
            }
        }
        let each = |_: usize, part: &mut [(&mut Job, &mut CharacterCloth)]| {
            for (job, cloth) in part {
                job.run(cloth, dt, quality);
            }
        };
        match jobs {
            Some(jobs) => jobs.parallel_chunks_mut(&mut work, 1, each),
            None => each(0, &mut work),
        }

        if world.resource::<CharacterClothStats>().is_none() {
            world.insert_resource(CharacterClothStats::default());
        }
        let Some(stats) = world.resource_mut::<CharacterClothStats>() else {
            return;
        };
        *stats = CharacterClothStats::default();
        for (entity, job) in &self.jobs {
            match &job.outcome {
                Outcome::Stepped => stats.stepped += 1,
                Outcome::Carried => stats.carried += 1,
                Outcome::Refused(why) => {
                    stats.errors += 1;
                    if stats.last_error.is_none() {
                        let entity = Entity::from_bits(*entity);
                        stats.last_error = Some(format!("{entity:?}: {why}"));
                    }
                }
            }
        }
    }
}

fn transform_of(world: &World, entity: Entity) -> WorldTransform {
    world
        .get::<WorldTransform>(entity)
        .copied()
        .unwrap_or_else(|| WorldTransform::at(WorldPos::ORIGIN))
}

/// Writes the joint palette of `pose` in the entity's model space.
fn rows_of(
    world: &World,
    entity: Entity,
    skeleton: &Skeleton,
    pose: &Pose,
    palette: &mut SkinningPalette,
    rows: &mut Vec<[f32; 12]>,
) {
    let placement = model_placement_of(world, entity);
    pose.write_palette(skeleton, placement, WorldPos::ORIGIN, palette);
    rows.clear();
    rows.extend(flat_rows(palette));
}

/// Adds [`CHARACTER_CLOTH`] to `Tick`, once a world. Install it after
/// `euc_animation::AnimationPlugin`, beside [`crate::install_character_poses`].
///
/// Each tick it steps the garment of every entity with a [`CharacterCloth`], a
/// [`SkinnedCharacter`] and a `Pose` that a graph or a motion matcher drives, against its
/// [`ClothBody`], in the world's `WindField`, at `quality`'s latest. Give `characters`' garments
/// to nobody else to step. It leaves crowd members alone, and a snapped or promoted character
/// brings its garment along without a whip. [`CharacterClothStats`] says what a tick did.
pub fn install_character_cloth(
    world: &mut World,
    characters: &Characters,
    quality: &ClothQualityFeed,
) {
    if world.system_names().any(|n| n == CHARACTER_CLOTH) {
        return;
    }
    let mut scratch = Scratch::new(world);
    let (characters, quality) = (characters.clone(), quality.clone());
    let system = (move |world: &mut World| {
        scratch.run(world, &characters, quality.latest());
    })
    .into_system()
    .named(CHARACTER_CLOTH)
    .after(SOCKETS);
    // An exclusive system cannot conflict with itself.
    let _ = world.add_fn_system_to(ScheduleLabel::Tick, system);
}

/// Dresses an animated entity: makes its cloth at rest at the pose it has now, and inserts it and
/// `body`. An entity animation has not posed yet is dressed at its skeleton's rest pose.
///
/// Refuses an entity without a [`SkinnedCharacter`] or a skeleton (a graph's or a motion
/// matcher's), a capsule on a joint the skeleton lacks, and what [`CharacterCloth::new`] refuses.
pub fn wear_garment(
    world: &mut World,
    entity: Entity,
    part: &Arc<ClothPart>,
    desc: &CharacterClothDesc,
    body: ClothBody,
) -> Result<(), CharacterError> {
    let refuse = |why: &str| CharacterError::InvalidCloth(format!("{entity:?} {why}"));
    let scale = world
        .get::<SkinnedCharacter>(entity)
        .ok_or_else(|| refuse("is not a SkinnedCharacter"))?
        .scale;
    let skeleton = skeleton_of(world, entity).ok_or_else(|| refuse("has no skeleton"))?;
    if let Some(c) = body
        .capsules
        .iter()
        .find(|c| c.joint as usize >= skeleton.len())
    {
        return Err(refuse(&format!(
            "has {} joints and a capsule on joint {}",
            skeleton.len(),
            c.joint
        )));
    }
    let rest;
    let pose = match world.get::<Pose>(entity) {
        Some(pose) if pose.len() == skeleton.len() => pose,
        _ => {
            rest = Pose::rest(&skeleton);
            &rest
        }
    };
    let (mut palette, mut rows) = (SkinningPalette::default(), Vec::new());
    rows_of(world, entity, &skeleton, pose, &mut palette, &mut rows);
    let at = transform_of(world, entity);
    let pose = ClothPose {
        position: at.position,
        rotation: at.rotation,
        scale,
        rows: &rows,
    };
    let cloth = CharacterCloth::new(Arc::clone(part), desc, &pose)?;
    world
        .insert(entity, cloth)
        .and_then(|()| world.insert(entity, body))
        .map_err(|e| refuse(&e.to_string()))
}

#[cfg(test)]
mod tests {
    use euc_animation::fixture::walker;
    use euc_animation::{AnimGraphInstance, BoneFlag, ModelFacing};
    use euc_ecs::WorldDesc;
    use euc_math::DVec3;
    use euc_renderer::MaterialId;

    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// A capsule's two ends in the world, relative to `at`.
    fn ends(c: &ClothCollider, at: WorldPos) -> [Vec3; 2] {
        let ClothShape::Capsule { half_height, .. } = c.shape else {
            panic!("{:?}", c.shape);
        };
        let up = c.rotation.rotate(Vec3::new(0.0, half_height, 0.0));
        let centre = c.position.relative_to(at);
        [centre + up, centre - up]
    }

    /// The colliders are the capsules on the joints as the character stands: turned to face, and
    /// at its scale.
    #[test]
    fn capsules_move_with_scale_and_facing() {
        let mut world = World::new(WorldDesc::default());
        let (graph, _) = walker();
        let skeleton = Arc::clone(&graph.skeleton);
        let entity = world.spawn();
        let start = WorldPos(DVec3::new(5000.0, 20.0, -7000.0));
        let turn = Quat::from_axis_angle(Vec3::UP, 0.6);
        let mut character = SkinnedCharacter::new(CharacterMeshId(0), MaterialId(0));
        character.scale = Vec3::ONE * 1.5;
        let capsules = vec![
            ClothCapsule {
                joint: 2,
                from: Vec3::new(0.02, 0.0, 0.0),
                to: Vec3::new(0.0, -0.4, 0.1),
                radius: 0.08,
            },
            ClothCapsule {
                joint: 8,
                from: Vec3::new(-0.2, 0.3, 0.0),
                to: Vec3::new(0.2, 0.35, 0.0),
                radius: 0.07,
            },
            ClothCapsule {
                joint: 9,
                from: Vec3::ZERO,
                to: Vec3::ZERO,
                radius: 0.1,
            },
        ];
        world.insert(entity, character).unwrap();
        world.insert(entity, AnimGraphInstance::new(graph)).unwrap();
        let facing = std::f32::consts::PI;
        world.insert(entity, ModelFacing(facing)).unwrap();
        world
            .insert(entity, ClothBody::new(capsules.clone()))
            .unwrap();

        let mut scratch = Scratch::new(&world);
        let mut before: Option<Vec<WorldPos>> = None;
        for tick in 0..3u8 {
            let mut pose = Pose::rest(&skeleton);
            for joint in [2, 8] {
                let mut local = pose.local(joint);
                local.rotation =
                    Quat::from_axis_angle(Vec3::new(0.6, 0.0, 0.8), 0.3 + 0.05 * f32::from(tick));
                pose.set_local(joint, local, BoneFlag::Animated);
            }
            let position = start.offset(Vec3::new(0.03, 0.0, 0.01) * f32::from(tick));
            let mut at = WorldTransform::at(position);
            at.rotation = turn;
            world.insert(entity, at).unwrap();
            // Down the chain by hand: the pelvis hangs 0.9 m over the root, unturned.
            let local = |j: usize| pose.local(j);
            let pelvis = local(1).translation;
            let spine = pelvis + local(8).translation;
            let joints = [
                (pelvis + local(2).translation, local(2).rotation),
                (spine, local(8).rotation),
                (
                    spine + local(8).rotation.rotate(local(9).translation),
                    local(8).rotation,
                ),
            ];
            world.insert(entity, pose).unwrap();
            scratch.tick += 1;
            scratch.prepare(&world, entity, DT, |_| None);
            let colliders = &scratch.jobs[&entity.to_bits()].colliders;
            assert_eq!(colliders.len(), 3);
            let mut centres = Vec::new();
            for ((c, (at, rotation)), collider) in capsules.iter().zip(joints).zip(colliders) {
                let world_of = |p: Vec3| {
                    let p = (at + rotation.rotate(p)) * 1.5;
                    // Half a turn about y, then the entity's own.
                    turn.rotate(Vec3::new(-p.x, p.y, -p.z))
                };
                let (from, to) = (world_of(c.from), world_of(c.to));
                let [a, b] = ends(collider, position);
                let off = |p: Vec3, q: Vec3| (p - from).length().max((q - to).length());
                assert!(off(a, b).min(off(b, a)) < 1e-4, "tick {tick}: {c:?}");
                let ClothShape::Capsule { radius, .. } = collider.shape else {
                    panic!();
                };
                assert!((radius - c.radius * 1.5).abs() < 1e-6);
                centres.push(position.offset((from + to) * 0.5));
            }
            for (i, (now, collider)) in centres.iter().zip(colliders).enumerate() {
                // Nothing on the first tick, when the garment is carried here.
                let moved = before
                    .as_ref()
                    .map_or(Vec3::ZERO, |b| now.relative_to(b[i]) / DT);
                let off = (collider.velocity - moved).length();
                // Two centres, each right within 0.1 mm at worst; a tenth of that in practice.
                assert!(off < 1e-4 / DT, "tick {tick}, capsule {i}: {off} m/s");
                assert!(tick == 0 || collider.velocity.length() > 0.5);
            }
            before = Some(centres);
        }
    }

    #[test]
    fn a_ragdoll_gives_its_capsules() {
        let (graph, _) = walker();
        let profile = euc_animation::RagdollProfile::from_ron(
            r#"(bones: [
                (joint: "pelvis", end: Joint("spine"), radius: 0.12, mass: 12.0),
                (joint: "head", end: Offset((0.0, 0.1, 0.0)), radius: 0.1, mass: 4.0),
            ])"#,
        )
        .unwrap();
        let rig = RagdollRig::new(&profile, &graph.skeleton).unwrap();
        let body = ClothBody::from_ragdoll(&rig);
        let capsule = |joint, y, radius| ClothCapsule {
            joint,
            from: Vec3::ZERO,
            to: Vec3::new(0.0, y, 0.0),
            radius,
        };
        assert_eq!(body.wind_share, 1.0);
        assert_eq!(body.capsules.len(), 2);
        for (c, want) in body
            .capsules
            .iter()
            .zip([capsule(1, 0.2, 0.12), capsule(9, 0.1, 0.1)])
        {
            assert_eq!(
                (c.joint, c.from, c.radius),
                (want.joint, want.from, want.radius)
            );
            assert!((c.to - want.to).length() < 1e-6, "{c:?}");
        }
    }

    #[test]
    fn a_capsule_lies_along_its_ends() {
        for d in [
            Vec3::UP,
            Vec3::new(0.0, -2.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(-0.3, -0.4, 0.5),
        ] {
            let along = from_up(d).rotate(Vec3::UP);
            let off = along.cross(d.normalize_or_zero()).length();
            assert!(off < 1e-6, "{d:?}: {along:?}");
        }
        assert_eq!(from_up(Vec3::ZERO), Quat::IDENTITY);
    }
}
