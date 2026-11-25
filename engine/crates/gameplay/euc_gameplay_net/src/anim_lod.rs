//! A client's animation LOD (ANIM-18). `euc_gameplay`, which owns the camera, writes the
//! `AnimLodViewer` from the active camera in a world with a `CameraLodViewer`; this crate puts
//! one in a client's world and does the one thing only netcode knows: `gameplay_net.anim_lod_pin`
//! runs before `gameplay.camera` and `anim.evaluate` on a client (the second through
//! [`ANIM_LOD_PINNED`]) and pins every predicted character with a graph at
//! Full, whatever its distance. A predicted pawn evaluated every 2nd or 4th tick would make its
//! root motion on other ticks than the server, which evaluates every character at Full (it has
//! no viewer), and mispredict. It also names the predicted pawns as the viewer's focus, so the
//! rig that follows one is the active camera. It reads nothing from the camera. A game that
//! removes the `CameraLodViewer` turns the viewer off; the pins stay.
//!
//! A pawn that already has an `AnimLodPin` (a game's own, at any rate) is left alone; only a pin
//! this system set is marked, and only that one goes when the pawn stops being predicted.

use euc_animation::{AnimGraphInstance, AnimLod, AnimLodPin};
use euc_ecs::{Component, Entity, QueryState, With, World};
use euc_gameplay::CameraLodViewer;
use euc_netcode::Predicted;

/// The client's world system that pins predicted characters at Full.
pub const ANIM_LOD_PIN: &str = "gameplay_net.anim_lod_pin";
/// An empty client system between [`ANIM_LOD_PIN`] and `anim.evaluate`: it orders the pin
/// before evaluation as well as before `gameplay.camera`.
pub const ANIM_LOD_PINNED: &str = "gameplay_net.anim_lod_pinned";

/// Marks an `AnimLodPin` this crate set on a predicted character, so the pin goes when the
/// character is no longer predicted. A pin a game set is left alone and never marked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PredictedLodPin;

impl Component for PredictedLodPin {}

/// `gameplay_net.anim_lod_pin`, with its queries and scratch kept across ticks so a steady
/// tick allocates nothing.
#[derive(Default)]
pub(crate) struct LodPins {
    own: Option<QueryState<Entity, With<Predicted>>>,
    marked: Option<QueryState<Entity, With<PredictedLodPin>>>,
    found: Vec<Entity>,
}

impl LodPins {
    pub(crate) fn run(&mut self, world: &mut World) {
        let own = self.own.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        self.found.extend(own.iter(world));
        self.found.sort_unstable_by_key(|e| e.to_bits());
        for &e in &self.found {
            if world.get::<AnimGraphInstance>(e).is_some() && world.get::<AnimLodPin>(e).is_none() {
                let _ = world.insert(e, AnimLodPin(AnimLod::Full));
                let _ = world.insert(e, PredictedLodPin);
            }
        }
        if let Some(viewer) = world.resource_mut::<CameraLodViewer>()
            && viewer.focus() != self.found.as_slice()
        {
            viewer.set_focus(self.found.iter().copied());
        }
        let marked = self.marked.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        self.found.extend(marked.iter(world));
        self.found.sort_unstable_by_key(|e| e.to_bits());
        for &e in &self.found {
            if world.get::<Predicted>(e).is_none() {
                let _ = world.remove::<PredictedLodPin>(e);
                // A game that replaced the pin since keeps its own.
                if world.get::<AnimLodPin>(e) == Some(&AnimLodPin(AnimLod::Full)) {
                    let _ = world.remove::<AnimLodPin>(e);
                }
            }
        }
    }
}
