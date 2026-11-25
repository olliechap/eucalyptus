//! The audio engine's world adapter (AUD-05): the listener and emitters follow their entities,
//! and direct-path occlusion casts real rays through physics.
//!
//! Once a frame, after physics has stepped, the game calls [`AudioWorld::update`]. It places
//! the engine's listener at the [`AudioListener`] entity that ranks first and every
//! [`AudioEmitter`] entity at its drawn pose (`euc_physics::drawn_transform`: its [`WorldTransform`]
//! with netcode's smoothing offset, NETC-15), removes emitters whose entity is gone, and
//! hands the engine a [`PhysicsAcoustics`] over the tick's [`SceneQuery`] snapshot. The engine
//! casts its occlusion rays through it in one batch on the game thread
//! ([`AudioEngine::set_acoustics`]); the mixer never sees a ray.
//!
//! A ray's result comes from the surfaces it crosses: each hit's physics material names a
//! [`SurfaceType`], and the audio-owned [`TransmissionTable`] gives that surface's share of sound
//! let through and its low-pass. Shares multiply; the lowest low-pass wins. The listener's own
//! body and the ray's emitter's are ignored by entity, so a wall right beside either still
//! blocks. Physics reports one hit per collider, so a triangle mesh counts as one surface
//! however many of its walls a ray crosses.
//!
//! Portal paths, reverb zones and the `Underwater` listener need world-partition interiors and
//! the environment module, and come with AUD-07 and AUD-08.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use euc_audio::{
    AcousticQuery, AcousticRay, AudioEngine, EmitterPose, ListenerPose, OcclusionResult,
};
use euc_ecs::{Component, Entity, QueryState, With, World};
use euc_kernel::JobSystem;
use euc_math::{Vec3, WorldPos};
use euc_physics::{
    drawn_transform, MaterialTable, PhysicsWorld, QueryFilter, Ray, RayHit, SceneQuery,
    SurfaceType, Velocity, WorldTransform,
};

#[cfg(test)]
mod tests;

/// The entity the player hears from. With several, the highest `priority` wins, then the
/// lowest `split_screen_slot`, then the lowest entity id. The engine has one listener.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioListener {
    pub priority: u8,
    pub split_screen_slot: u8,
}

impl Component for AudioListener {}

/// An entity that emits sound. Events posted on it follow its [`WorldTransform`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioEmitter {
    /// Size of the source; near a large source the image widens.
    pub size_m: f32,
}

impl Default for AudioEmitter {
    fn default() -> Self {
        Self { size_m: 0.0 }
    }
}

impl Component for AudioEmitter {}

/// What one surface does to sound passing through it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceTransmission {
    /// Share of the sound let through, 0 to 1.
    pub transmission: f32,
    /// The low-pass the surface puts on what gets through.
    pub lowpass_hz: f32,
}

/// Each surface type's transmission, owned by audio: physics names the surface, audio says how
/// it sounds. Surfaces without an entry use the default.
#[derive(Clone, Debug, PartialEq)]
pub struct TransmissionTable {
    pub default: SurfaceTransmission,
    surfaces: BTreeMap<SurfaceType, SurfaceTransmission>,
}

impl Default for TransmissionTable {
    /// A solid wall: about a quarter of the sound gets through, under 1.5 kHz.
    fn default() -> Self {
        Self {
            default: SurfaceTransmission {
                transmission: 0.25,
                lowpass_hz: 1_500.0,
            },
            surfaces: BTreeMap::new(),
        }
    }
}

impl TransmissionTable {
    pub fn set(&mut self, surface: SurfaceType, value: SurfaceTransmission) {
        self.surfaces.insert(surface, value);
    }

    pub fn get(&self, surface: SurfaceType) -> SurfaceTransmission {
        self.surfaces.get(&surface).copied().unwrap_or(self.default)
    }

    /// One ray's result from the surfaces it crossed.
    pub fn combine(&self, surfaces: &[SurfaceType]) -> OcclusionResult {
        let mut result = OcclusionResult::CLEAR;
        for surface in surfaces {
            let value = self.get(*surface);
            result.transmission *= value.transmission.clamp(0.0, 1.0);
            result.lowpass_hz = result.lowpass_hz.min(value.lowpass_hz.max(20.0));
        }
        result.hits = surfaces.len().min(u8::MAX as usize) as u8;
        result
    }
}

/// The geometry acoustic rays are cast against. [`PhysicsScene`] is the real one; tests use a
/// fake.
pub trait SurfaceHits: Send + Sync + 'static {
    /// The surfaces `ray` crosses from its start to its end, nearest first, into `out` (cleared
    /// first).
    fn surfaces(&self, ray: &AcousticRay, out: &mut Vec<SurfaceType>);
}

/// Physics' snapshot of one tick, as acoustic geometry.
#[derive(Clone)]
pub struct PhysicsScene {
    query: Arc<SceneQuery>,
    surfaces: Arc<[SurfaceType]>,
    filter: QueryFilter,
    listener: Option<Entity>,
}

/// Hits this close to either end of a ray are contacts, not walls between. A known limit
/// (AUD-16): physics reports one hit per collider, its nearest, so when a triangle mesh's
/// nearest hit falls inside the skin, its farther walls are not seen and the mesh does not
/// occlude. A listener or emitter standing within 2 cm of a mesh wall can hear through the
/// whole mesh; boxes and convex walls are unaffected, since their one hit is the one crossed.
pub const CONTACT_SKIN_M: f32 = 0.02;

thread_local! {
    /// Each thread's scratch hits, so a ray allocates nothing once it has grown.
    static HITS: RefCell<Vec<RayHit>> = const { RefCell::new(Vec::new()) };
}

impl PhysicsScene {
    /// Rays ignore the colliders of `listener` and of each ray's emitter, and hits within
    /// [`CONTACT_SKIN_M`] of either end.
    pub fn new(
        query: Arc<SceneQuery>,
        materials: &MaterialTable,
        filter: QueryFilter,
        listener: Option<Entity>,
    ) -> Self {
        Self {
            query,
            surfaces: surface_types(materials),
            filter,
            listener,
        }
    }

    fn surface(&self, hit: &RayHit) -> SurfaceType {
        self.surfaces
            .get(hit.material.0 as usize)
            .or(self.surfaces.first())
            .copied()
            .unwrap_or_default()
    }
}

/// The surface type of every material, by material id.
fn surface_types(materials: &MaterialTable) -> Arc<[SurfaceType]> {
    (0..materials.len())
        .map(|i| {
            materials
                .get(euc_physics::PhysicsMaterialId(i as u16))
                .surface
        })
        .collect()
}

impl SurfaceHits for PhysicsScene {
    fn surfaces(&self, ray: &AcousticRay, out: &mut Vec<SurfaceType>) {
        out.clear();
        let dir = ray.to.relative_to(ray.from);
        let length = dir.length();
        if !length.is_finite() || length <= 2.0 * CONTACT_SKIN_M {
            return;
        }
        let own = |e: Option<Entity>| e.is_some() && (e == self.listener || e == ray.emitter);
        HITS.with(|hits| {
            let mut hits = hits.borrow_mut();
            self.query
                .raycast_all(&Ray::new(ray.from, dir, length), &self.filter, &mut hits);
            out.extend(
                hits.iter()
                    .filter(|h| !own(h.entity))
                    .filter(|h| {
                        h.distance >= CONTACT_SKIN_M && h.distance <= length - CONTACT_SKIN_M
                    })
                    .map(|h| self.surface(h)),
            );
        });
    }
}

/// Rays per job when [`PhysicsAcoustics`] runs on a job system.
pub const RAYS_PER_JOB: usize = 32;

/// The engine's [`AcousticQuery`] over acoustic geometry: every ray of a batch through
/// [`SurfaceHits`] and the [`TransmissionTable`], on kernel jobs when it has a job system.
/// Results do not depend on the worker count.
pub struct PhysicsAcoustics<S: SurfaceHits> {
    scene: Arc<S>,
    table: Arc<TransmissionTable>,
    jobs: Option<Arc<JobSystem>>,
    surfaces: Vec<SurfaceType>,
}

impl<S: SurfaceHits> PhysicsAcoustics<S> {
    pub fn new(scene: S, table: Arc<TransmissionTable>, jobs: Option<Arc<JobSystem>>) -> Self {
        Self {
            scene: Arc::new(scene),
            table,
            jobs,
            surfaces: Vec::new(),
        }
    }
}

impl<S: SurfaceHits> AcousticQuery for PhysicsAcoustics<S> {
    fn occlusion_batch(&mut self, rays: &[AcousticRay], out: &mut [OcclusionResult]) {
        match &self.jobs {
            Some(jobs) if rays.len() > RAYS_PER_JOB => {
                let scene = Arc::clone(&self.scene);
                let table = Arc::clone(&self.table);
                let results = jobs.for_each_chunk(
                    rays.to_vec(),
                    RAYS_PER_JOB,
                    false,
                    move |chunk: Vec<AcousticRay>| {
                        let mut surfaces = Vec::new();
                        chunk
                            .iter()
                            .map(|ray| {
                                scene.surfaces(ray, &mut surfaces);
                                table.combine(&surfaces)
                            })
                            .collect::<Vec<_>>()
                    },
                );
                for (slot, result) in out.iter_mut().zip(results) {
                    *slot = result;
                }
            }
            _ => {
                for (ray, slot) in rays.iter().zip(out.iter_mut()) {
                    self.scene.surfaces(ray, &mut self.surfaces);
                    *slot = self.table.combine(&self.surfaces);
                }
            }
        }
    }
}

/// The adapter a game keeps beside its [`AudioEngine`].
pub struct AudioWorld {
    pub table: Arc<TransmissionTable>,
    /// Which colliders block sound. Every layer's solids by default; a game should limit it to
    /// its world-geometry layers, so characters, props and projectiles do not muffle what is
    /// behind them (AUD-16).
    pub filter: QueryFilter,
    jobs: Option<Arc<JobSystem>>,
    /// Each synced emitter's last position, for its velocity when it has no [`Velocity`].
    emitters: BTreeMap<u64, WorldPos>,
    listener: Option<(Entity, WorldPos)>,
    /// The physics snapshot and listener the engine's acoustics were last built on.
    attached: Option<(Arc<SceneQuery>, Option<Entity>)>,
}

impl Default for AudioWorld {
    fn default() -> Self {
        Self::new(None)
    }
}

impl AudioWorld {
    pub fn new(jobs: Option<Arc<JobSystem>>) -> Self {
        Self {
            table: Arc::new(TransmissionTable::default()),
            filter: QueryFilter::default(),
            jobs,
            emitters: BTreeMap::new(),
            listener: None,
            attached: None,
        }
    }

    /// The listener entity of the last update.
    pub fn listener(&self) -> Option<Entity> {
        self.listener.map(|(e, _)| e)
    }

    /// Syncs the listener and emitters from `world`, `dt_s` seconds after the last update, and
    /// points the engine's acoustics at the world's newest physics snapshot. Without a
    /// [`PhysicsWorld`] resource, acoustics this adapter attached are taken off again.
    pub fn update(&mut self, world: &World, audio: &mut AudioEngine, dt_s: f32) {
        self.sync(world, audio, dt_s);
        match world.resource::<PhysicsWorld>() {
            Some(physics) => self.attach(physics, audio),
            None => self.detach(audio),
        }
    }

    /// Places the listener and emitters.
    pub fn sync(&mut self, world: &World, audio: &mut AudioEngine, dt_s: f32) {
        let velocity = |e: Entity, now: WorldPos, last: Option<WorldPos>| -> Vec3 {
            if let Some(v) = world.get::<Velocity>(e) {
                return v.linear;
            }
            match last {
                Some(last) if dt_s > 0.0 => now.relative_to(last) * (1.0 / dt_s),
                _ => Vec3::ZERO,
            }
        };

        let listener = QueryState::<(Entity, &AudioListener), With<WorldTransform>>::new(world)
            .iter(world)
            .map(|(e, l)| (e, *l))
            .min_by_key(|(e, l)| (u8::MAX - l.priority, l.split_screen_slot, e.to_bits()));
        // Placed at the drawn pose (NETC-15), moving at the simulated pose's speed: a smoothing
        // offset easing out is not motion, and Doppler on it would bend the pitch.
        self.listener = listener.and_then(|(e, _)| {
            let sim = world.get::<WorldTransform>(e)?.position;
            let t = drawn_transform(world, e)?;
            let last = self.listener.filter(|(was, _)| *was == e).map(|(_, p)| p);
            audio.set_listener(ListenerPose {
                position: t.position,
                forward: t.rotation.rotate(Vec3::FORWARD),
                up: t.rotation.rotate(Vec3::UP),
                velocity: velocity(e, sim, last),
            });
            Some((e, sim))
        });

        let mut seen = BTreeMap::new();
        for (e, emitter, t) in
            QueryState::<(Entity, &AudioEmitter, &WorldTransform)>::new(world).iter(world)
        {
            // Heard where it is drawn, with netcode's smoothing offset if any (NETC-15), at the
            // simulated pose's speed.
            let sim = t.position;
            let t = &drawn_transform(world, e).unwrap_or(*t);
            let last = self.emitters.get(&e.to_bits()).copied();
            audio.set_emitter(
                e,
                EmitterPose {
                    position: t.position,
                    velocity: velocity(e, sim, last),
                    forward: t.rotation.rotate(Vec3::FORWARD),
                    size_m: emitter.size_m,
                },
            );
            seen.insert(e.to_bits(), sim);
        }
        for gone in self.emitters.keys().filter(|k| !seen.contains_key(k)) {
            if let Some(e) = Entity::from_bits(*gone) {
                audio.remove_emitter(e);
            }
        }
        self.emitters = seen;
    }

    /// Points the engine's acoustics at `physics`' newest snapshot, unless they already use it
    /// with the same listener.
    pub fn attach(&mut self, physics: &PhysicsWorld, audio: &mut AudioEngine) {
        let query = physics.query();
        let listener = self.listener();
        if let Some((last, who)) = &self.attached
            && Arc::ptr_eq(last, &query)
            && *who == listener
        {
            return;
        }
        self.attached = Some((Arc::clone(&query), listener));
        let scene = PhysicsScene::new(query, &physics.desc().materials, self.filter, listener);
        audio.set_acoustics(Some(Box::new(PhysicsAcoustics::new(
            scene,
            Arc::clone(&self.table),
            self.jobs.clone(),
        ))));
    }

    /// Takes off the acoustics this adapter attached, if any.
    pub fn detach(&mut self, audio: &mut AudioEngine) {
        if self.attached.take().is_some() {
            audio.set_acoustics(None);
        }
    }
}
