//! Sprint stamina on a networked pawn (GAME-51, review B-S3). Prediction's pawn step does not
//! read `SprintStamina` on either side, so a predicted pawn sprints without limit and its meter
//! stays where it was: the owner's pawn sprints freely, an unowned server bot (stepped by
//! `gameplay.movement`) is limited by its meter, and a pawn handed from a bot to a player keeps a
//! meter that no longer moves. Predicting the meter is GAME-53. Until then
//! `gameplay_net.stamina_unpredicted` makes the gap visible: the first time a pawn that carries
//! `SprintStamina` is predicted (on the server, owned and stepped by prediction; on a client,
//! `Predicted`), it logs one warning and marks the pawn with [`SprintStaminaUnpredicted`], so
//! each pawn warns once in its life.

use euc_ecs::{Component, Entity, QueryState, With, Without, World};
use euc_gameplay::{ExternalStep, SprintStamina};
use euc_netcode::Predicted;

use crate::mirror::NetPawn;

/// The world system, on both sides, that warns once per pawn about unpredicted sprint stamina.
pub const STAMINA_UNPREDICTED: &str = "gameplay_net.stamina_unpredicted";

/// On a networked pawn whose `SprintStamina` prediction ignored: the warning was logged. Local:
/// never replicated, reflected or saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SprintStaminaUnpredicted;

impl Component for SprintStaminaUnpredicted {}

type Unwarned = (
    With<NetPawn>,
    With<SprintStamina>,
    Without<SprintStaminaUnpredicted>,
);

/// `gameplay_net.stamina_unpredicted`, with its query and scratch list kept across ticks.
#[derive(Default)]
pub(crate) struct StaminaWarning {
    server: bool,
    unwarned: Option<QueryState<Entity, Unwarned>>,
    found: Vec<Entity>,
}

impl StaminaWarning {
    pub(crate) fn new(server: bool) -> Self {
        Self {
            server,
            ..Self::default()
        }
    }

    pub(crate) fn run(&mut self, world: &mut World) {
        let unwarned = self.unwarned.get_or_insert_with(|| QueryState::new(world));
        self.found.clear();
        let server = self.server;
        self.found.extend(unwarned.iter(world).filter(|&e| {
            if server {
                world.get::<ExternalStep>(e).is_some()
            } else {
                world.get::<Predicted>(e).is_some()
            }
        }));
        if self.found.is_empty() {
            return;
        }
        self.found.sort_unstable_by_key(|e| e.to_bits());
        for &e in &self.found {
            tracing::warn!(
                entity = e.to_bits(),
                server,
                "gameplay_net: a predicted pawn carries SprintStamina, which prediction does not \
                 step yet (GAME-53): it sprints without limit and its meter stays where it is"
            );
            let _ = world.insert(e, SprintStaminaUnpredicted);
        }
    }
}
