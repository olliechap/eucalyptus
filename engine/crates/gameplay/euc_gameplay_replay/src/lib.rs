//! The replay viewer (GAME-77): watches a file that replication's [`ReplayPlayer`] plays, from
//! behind whoever the player picks or from a camera that flies, and goes to any moment of it.
//!
//! A game that plays a file has a world of its own for it, with gameplay's client side installed,
//! and an app with replication's plugin in the `ReplayPlayback` role. The viewer is a value the
//! game keeps beside them. Each frame, in this order:
//!
//! 1. [`ReplayViewer::ticks`] turns the ticks that are due into the ticks to run.
//! 2. The app runs them, and the game publishes the tick alpha.
//! 3. [`ReplayViewer::update`] moves the camera and resolves the view that is drawn.
//!
//! # Time
//!
//! A pause, a step and a seek are all in what `ticks` returns: 0 stops the whole world, its
//! projectiles, animation and effects with it, and not only what the file holds. A seek lands
//! within one frame, playing or not. It runs [`LANDING_TICKS`], the file held after the first:
//! every entity is made anew, and a rider's body and seat come a tick after its vehicle's.
//!
//! # Who is followed
//!
//! An entity by its id in the file ([`NetEntity`]), which stays the same over a seek though the
//! entity in the world does not. It need not be the id the live session had. While the file has no
//! such entity, before it came or after it went, the view stays where it was.
//!
//! # Locks
//!
//! [`ReplayViewer::update`] has the world and locks the player; replication's tick callback locks
//! them the other way round. Call the viewer on the thread that steps the app.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_ecs::{Entity, World};
use euc_gameplay::camera::{
    resolve_views, CameraError, CameraParams, CameraRig, CameraView, FreeCamera, FreeCameraInput,
    FreeCameraParams, FreeCameraRange, ViewArbiter, ViewArbitration, ViewBlend, ViewCandidate,
    ViewKind,
};
use euc_gameplay::{CameraPresentation, CharacterMovement, FramePresenter};
use euc_input::{LatchedView, ViewAngles};
use euc_math::{det, Quat, Vec3};
use euc_physics::{
    drawn_transform, publish_tick_alpha, OverlapHit, PhysicsWorld, QueryFilter, ShapeRef,
};
use euc_replication::{NetEntity, ReplayPlayer};

/// The ticks that a seek runs: one that lands, and one for what depends on what the first made.
pub const LANDING_TICKS: u32 = 2;

/// How far up or down a camera that follows turns, radians.
const MAX_PITCH: f32 = 1.4;
/// The view's middle nearer than this to something solid is in it, metres.
const INSIDE_M: f32 = 1e-3;

/// Why the viewer did not start, or did not fly.
#[derive(thiserror::Error, Debug)]
pub enum ReplayViewError {
    #[error("the player has no file open: call `ReplayPlayer::open` first")]
    NoFile,
    #[error("the file holds no complete tick")]
    Empty,
    #[error("the file has {file} ticks a second and the world {world}")]
    TickRate { file: u32, world: u32 },
    #[error("the world has no `ViewArbiter` to give the replay camera the view")]
    NoArbiter,
    #[error("the world's cameras move on the tick: insert `CameraPresentation::Frame`")]
    NotPerFrame,
    #[error("the world has no physics to keep the camera out of walls")]
    NoPhysics,
    #[error("a camera of a higher priority has the view")]
    Outranked,
    #[error("the camera has drawn nothing yet, so there is nowhere to start")]
    NoView,
    #[error("the view is outside the range the camera may fly in")]
    OutsideRange,
    #[error("the view is inside something solid, and the camera could not leave it")]
    InsideSolid,
    #[error(transparent)]
    Camera(#[from] CameraError),
}

/// Where a camera that follows looks from. What the player turns it by is added to either. A
/// recording holds no player's own look, so there is no view through someone's eyes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReplayLook {
    /// From behind: it turns as the followed one does, on foot or in a seat.
    #[default]
    Behind,
    /// Always the same way: only the player turns it.
    Around,
}

#[derive(Clone, Copy, Debug)]
struct Flying {
    camera: FreeCamera,
    params: FreeCameraParams,
    range: FreeCameraRange,
}

/// What this frame's ticks are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ran {
    Nothing,
    Played,
    Landed,
}

/// A camera and a time line over a file. See the module docs.
pub struct ReplayViewer {
    player: Arc<Mutex<ReplayPlayer>>,
    /// The file's first and last tick, and its ticks a second.
    first: u64,
    last: u64,
    rate: u32,
    paused: bool,
    seek: Option<u64>,
    steps: u32,
    ran: Ran,
    camera: Entity,
    params: CameraParams,
    look: ReplayLook,
    turned: ViewAngles,
    follow: Option<NetEntity>,
    flying: Option<Flying>,
    inside: Vec<OverlapHit>,
}

impl std::fmt::Debug for ReplayViewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplayViewer")
            .field("first", &self.first)
            .field("last", &self.last)
            .field("paused", &self.paused)
            .field("follow", &self.follow)
            .field("flying", &self.flying.is_some())
            .finish_non_exhaustive()
    }
}

impl ReplayViewer {
    /// Takes the view for the file that `player` has open, and starts it at its first tick. It
    /// follows the first pawn it finds until it is told whom.
    ///
    /// The world has a [`ViewArbiter`], physics at the file's tick rate, and
    /// [`CameraPresentation::Frame`]. On an error nothing has changed. For another file,
    /// [`close`](Self::close) this one and make another.
    pub fn new(
        world: &mut World,
        player: Arc<Mutex<ReplayPlayer>>,
        params: CameraParams,
    ) -> Result<Self, ReplayViewError> {
        params.validate()?;
        let per_frame = world.resource::<CameraPresentation>() == Some(&CameraPresentation::Frame);
        if !per_frame {
            return Err(ReplayViewError::NotPerFrame);
        }
        let hz = world
            .resource::<PhysicsWorld>()
            .ok_or(ReplayViewError::NoPhysics)?
            .desc()
            .tick_hz;
        let (first, last, rate) = {
            let mut player = lock(&player);
            let reader = player.reader_mut().ok_or(ReplayViewError::NoFile)?;
            let first = reader.first_tick().ok_or(ReplayViewError::Empty)?;
            let last = reader.last_tick().ok_or(ReplayViewError::Empty)?;
            (first, last, u32::from(reader.header().tick_rate))
        };
        if rate != hz {
            return Err(ReplayViewError::TickRate {
                file: rate,
                world: hz,
            });
        }
        let camera = take_view(world, None, Some(rig(&params)), None)?;
        Ok(Self {
            player,
            first,
            last,
            rate,
            paused: false,
            seek: Some(first),
            steps: 0,
            ran: Ran::Nothing,
            camera,
            params,
            look: ReplayLook::default(),
            turned: ViewAngles::default(),
            follow: None,
            flying: None,
            inside: Vec::new(),
        })
    }

    /// Gives the view back, in one cut, to the camera that has it without this one. The world
    /// keeps what the file last put in it.
    pub fn close(self, world: &mut World) {
        let _ = world.despawn(self.camera);
        choose(world);
        resolve_views(world);
    }

    /// The entity whose view is drawn. It is another one after each change between following and
    /// flying.
    pub fn camera(&self) -> Entity {
        self.camera
    }

    // The time line.

    /// The first recorded tick.
    pub fn first_tick(&self) -> u64 {
        self.first
    }

    /// The last recorded tick.
    pub fn last_tick(&self) -> u64 {
        self.last
    }

    /// The tick that is shown, or that a seek is on its way to.
    pub fn tick(&self) -> u64 {
        self.seek
            .or_else(|| lock(&self.player).tick())
            .unwrap_or(self.first)
    }

    /// How long the file is, seconds.
    pub fn length_s(&self) -> f64 {
        self.seconds(self.last)
    }

    /// How far into the file [`tick`](Self::tick) is, seconds.
    pub fn time_s(&self) -> f64 {
        self.seconds(self.tick())
    }

    fn seconds(&self, tick: u64) -> f64 {
        tick.saturating_sub(self.first) as f64 / f64::from(self.rate)
    }

    /// Goes to `tick`, or the nearest the file has, on the next frame. It goes on playing if it
    /// was. The last of several in a frame is the one that counts, so a time line may call it on
    /// every move of the mouse.
    pub fn seek(&mut self, tick: u64) {
        self.steps = 0;
        self.seek = Some(tick.clamp(self.first, self.last));
    }

    /// [`seek`](Self::seek), by seconds from the start of the file.
    pub fn seek_s(&mut self, seconds: f64) {
        // A cast takes what is not a tick, negative or not a number, to the nearest that is.
        let ticks = (seconds * f64::from(self.rate)).round() as u64;
        self.seek(self.first.saturating_add(ticks));
    }

    /// Pauses, and goes `by` ticks on, or back where it is negative. On, it plays them; back is a
    /// seek.
    pub fn step(&mut self, by: i32) {
        self.paused = true;
        let ahead = i64::from(self.steps) + i64::from(by);
        if ahead >= 0 {
            self.steps = ahead as u32;
        } else {
            self.seek(self.tick().saturating_sub(ahead.unsigned_abs()));
        }
    }

    /// Stops the world from the next frame on.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Plays on. At the end of the file it starts again.
    pub fn resume(&mut self) {
        self.paused = false;
        if self.ended() {
            self.seek(self.first);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Whether the file's last tick is shown.
    pub fn ended(&self) -> bool {
        self.seek.is_none() && (lock(&self.player).ended() || self.tick() >= self.last)
    }

    /// Why playing stopped by itself, or a seek did not land: the file is damaged there. The
    /// viewer is then paused; the rest of the file may still play after a seek, and the error is
    /// gone once one lands.
    pub fn error(&self) -> Option<String> {
        lock(&self.player).last_error().map(str::to_owned)
    }

    /// How many ticks the world runs this frame, of the `due` ones that the clock has: none while
    /// paused and at the end, and for a step or a seek as many as it takes, whatever is due. Call
    /// it once a frame and run exactly that many.
    ///
    /// Each plays one recorded tick. A file that leaves tick numbers out so plays faster there than
    /// [`length_s`](Self::length_s) has it.
    pub fn ticks(&mut self, due: u32) -> u32 {
        let mut player = lock(&self.player);
        if let Some(tick) = self.seek.take() {
            // Held, it applies the seek and then nothing.
            player.pause();
            player.seek(tick);
            self.ran = Ran::Landed;
            return LANDING_TICKS;
        }
        let left = match player.tick() {
            Some(at) if !player.ended() => self.last.saturating_sub(at),
            // At the end, or nowhere, after a seek into a damaged part.
            _ => 0,
        };
        let wanted = if self.steps > 0 {
            std::mem::take(&mut self.steps)
        } else if self.paused {
            0
        } else {
            due
        };
        let ticks = u64::from(wanted).min(left) as u32;
        if ticks == 0 {
            player.pause();
            self.ran = Ran::Nothing;
        } else {
            player.resume();
            self.ran = Ran::Played;
        }
        ticks
    }

    /// Whether this frame's ticks landed a seek. Every message since the file's last keyframe
    /// before that tick came in one of them: a game drops the shots and sounds it made of them,
    /// and clears the effects it had.
    pub fn landed(&self) -> bool {
        self.ran == Ran::Landed
    }

    // Who is followed, and from where.

    /// The pawns in the world now, by their ids in the file, in order.
    pub fn targets(&self, world: &World) -> Vec<NetEntity> {
        let player = lock(&self.player);
        let mut found: Vec<NetEntity> = pawns(world, &player).collect();
        found.sort_unstable();
        found
    }

    /// Whom the camera follows; `None` while it flies, or before there was anyone.
    pub fn followed(&self) -> Option<NetEntity> {
        self.follow.filter(|_| self.flying.is_none())
    }

    /// Follows `id`: a pawn, one in a seat with the seat's camera, or anything else that has a
    /// place, such as a vehicle.
    pub fn follow(&mut self, world: &mut World, id: NetEntity) -> Result<(), ReplayViewError> {
        if self.flying.is_some() {
            let camera = take_view(world, Some(self.camera), Some(rig(&self.params)), None)?;
            self.camera = camera;
            self.flying = None;
        }
        self.follow = Some(id);
        Ok(())
    }

    /// Follows the pawn after the followed one in [`targets`](Self::targets), and after the last
    /// the first.
    pub fn follow_next(&mut self, world: &mut World) -> Result<(), ReplayViewError> {
        self.follow_beside(world, 1)
    }

    /// Follows the one before.
    pub fn follow_previous(&mut self, world: &mut World) -> Result<(), ReplayViewError> {
        self.follow_beside(world, -1)
    }

    fn follow_beside(&mut self, world: &mut World, by: isize) -> Result<(), ReplayViewError> {
        let targets = self.targets(world);
        let id = match self.follow {
            None => targets.first(),
            Some(now) => {
                // Between its neighbours, if it is not there.
                let (at, by) = match targets.binary_search(&now) {
                    Ok(at) => (at as isize, by),
                    Err(at) => (at as isize, by.min(0)),
                };
                (at + by)
                    .checked_rem_euclid(targets.len() as isize)
                    .and_then(|at| targets.get(at as usize))
            }
        };
        match id {
            Some(&id) => self.follow(world, id),
            None => Ok(()),
        }
    }

    pub fn look(&self) -> ReplayLook {
        self.look
    }

    /// Changes how the camera follows. The picture stays as it is where the new way allows it:
    /// from [`Behind`](ReplayLook::Behind) to [`Around`](ReplayLook::Around) it goes on looking
    /// where it did, and the other way it goes behind.
    pub fn set_look(&mut self, world: &World, look: ReplayLook) {
        if look == self.look {
            return;
        }
        self.look = look;
        self.turned.yaw = match look {
            ReplayLook::Behind => 0.0,
            ReplayLook::Around => world
                .get::<CameraView>(self.camera)
                .map_or(0.0, |view| yaw_of(view.rotation)),
        };
    }

    /// Flies from the view drawn now, in `range`, whether the file plays or not. Only what does
    /// not move stops it: a car drives through it. It refuses a view inside a solid, which it
    /// could not leave. On an error nothing has changed.
    pub fn fly(
        &mut self,
        world: &mut World,
        range: FreeCameraRange,
        params: FreeCameraParams,
    ) -> Result<(), ReplayViewError> {
        params.validate()?;
        range.validate()?;
        let view = *world
            .get::<CameraView>(self.camera)
            .ok_or(ReplayViewError::NoView)?;
        if !range.contains(view.position) {
            return Err(ReplayViewError::OutsideRange);
        }
        let query = world
            .resource::<PhysicsWorld>()
            .ok_or(ReplayViewError::NoPhysics)?
            .query();
        let solids = still().layers(params.collision_layers);
        let middle = ShapeRef::sphere(INSIDE_M);
        query.overlap(
            &middle,
            view.position,
            Quat::IDENTITY,
            &solids,
            &mut self.inside,
        );
        if !self.inside.is_empty() {
            return Err(ReplayViewError::InsideSolid);
        }
        let camera = FreeCamera::from_view(&view);
        self.camera = take_view(world, Some(self.camera), None, Some(camera.view()))?;
        self.flying = Some(Flying {
            camera,
            params,
            range,
        });
        Ok(())
    }

    /// Moves the camera by one frame of `dt` real seconds and resolves the view. Call it every
    /// frame, after its ticks and after the tick alpha is published, instead of `presenter`'s own
    /// `present`.
    ///
    /// `input` turns a camera that follows and flies one that flies. While the world stands still
    /// it is drawn as its newest tick has it.
    pub fn update(
        &mut self,
        world: &mut World,
        presenter: &mut FramePresenter,
        input: &FreeCameraInput,
        dt: f32,
    ) {
        let target = {
            let player = lock(&self.player);
            // The player stops itself when a tick is damaged. A seek holds it anyway, and clears
            // the error when it lands.
            self.paused |= match self.ran {
                Ran::Nothing => false,
                Ran::Played => player.is_paused(),
                Ran::Landed => player.last_error().is_some(),
            };
            if self.follow.is_none() {
                self.follow = pawns(world, &player).min();
            }
            self.follow.and_then(|id| player.client().map().entity(id))
        };
        if self.paused || self.ended() {
            publish_tick_alpha(world, 1.0, 0, 0);
        }
        if self.landed()
            && let Some(candidate) = world.get_mut::<ViewCandidate>(self.camera)
        {
            // The scene jumps, wherever the camera is.
            candidate.cut();
        }
        let look = if let Some(flying) = &mut self.flying {
            fly(world, self.camera, flying, input, dt);
            None
        } else {
            let known = |v: f32| if v.is_finite() { v } else { 0.0 };
            let turned = &mut self.turned;
            turned.yaw = wrapped(turned.yaw - known(input.turn_right));
            turned.pitch = (turned.pitch + known(input.turn_up)).clamp(-MAX_PITCH, MAX_PITCH);
            if let Some(rig) = world.get_mut::<CameraRig>(self.camera) {
                // Nobody, or one that is not there now: the rig then leaves the view as it is.
                rig.target = target;
            }
            let ahead = match self.look {
                ReplayLook::Around => 0.0,
                ReplayLook::Behind => target
                    .and_then(|target| drawn_transform(world, target))
                    .map_or(0.0, |drawn| yaw_of(drawn.rotation)),
            };
            let view = ViewAngles {
                yaw: wrapped(ahead + self.turned.yaw),
                pitch: self.turned.pitch,
            };
            Some(LatchedView {
                view,
                ..LatchedView::default()
            })
        };
        presenter.present_looking(world, dt, look.map(|look| (self.camera, look)));
    }
}

fn lock(player: &Mutex<ReplayPlayer>) -> MutexGuard<'_, ReplayPlayer> {
    player.lock().unwrap_or_else(PoisonError::into_inner)
}

fn pawns<'a>(world: &'a World, player: &'a ReplayPlayer) -> impl Iterator<Item = NetEntity> + 'a {
    player
        .client()
        .map()
        .iter()
        .filter(|(_, e)| world.get::<CharacterMovement>(*e).is_some())
        .map(|(id, _)| id)
}

/// What stops a camera that flies: what does not move.
fn still() -> QueryFilter {
    QueryFilter::default().static_only()
}

fn rig(params: &CameraParams) -> CameraRig {
    CameraRig {
        params: *params,
        ..CameraRig::default()
    }
}

/// The yaw `rotation` looks along.
fn yaw_of(rotation: Quat) -> f32 {
    let ahead = rotation.rotate(-Vec3::Z);
    det::atan2(-ahead.x, -ahead.z)
}

fn wrapped(yaw: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (yaw + PI).rem_euclid(TAU) - PI
}

/// Lets the arbiter choose at no time passed, since a world that stands still runs no tick to
/// choose on, and cuts to what it chose.
fn choose(world: &mut World) {
    ViewArbitration::new().run(world, 0.0);
    if let Some(arbiter) = world.resource_mut::<ViewArbiter>() {
        arbiter.cut();
    }
}

/// Makes the replay's camera and gives it the view, in place of `old`. If something else keeps the
/// view, nothing has changed.
fn take_view(
    world: &mut World,
    old: Option<Entity>,
    rig: Option<CameraRig>,
    view: Option<CameraView>,
) -> Result<Entity, ReplayViewError> {
    let arbiter = world
        .resource::<ViewArbiter>()
        .ok_or(ReplayViewError::NoArbiter)?
        .clone();
    let camera = world.spawn();
    // A fresh entity takes any component.
    if let Some(rig) = rig {
        let _ = world.insert(camera, rig);
    }
    if let Some(view) = view {
        let _ = world.insert(camera, view);
    }
    let candidate = ViewCandidate::new(ViewKind::Replay).with_blend_in(ViewBlend::CUT);
    let _ = world.insert(camera, candidate);
    let enable = |world: &mut World, on| {
        if let Some(old) = old.and_then(|old| world.get_mut::<ViewCandidate>(old)) {
            old.enabled = on;
        }
    };
    enable(world, false);
    ViewArbitration::new().run(world, 0.0);
    let won = world
        .resource::<ViewArbiter>()
        .and_then(ViewArbiter::active)
        .is_some_and(|(active, _)| active == camera);
    if !won {
        enable(world, true);
        let _ = world.despawn(camera);
        world.insert_resource(arbiter);
        return Err(ReplayViewError::Outranked);
    }
    if let Some(old) = old {
        let _ = world.despawn(old);
    }
    Ok(camera)
}

/// Flies the camera one frame and writes its view.
fn fly(world: &mut World, camera: Entity, flying: &mut Flying, input: &FreeCameraInput, dt: f32) {
    let Some(query) = world.resource::<PhysicsWorld>().map(PhysicsWorld::query) else {
        return;
    };
    let view = flying
        .camera
        .update(&query, &still(), &flying.params, &flying.range, input, dt);
    if let Some(drawn) = world.get_mut::<CameraView>(camera) {
        *drawn = view;
    }
}
