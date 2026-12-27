//! The engine's frame presentation driver (GAME-29): a windowed client gets a camera view on
//! every rendered frame with no game code.
//!
//! [`FramePresentationPlugin`] puts [`CameraPresentation::Frame`] in the world and registers
//! three things with the kernel's frame loop:
//!
//! - physics' tick interpolation ([`euc_physics::TickInterpolationPlugin`]), unless the app
//!   already has it, so there is one record of the previous poses a tick and never two;
//! - [`record_presentation`](crate::record_presentation) as each tick begins, at [`RECORD_PRESENTATION_ORDER`], before
//!   netcode's prediction steps the local pawn;
//! - [`present_frame`] in `LateLatch` at [`PRESENT_ORDER`], after `input.late_latch` (0) has
//!   latched the look and physics has published the frame's alpha (-100), and before `Extract`.
//!
//! So the mode follows from whether a frame driver exists. A world without the plugin stays on
//! [`CameraPresentation::Tick`]: headless, bot, scenario and agent session worlds, and every
//! determinism run. A dedicated server never installs it: it has no frames to present.
//!
//! # Lock order
//!
//! The driver locks the input runtime, copies the latched look out, and releases it; only
//! then does it lock the world. It never holds both, so it cannot deadlock with a tick
//! callback that takes them in the other order.
//!
//! # State hashes
//!
//! `CameraRig` and `CameraView` are reflected, so they are in `snapshot_ron` and a state hash,
//! and under frame presentation their lag state depends on the frame rate. State hashes and
//! determinism checks are therefore taken from worlds without this plugin (`Tick`), where the
//! rigs move once a tick.

use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, QueryState, Resource, With, World};
use euc_input::{InputRuntime, LatchedView, PlayerSlot};
use euc_kernel::{App, EnginePlugin, FramePhase};

use crate::camera::CameraRig;
use crate::present::{
    present_cameras, present_rigs, presents_frames, CameraPresentation, PresentationRecorder,
    RECORD_PRESENTATION_ORDER,
};
use crate::shake::{apply_feed, ShakeSettingsFeed};
use crate::{ControllerKind, PlayerController};

/// The plugin's name in the app.
pub const FRAME_PRESENTATION_PLUGIN: &str = "gameplay.frame_presentation";
/// The name of physics' tick interpolation plugin, which this one installs when it is absent.
const TICK_INTERPOLATION_PLUGIN: &str = "physics.tick_interpolation";
/// The order of the `LateLatch` callback that presents: after `input.late_latch` at 0.
pub const PRESENT_ORDER: i32 = 100;

/// How long a world on [`CameraPresentation::Frame`] has gone without a present, in ticks.
/// The `gameplay.camera` system counts; [`present_cameras`] clears the count. After a second
/// of ticks with no present it logs one warning: frame presentation is on, but nothing is
/// presenting, so the cameras are frozen. Cosmetic and never reflected: in no snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentWatch {
    pub ticks_without_present: u32,
    /// The warning was logged. It is logged once in a world's life.
    pub warned: bool,
}

impl Resource for PresentWatch {}

impl PresentWatch {
    /// Counts a tick with frame presentation on, and warns once after `tick_rate` of them with
    /// no present between: what `gameplay.camera` does each tick on
    /// [`CameraPresentation::Frame`]. Returns whether this call logged the warning. Inserts
    /// the resource the first time and counts in place after, so a tick allocates nothing.
    pub fn count_tick(world: &mut World, tick_rate: u32) -> bool {
        count_tick_without_present(world, tick_rate)
    }
}

pub(crate) fn count_tick_without_present(world: &mut World, tick_rate: u32) -> bool {
    if world.resource::<PresentWatch>().is_none() {
        world.insert_resource(PresentWatch::default());
    }
    let Some(watch) = world.resource_mut::<PresentWatch>() else {
        return false;
    };
    watch.ticks_without_present = watch.ticks_without_present.saturating_add(1);
    let warn = !watch.warned && watch.ticks_without_present >= tick_rate.max(1);
    if warn {
        watch.warned = true;
        tracing::warn!(
            ticks = watch.ticks_without_present,
            "camera presentation is set to Frame but nothing has presented for a second: the \
             cameras are not moving. Install FramePresentationPlugin on the client's frame loop \
             or call present_cameras each frame"
        );
    }
    warn
}

/// Clears the count: a present ran.
pub(crate) fn note_present(world: &mut World) {
    if let Some(watch) = world.resource_mut::<PresentWatch>() {
        watch.ticks_without_present = 0;
    }
}

/// The rig the look player sees through: the camera rig of the local human controller for
/// `slot`. Local human controllers are taken in player id order, so slot 0 is the first.
/// `None` when there is no such controller or it has no rig. [`FramePresenter::look_rig`] is
/// the same without allocating.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub fn look_rig(world: &World, slot: PlayerSlot) -> Option<Entity> {
    let mut local: Vec<(u64, Entity)> = world
        .entities_with::<PlayerController>()
        .into_iter()
        .filter_map(|e| local_human(world.get::<PlayerController>(e)?, e))
        .collect();
    rig_of_slot(world, &mut local, slot)
}

fn local_human(controller: &PlayerController, e: Entity) -> Option<(u64, Entity)> {
    (controller.kind == ControllerKind::LocalHuman).then_some((controller.player.0, e))
}

/// Sorts the local human controllers and picks `slot`'s rig.
fn rig_of_slot(world: &World, local: &mut [(u64, Entity)], slot: PlayerSlot) -> Option<Entity> {
    local.sort_unstable_by_key(|(player, e)| (*player, e.to_bits()));
    let (_, controller) = *local.get(usize::from(slot.0))?;
    let rig = world
        .get::<PlayerController>(controller)?
        .camera_rig
        .unwrap_or(controller);
    world.get::<CameraRig>(rig).map(|_| rig)
}

/// One rendered frame of camera presentation: every rig moves by `frame_dt` seconds, and the
/// look player's rig ([`look_rig`]) looks along `look`, the view input latched this frame
/// (`LookLatch::player` and `LookLatch::latched`). A client with a frame loop of its own calls
/// it once a frame, after input's late latch and before it extracts the frame; one that calls
/// it every frame keeps a [`FramePresenter`], which does the same without allocating. It does
/// nothing in a world that is not on [`CameraPresentation::Frame`].
pub fn present_frame(world: &mut World, frame_dt: f32, look: Option<(PlayerSlot, LatchedView)>) {
    let latched = look.and_then(|(slot, view)| Some((look_rig(world, slot)?, view)));
    present_cameras(
        world,
        frame_dt,
        latched.as_ref().map(|(rig, view)| (*rig, view)),
    );
}

/// [`present_frame`] with cached queries and scratch lists, so a steady frame allocates nothing
/// (GAME-52). What the plugin calls each frame; a client with a frame loop of its own keeps
/// one per world.
#[derive(Default)]
pub struct FramePresenter {
    rigs: Option<QueryState<Entity, With<CameraRig>>>,
    controllers: Option<QueryState<(Entity, &'static PlayerController)>>,
    found: Vec<Entity>,
    local: Vec<(u64, Entity)>,
    /// The shake feed's value last written into the world.
    shake_seen: u64,
    /// Writes the animation LOD viewer after the rigs move (ANIM-18).
    viewer: crate::anim_lod::ViewerWriter,
}

impl std::fmt::Debug for FramePresenter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FramePresenter").finish_non_exhaustive()
    }
}

impl FramePresenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// What [`look_rig`] returns, from the cached query.
    pub fn look_rig(&mut self, world: &World, slot: PlayerSlot) -> Option<Entity> {
        let controllers = self
            .controllers
            .get_or_insert_with(|| QueryState::new(world));
        self.local.clear();
        self.local.extend(
            controllers
                .iter(world)
                .filter_map(|(e, controller)| local_human(controller, e)),
        );
        rig_of_slot(world, &mut self.local, slot)
    }

    /// What [`present_frame`] does.
    pub fn present(
        &mut self,
        world: &mut World,
        frame_dt: f32,
        look: Option<(PlayerSlot, LatchedView)>,
    ) {
        if !presents_frames(world) {
            return;
        }
        let latched = look.and_then(|(slot, view)| Some((self.look_rig(world, slot)?, view)));
        self.present_looking(world, frame_dt, latched);
    }

    /// [`Self::present`] with the look given for a rig by its entity, whoever steers it: a camera
    /// that belongs to no player, such as the replay viewer's (GAME-77).
    pub fn present_looking(
        &mut self,
        world: &mut World,
        frame_dt: f32,
        latched: Option<(Entity, LatchedView)>,
    ) {
        if !presents_frames(world) {
            return;
        }
        let rigs = self.rigs.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        self.found.extend(rigs.iter(world));
        self.found.sort_unstable_by_key(|e| e.to_bits());
        present_rigs(
            world,
            &self.found,
            frame_dt,
            latched.as_ref().map(|(rig, view)| (*rig, view)),
        );
        self.viewer.write(world);
    }

    /// Writes `feed`'s settings into the world's [`ShakeSettings`](crate::camera::ShakeSettings)
    /// when they changed since the last call; before anything is published it leaves the
    /// resource alone. The plugin calls it before each present, so a published change is drawn
    /// on the next frame.
    pub fn apply_shake_settings(&mut self, world: &mut World, feed: &ShakeSettingsFeed) {
        apply_feed(world, feed, &mut self.shake_seen);
    }
}

/// Frame presentation under the kernel's frame loop, for a windowed client's world. See the
/// module docs. A server never installs it.
pub struct FramePresentationPlugin {
    pub world: Arc<Mutex<World>>,
    /// The input runtime whose late-latched look the local player's camera follows. Without
    /// one every rig looks along its pawn's tick view.
    pub input: Option<Arc<Mutex<InputRuntime>>>,
    /// The player's shake settings: the driver writes what is published here into the world's
    /// `ShakeSettings` before the next frame presents (GAME-52). Hand a clone to whatever
    /// applies the player's settings, as [`FramePresentationPlugin::shake_settings`] says.
    pub shake_settings: ShakeSettingsFeed,
}

impl FramePresentationPlugin {
    pub fn new(world: Arc<Mutex<World>>, input: Option<Arc<Mutex<InputRuntime>>>) -> Self {
        Self {
            world,
            input,
            shake_settings: ShakeSettingsFeed::new(),
        }
    }

    /// The feed the driver reads the player's shake settings from. A windowed client publishes
    /// into it on every settings apply, once at start and after each change, with
    /// `client.on_settings_applied(move |get| feed.publish_from(get))`; a game that applies
    /// settings itself calls [`ShakeSettingsFeed::publish_resolved`].
    pub fn shake_settings(&self) -> ShakeSettingsFeed {
        self.shake_settings.clone()
    }
}

impl EnginePlugin for FramePresentationPlugin {
    fn name(&self) -> &'static str {
        FRAME_PRESENTATION_PLUGIN
    }

    fn build(&self, app: &mut App) {
        // One record of the previous poses a tick: install physics' plugin only when the game
        // has not. A game that adds it after this one is refused by the app as a duplicate.
        if !app.plugins().contains(&TICK_INTERPOLATION_PLUGIN) {
            let _ = app.add_plugin(&euc_physics::TickInterpolationPlugin::new(Arc::clone(
                &self.world,
            )));
        }
        if let Ok(mut world) = self.world.lock() {
            world.insert_resource(CameraPresentation::Frame);
            world.insert_resource(PresentWatch::default());
        }
        let world = Arc::clone(&self.world);
        let mut recorder = PresentationRecorder::new();
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            RECORD_PRESENTATION_ORDER,
            "gameplay.record_presentation",
            move |_| {
                if let Ok(mut world) = world.lock() {
                    recorder.record(&mut world);
                }
            },
        );
        let world = Arc::clone(&self.world);
        let input = self.input.clone();
        let feed = self.shake_settings.clone();
        let mut presenter = FramePresenter::new();
        app.frame_loop_mut().add_phase_callback(
            FramePhase::LateLatch,
            PRESENT_ORDER,
            "gameplay.present_cameras",
            move |ctx| {
                // The input runtime first, released before the world is locked: never both.
                let look = input.as_ref().and_then(|input| {
                    let runtime = input.lock().ok()?;
                    let look = runtime.look.as_ref()?;
                    Some((look.player, look.latched()))
                });
                if let Ok(mut world) = world.lock() {
                    presenter.apply_shake_settings(&mut world, &feed);
                    presenter.present(&mut world, ctx.frame.dt as f32, look);
                }
            },
        );
    }
}
