//! The animation LOD viewer from the camera (ANIM-18).
//!
//! The camera's owner writes `euc_animation`'s [`AnimLodViewer`]: `gameplay.camera` on the
//! tick under [`CameraPresentation::Tick`](crate::CameraPresentation), and the frame presenter
//! ([`present_cameras`](crate::present_cameras), [`FramePresenter`](crate::FramePresenter))
//! under `Frame`, each right after it moves the rigs. Far characters then evaluate at Half or
//! Quarter. The resource is written in place, and the cameras are found through a cached
//! query, so a steady tick or frame allocates nothing.
//!
//! It is opt-in: only a world with a [`CameraLodViewer`] gets a viewer, and nothing in the
//! engine puts one in an offline world. An offline pawn's root motion feeds
//! `gameplay.movement`, so a viewer there would make the simulation depend on where the camera
//! is, and with it offline determinism and replays. `euc_gameplay_net` inserts one on a
//! networked client, where root motion is off for every networked pawn but the predicted one,
//! which it pins at Full (an offline viewer needs that pin for every root-motion pawn first).
//!
//! The active camera is the [`CameraView`] of the first rig, in entity order, that follows one
//! of [`CameraLodViewer::focus`] (its `target`, or its controller's pawn); without one, the
//! first `CameraView` in entity order. With no camera the viewer is removed and every
//! character runs at Full.
//!
//! Under `Frame` the viewer follows the frame rate, so a client's reduced-rate choice for
//! remote characters can change between ticks. That is cosmetic: remote pawns make no root
//! motion and are driven by the server's state, and state hashes are taken from `Tick` worlds
//! (GAME-29).

use euc_animation::AnimLodViewer;
use euc_ecs::{Entity, QueryState, Resource, World};
use euc_math::WorldPos;

use crate::camera::{CameraRig, CameraView};
use crate::PlayerController;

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

/// Writes the viewer, with its camera query cached. `gameplay.camera` and the frame presenter
/// each keep one.
#[derive(Default)]
pub(crate) struct ViewerWriter {
    cameras: Option<QueryState<(Entity, &'static CameraView)>>,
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
        let earlier = |best: Option<(u64, WorldPos)>, key: u64| best.is_none_or(|(b, _)| key < b);
        for (e, view) in cameras.iter(world) {
            let key = e.to_bits();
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
        Some(followed.or(first).map(|(_, at)| at))
    }
}

/// The pawn the rig on `e` follows: its `target`, or its controller's pawn.
fn target_of(world: &World, e: Entity) -> Option<Entity> {
    let rig = world.get::<CameraRig>(e)?;
    rig.target
        .or_else(|| world.get::<PlayerController>(e).and_then(|c| c.pawn))
}
