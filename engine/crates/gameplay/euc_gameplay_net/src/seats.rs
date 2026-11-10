//! Server bot fill (BEH-10): bots on the server's own seats, played through the one server step.
//!
//! A fill bot is a pawn whose `Owner` is a local seat (`euc_netcode::LocalSeats`). Its brain and
//! `gameplay.bot_controllers` make its [`ControllerInput`] as for any bot; then
//! [`BOT_FRAMES`] turns that intent into the seat's [`InputFrame`] with
//! [`euc_gameplay::frame_from_intent`] (quantised as a client's frame is) and puts it in
//! `ServerInputs`. From there the bot is a player: netcode's server prediction steps its pawn
//! and its weapons from the frame, its shots spend the weapon's `FireBucket` and resolve by the
//! server's own trace at the live tick (no claim, no view time, no rewind), and the frame lands
//! in the server's input record, so a replay reproduces the bot without its brain.
//!
//! **Order.** [`BOT_FRAMES`] runs after netcode's `netcode.server.take` (a `Tick` callback
//! before the world schedule, which clears `by_connection` each tick), after
//! `gameplay.bot_controllers`, and before `netcode.server.before`, the first server prediction
//! system. Every live seat gets a frame each tick: a seat whose bot made no intent, or that has
//! no pawn, gets an empty frame with `BOT` set, never a missing entry.
//!
//! **What a seat is not.** A seat sends nothing and is sent nothing: it has no view time, no hit
//! claims, no input-buffer stats and no RPCs, and it is no replication client, so it has no
//! `NetViews` entry. Each server path keyed on `Owner` reads [`crate::weapon`]'s
//! `client_owner` or `ConnectionId::is_local_seat` for that.

use euc_ecs::{Entity, SystemDesc, World};
use euc_gameplay::{
    frame_from_intent, ControllerInput, ControllerKind, MoveIntent, PlayerController,
    BOT_CONTROLLERS, GAMEPLAY_ACCESS,
};
use euc_input::{InputFrame, InputFrameFlags};
use euc_netcode::{LocalSeats, ServerInputs, SERVER_BEFORE};
use euc_physics::{PHYSICS_ACCESS, TRANSFORM_ACCESS};
use euc_platform::DeviceKind;
use euc_replication::{Owner, ReplicationCommandsExt};
use euc_transport::ConnectionId;

use crate::NetIntent;

/// The server's world system that writes each seat's frame (BEH-10).
pub const BOT_FRAMES: &str = "gameplay_net.bot_frames";

/// The device kind a seat's frames declare: the one its controller's turning model matches.
/// The bot controller turns to its aim point in one tick, as a mouse can, so the default is
/// `Mouse`; anti-cheat holds it to that device's view checks, as it would a player's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeatDevice(pub DeviceKind);

impl Default for SeatDevice {
    fn default() -> Self {
        Self(DeviceKind::Mouse)
    }
}

impl euc_ecs::Resource for SeatDevice {}

/// Installs [`BOT_FRAMES`] on a server world. Install it after `euc_gameplay::BotsPlugin`,
/// `GameplayNetPlugin` (server side) and `euc_netcode::NetcodeServerPlugin::new`, whose systems
/// it is ordered between.
#[derive(Clone, Copy, Debug, Default)]
pub struct BotSeatsPlugin {
    pub device: SeatDevice,
}

impl BotSeatsPlugin {
    pub fn install(&self, world: &mut World) -> Result<(), String> {
        for needed in [BOT_CONTROLLERS, SERVER_BEFORE] {
            if !world.system_names().any(|n| n == needed) {
                return Err(format!(
                    "{BOT_FRAMES} runs after {BOT_CONTROLLERS} and before {SERVER_BEFORE}: \
                     {needed} is not installed"
                ));
            }
        }
        if world.resource::<NetIntent>().is_none() {
            return Err("install GameplayNetPlugin before BotSeatsPlugin".into());
        }
        if world.resource::<LocalSeats>().is_none() {
            world.insert_resource(LocalSeats::default());
        }
        world.insert_resource(self.device);
        world.add_system_between(
            BOT_CONTROLLERS,
            SERVER_BEFORE,
            SystemDesc {
                name: BOT_FRAMES,
                reads: &[],
                writes: &[PHYSICS_ACCESS, TRANSFORM_ACCESS, GAMEPLAY_ACCESS],
            },
            bot_frames,
        );
        Ok(())
    }
}

/// Seats `pawn`'s bot: opens a seat and makes it the pawn's owner, so the server's prediction
/// steps it from the seat's frames. `None` when the pawn already has an owner or every seat is
/// taken.
pub fn seat_bot(world: &mut World, pawn: Entity) -> Option<ConnectionId> {
    if world.get::<Owner>(pawn).is_some() {
        return None;
    }
    if world.resource::<LocalSeats>().is_none() {
        world.insert_resource(LocalSeats::default());
    }
    let seat = world.resource_mut::<LocalSeats>()?.open()?;
    world.set_owner(pawn, Some(seat), None);
    Some(seat)
}

/// Takes `pawn` off its seat: the pawn loses its owner (`gameplay.movement` steps it until it
/// has another) and the seat closes, reported as left. `None` when its owner is not a seat.
pub fn unseat_bot(world: &mut World, pawn: Entity) -> Option<ConnectionId> {
    let seat = world.get::<Owner>(pawn).map(|o| o.0)?;
    if !seat.is_local_seat() {
        return None;
    }
    world.set_owner(pawn, None, None);
    world.resource_mut::<LocalSeats>()?.close(seat);
    Some(seat)
}

/// Hands a seated bot's pawn to client `conn` (a human taking a bot's place): the client owns
/// it from now and predicts it, and the seat closes and is reported as left, so anti-cheat drops
/// the seat's state and starts the pawn's movement track over on its new owner. Returns the
/// seat.
pub fn hand_to_client(world: &mut World, pawn: Entity, conn: ConnectionId) -> Option<ConnectionId> {
    if conn.is_local_seat() {
        return None;
    }
    let seat = world.get::<Owner>(pawn).map(|o| o.0)?;
    if !seat.is_local_seat() {
        return None;
    }
    world.set_owner(pawn, Some(conn), None);
    world.resource_mut::<LocalSeats>()?.close(seat);
    Some(seat)
}

/// Hands a client's pawn to a new seat (a player who left, played on by a bot). Returns the
/// seat; `None` when the pawn's owner is not a client or every seat is taken.
pub fn hand_to_seat(world: &mut World, pawn: Entity) -> Option<ConnectionId> {
    let conn = world.get::<Owner>(pawn).map(|o| o.0)?;
    if conn.is_local_seat() {
        return None;
    }
    if world.resource::<LocalSeats>().is_none() {
        world.insert_resource(LocalSeats::default());
    }
    let seat = world.resource_mut::<LocalSeats>()?.open()?;
    world.set_owner(pawn, Some(seat), None);
    Some(seat)
}

/// `gameplay_net.bot_frames`: each live seat's frame for this tick, from its bot controller's
/// intent, into `ServerInputs`.
pub fn bot_frames(world: &mut World) {
    let Some(seats) = world.resource::<LocalSeats>().map(|s| s.live().to_vec()) else {
        return;
    };
    if seats.is_empty() {
        return;
    }
    let Some(intent) = world.resource::<NetIntent>().cloned() else {
        return;
    };
    let device = world.resource::<SeatDevice>().copied().unwrap_or_default();
    let Some(tick) = world.resource::<ServerInputs>().map(|i| i.tick) else {
        return;
    };
    // Each seated pawn's bot controller intent, by seat.
    let mut controllers: Vec<(Entity, Entity)> = world
        .query::<(Entity, &PlayerController)>()
        .iter(world)
        .filter(|(_, pc)| pc.kind == ControllerKind::Bot)
        .filter_map(|(c, pc)| Some((c, pc.pawn?)))
        .collect();
    controllers.sort_unstable_by_key(|(c, _)| c.to_bits());
    let mut intents: Vec<(ConnectionId, MoveIntent)> = Vec::with_capacity(seats.len());
    for (c, pawn) in controllers {
        let Some(seat) = world.get::<Owner>(pawn).map(|o| o.0) else {
            continue;
        };
        if seats.binary_search(&seat).is_err() {
            continue;
        }
        if let Some(input) = world.get::<ControllerInput>(c) {
            intents.push((seat, input.0));
        }
    }
    let axes = intent.layout.schema().axes().len();
    let Some(inputs) = world.resource_mut::<ServerInputs>() else {
        return;
    };
    for seat in seats {
        let mut frame = match intents.iter().find(|(s, _)| *s == seat) {
            Some((_, i)) => frame_from_intent(i, tick, &intent.layout, &intent.bindings),
            // An idle seat: an empty frame, never a missing entry.
            None => InputFrame::new(tick, axes),
        };
        frame.flags.0 |= InputFrameFlags::BOT;
        frame.device_kind = device.0;
        inputs.by_connection.insert(seat, frame);
    }
}
