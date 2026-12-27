//! The animation LOD viewer from the camera (ANIM-18), and the pins that keep an offline world's
//! simulation off it (ANIM-22).
//!
//! The camera's owner writes `euc_animation`'s [`AnimLodViewer`]: `gameplay.camera` on the
//! tick under [`CameraPresentation::Tick`](crate::CameraPresentation), and the frame presenter
//! ([`present_cameras`](crate::present_cameras), [`FramePresenter`](crate::FramePresenter))
//! under `Frame`, each right after it moves the rigs. Far characters then evaluate at Half or
//! Quarter. The resource is written in place, and the cameras are found through a cached
//! query, so a steady tick or frame allocates nothing.
//!
//! Only a world with a [`CameraLodViewer`] gets a viewer. [`GameplayPlugin`](crate::GameplayPlugin)
//! puts one in every world not already marked [`NetworkedAnimLod`], so an offline world has one
//! too (ANIM-22); there is no setting.
//! A game that wants no viewer removes the `CameraLodViewer` (and the `AnimLodViewer` too once
//! a tick has written one), as on a client, and every character then runs at Full. `anim.lod_distances_m.*` tune where the rates change.
//!
//! An offline viewer changes no simulated state, because `gameplay.anim_lod_pin`
//! ([`ANIM_LOD_PIN`]), immediately before `anim.evaluate`, pins at Full every character the
//! simulation reads from its animation:
//! - every pawn `gameplay.movement` steps (its root motion feeds the step, and a melee owner's
//!   notifies open its hit window), by the same test the step uses;
//! - every character a [`HitZoneCollider`] is posed from (its `owner`, and the `ChildOf` parent
//!   of the zone's collider).
//!
//! Only characters that are neither run at a reduced rate: those are cosmetic. A pin it set is
//! marked, and it goes when the character no longer needs it (its hit zones are removed, say),
//! and the character drops to its distance rate. A character that already has an [`AnimLodPin`]
//! (a game's own, at any rate) is left alone, and a game's pin is never removed. A game system
//! that reads another character's pose, notifies or root motion pins it with its own
//! `AnimLodPin`. With these pins a run's movement, damage and notifies are the same wherever
//! the camera is, so offline determinism and replays hold.
//!
//! A networked world is different. `euc_gameplay_net` inserts [`NetworkedAnimLod`] on both
//! sides, and the offline pins then stand down: a server removes the `CameraLodViewer` (it
//! evaluates every character at Full, dedicated or listen), or never gets one when
//! `GameplayNetPlugin` was installed first (GAME-56), and on a client
//! `gameplay_net.anim_lod_pin` owns the pins (the predicted pawns; remote pawns make no root
//! motion and follow the server).
//!
//! The active camera is the [`CameraView`] of the first rig, in entity order, that follows one
//! of [`CameraLodViewer::focus`] (its `target`, or its controller's pawn); without one, the
//! first `CameraView` in entity order. The photo camera (GAME-75) is never it. With no camera the viewer is removed and every
//! character runs at Full.
//!
//! Under `Frame` the viewer follows the frame rate, so the reduced-rate choice for unpinned
//! characters can change between ticks. That is cosmetic: pinned characters run at Full
//! whatever the viewer, remote pawns make no root motion and are driven by the server's state,
//! and state hashes are taken from `Tick` worlds (GAME-29).

use euc_animation::{AnimGraphInstance, AnimLod, AnimLodPin, AnimLodViewer};
use euc_ecs::{ChildOf, Component, Entity, QueryState, Resource, With, World};
use euc_math::WorldPos;

use crate::camera::{CameraRig, CameraView, ViewCandidate, ViewKind};
use crate::{CharacterMovement, HitZoneCollider, PlayerController};

/// The world system, immediately before `anim.evaluate`, that pins the characters an offline
/// world's simulation reads from their animation at Full (ANIM-22). See the module docs.
pub const ANIM_LOD_PIN: &str = "gameplay.anim_lod_pin";

/// Marks a networked world, on either side: `gameplay.anim_lod_pin` stands down and removes any
/// pin it set. `euc_gameplay_net` inserts it; netcode keeps a client's pins and a server has no
/// viewer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkedAnimLod;

impl Resource for NetworkedAnimLod {}

/// Opts a world into an animation LOD viewer from its camera. `focus` names the pawns whose
/// rig is the active camera (on a networked client, the predicted pawns; `euc_gameplay_net`
/// keeps the list), sorted by `to_bits`. Write it in place: [`CameraLodViewer::set_focus`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CameraLodViewer {
    focus: Vec<Entity>,
}

impl Resource for CameraLodViewer {}

impl CameraLodViewer {
    pub fn new() -> Self {
        Self::default()
    }

    /// The pawns whose rig is the active camera, sorted.
    pub fn focus(&self) -> &[Entity] {
        &self.focus
    }

    /// Replaces the focus with `pawns`, sorted; keeps the list's capacity.
    pub fn set_focus(&mut self, pawns: impl IntoIterator<Item = Entity>) {
        self.focus.clear();
        self.focus.extend(pawns);
        self.focus.sort_unstable_by_key(|e| e.to_bits());
        self.focus.dedup();
    }
}

/// Every camera with a view, and what it is as a candidate for the active one.
type ViewerCameras = QueryState<(Entity, &'static CameraView, Option<&'static ViewCandidate>)>;

/// Writes the viewer, with its camera query cached. `gameplay.camera` and the frame presenter
/// each keep one.
#[derive(Default)]
pub(crate) struct ViewerWriter {
    cameras: Option<ViewerCameras>,
}

impl ViewerWriter {
    /// Sets or removes [`AnimLodViewer`] from the active camera. Does nothing in a world with
    /// no [`CameraLodViewer`].
    pub(crate) fn write(&mut self, world: &mut World) {
        let Some(at) = self.active_camera(world) else {
            return;
        };
        match at {
            Some(at) => match world.resource_mut::<AnimLodViewer>() {
                Some(viewer) => viewer.0 = at,
                None => world.insert_resource(AnimLodViewer(at)),
            },
            None => {
                if world.resource::<AnimLodViewer>().is_some() {
                    let _ = world.remove_resource::<AnimLodViewer>();
                }
            }
        }
    }

    /// `None` without a [`CameraLodViewer`]; else where the active camera is, if any.
    fn active_camera(&mut self, world: &World) -> Option<Option<WorldPos>> {
        let focus = world.resource::<CameraLodViewer>()?.focus();
        let cameras = self.cameras.get_or_insert_with(|| QueryState::new(world));
        let mut followed: Option<(u64, WorldPos)> = None;
        let mut first: Option<(u64, WorldPos)> = None;
        let mut replay: Option<(u64, WorldPos)> = None;
        let earlier = |best: Option<(u64, WorldPos)>, key: u64| best.is_none_or(|(b, _)| key < b);
        for (e, view, candidate) in cameras.iter(world) {
            // The photo camera (GAME-75) is made before the player's and is no viewer: the
            // characters keep the detail they had round the player.
            if candidate.is_some_and(|c| c.kind == ViewKind::Photo) {
                continue;
            }
            let key = e.to_bits();
            // The replay viewer's (GAME-77) comes before any other while it is on: nobody in a
            // replay is this player's.
            if candidate.is_some_and(|c| c.kind == ViewKind::Replay && c.enabled)
                && earlier(replay, key)
            {
                replay = Some((key, view.position));
            }
            if earlier(first, key) {
                first = Some((key, view.position));
            }
            if earlier(followed, key)
                && target_of(world, e).is_some_and(|t| {
                    focus
                        .binary_search_by_key(&t.to_bits(), |f| f.to_bits())
                        .is_ok()
                })
            {
                followed = Some((key, view.position));
            }
        }
        Some(replay.or(followed).or(first).map(|(_, at)| at))
    }
}

/// The pawn the rig on `e` follows: its `target`, or its controller's pawn.
fn target_of(world: &World, e: Entity) -> Option<Entity> {
    let rig = world.get::<CameraRig>(e)?;
    rig.target
        .or_else(|| world.get::<PlayerController>(e).and_then(|c| c.pawn))
}

/// Marks an [`AnimLodPin`] `gameplay.anim_lod_pin` set, so the pin goes when the character no
/// longer needs it. A pin a game set is never marked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OfflineLodPin;

impl Component for OfflineLodPin {}

/// The animated pawns `gameplay.movement` steps.
type SteppedPawns = QueryState<Entity, (With<CharacterMovement>, With<AnimGraphInstance>)>;

/// `gameplay.anim_lod_pin`, with its queries and scratch kept across ticks so a steady tick
/// allocates nothing.
#[derive(Default)]
pub(crate) struct OfflinePins {
    stepped: Option<SteppedPawns>,
    zones: Option<QueryState<(Entity, &'static HitZoneCollider)>>,
    marked: Option<QueryState<Entity, With<OfflineLodPin>>>,
    /// The characters that need a pin this tick, sorted by `to_bits`.
    needed: Vec<Entity>,
    found: Vec<Entity>,
}

impl OfflinePins {
    pub(crate) fn run(&mut self, world: &mut World) {
        let networked = world.resource::<NetworkedAnimLod>().is_some();
        self.needed.clear();
        if !networked {
            self.collect(world);
            for &e in &self.needed {
                if world.get::<AnimLodPin>(e).is_none() {
                    let _ = world.insert(e, AnimLodPin(AnimLod::Full));
                    let _ = world.insert(e, OfflineLodPin);
                }
            }
        }
        let marked = self.marked.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        self.found.extend(marked.iter(world));
        self.found.sort_unstable_by_key(|e| e.to_bits());
        for &e in &self.found {
            if self
                .needed
                .binary_search_by_key(&e.to_bits(), |n| n.to_bits())
                .is_err()
            {
                let _ = world.remove::<OfflineLodPin>(e);
                // A game that replaced the pin since keeps its own.
                if world.get::<AnimLodPin>(e) == Some(&AnimLodPin(AnimLod::Full)) {
                    let _ = world.remove::<AnimLodPin>(e);
                }
            }
        }
    }

    /// Fills `needed`: the characters with a graph that `gameplay.movement` steps or a hit zone
    /// is posed from, sorted and without repeats.
    fn collect(&mut self, world: &World) {
        let stepped = self.stepped.get_or_insert_with(|| QueryState::new(world));
        for e in stepped.iter(world) {
            if crate::plugin::stepped_by_movement(world, e) {
                self.needed.push(e);
            }
        }
        let zones = self.zones.get_or_insert_with(|| QueryState::new(world));
        let animated = |e: Entity| world.get::<AnimGraphInstance>(e).is_some();
        for (zone, collider) in zones.iter(world) {
            if animated(collider.owner) {
                self.needed.push(collider.owner);
            }
            if let Some(&ChildOf(parent)) = world.get::<ChildOf>(zone)
                && parent != collider.owner
                && animated(parent)
            {
                self.needed.push(parent);
            }
        }
        self.needed.sort_unstable_by_key(|e| e.to_bits());
        self.needed.dedup();
    }
}
