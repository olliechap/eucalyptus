//! A client's animation LOD (ANIM-18): `gameplay_net.anim_lod_viewer` runs before
//! `anim.evaluate` on a client only. It sets `AnimLodViewer` from the active camera, so far
//! characters evaluate at Half or Quarter, and pins every predicted character at Full, whatever
//! its distance: a predicted pawn evaluated every 2nd or 4th tick would make its root motion on
//! other ticks than the server, which evaluates every character at Full (it has no viewer), and
//! mispredict.
//!
//! The active camera is the `CameraView` of the first rig, in entity order, that follows a
//! predicted pawn (its `target`, or its controller's pawn); without one, the first `CameraView`
//! in entity order. With no camera the viewer is removed and every character runs at Full.
//! The camera is cosmetic and the viewer changes only how often characters nobody predicts are
//! evaluated, so nothing a client predicts reads it.

use euc_animation::{AnimGraphInstance, AnimLod, AnimLodPin, AnimLodViewer};
use euc_ecs::{Component, Entity, With, World};
use euc_gameplay::camera::{CameraRig, CameraView};
use euc_gameplay::PlayerController;
use euc_math::WorldPos;
use euc_netcode::Predicted;

/// The client's world system that sets the LOD viewer and pins predicted characters at Full.
pub const ANIM_LOD_VIEWER: &str = "gameplay_net.anim_lod_viewer";

/// Marks an `AnimLodPin` this crate set on a predicted character, so the pin goes when the
/// character is no longer predicted. A pin a game set at Full is left alone and never marked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PredictedLodPin;

impl Component for PredictedLodPin {}

fn sorted(mut ids: Vec<Entity>) -> Vec<Entity> {
    ids.sort_by_key(|e| e.to_bits());
    ids
}

/// `gameplay_net.anim_lod_viewer`.
pub(crate) fn anim_lod_viewer(world: &mut World) {
    let own = sorted(
        world
            .query_filtered::<Entity, (With<Predicted>, With<AnimGraphInstance>)>()
            .iter(world)
            .collect(),
    );
    for &e in &own {
        if world.get::<AnimLodPin>(e).map(|p| p.0) != Some(AnimLod::Full) {
            let _ = world.insert(e, AnimLodPin(AnimLod::Full));
            let _ = world.insert(e, PredictedLodPin);
        }
    }
    let pinned = sorted(
        world
            .query_filtered::<Entity, With<PredictedLodPin>>()
            .iter(world)
            .collect(),
    );
    for e in pinned {
        if world.get::<Predicted>(e).is_none() {
            let _ = world.remove::<PredictedLodPin>(e);
            let _ = world.remove::<AnimLodPin>(e);
        }
    }
    match active_camera(world, &own) {
        Some(at) => world.insert_resource(AnimLodViewer(at)),
        None => {
            let _ = world.remove_resource::<AnimLodViewer>();
        }
    }
}

/// Where the active camera is: see the module docs.
fn active_camera(world: &mut World, own: &[Entity]) -> Option<WorldPos> {
    let cameras = sorted(
        world
            .query_filtered::<Entity, With<CameraView>>()
            .iter(world)
            .collect(),
    );
    let follows_own = |e: Entity| {
        world
            .get::<CameraRig>(e)
            .and_then(|rig| {
                rig.target
                    .or_else(|| world.get::<PlayerController>(e).and_then(|c| c.pawn))
            })
            .is_some_and(|t| own.contains(&t))
    };
    let camera = cameras
        .iter()
        .copied()
        .find(|e| follows_own(*e))
        .or_else(|| cameras.first().copied())?;
    world.get::<CameraView>(camera).map(|v| v.position)
}
