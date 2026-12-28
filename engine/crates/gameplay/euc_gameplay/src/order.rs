//! Names of the systems that crates above this one add to a tick: weapons' and races'.
//!
//! `GameplayPlugin` gives them their place in the one order of the tick (ECS-12e), and
//! `euc_gameplay_net` puts its own systems around them, whichever of these a world has. The crate
//! that adds a system re-exports its name; a system whose name is here needs an order against every
//! other one that writes what it does.
//!
//! A name goes here only when two crates that do not depend on each other have to be ordered. The
//! module holds names and nothing else.

/// `euc_gameplay_weapons`: the tick's shots, after the vehicles' damage and before
/// `gameplay.effects`.
pub const WEAPONS: &str = "gameplay.weapons";
/// `euc_gameplay_weapons`: each shot's noise as `GameplayLoudness` (GAME-42), from last tick's
/// `WeaponFired`.
pub const WEAPON_LOUDNESS: &str = "gameplay.weapon_loudness";

/// `euc_narrative`: keeps pawns still until "go". After `gameplay.controllers`, before
/// `gameplay.riders`.
pub const RACE_HOLD: &str = "race.hold";
/// `euc_narrative`: keeps vehicles still until "go". After the vehicles' seats and before their own
/// systems.
pub const RACE_HOLD_VEHICLES: &str = "race.hold_vehicles";
/// `euc_narrative`: notes where everybody is before `gameplay.respawn` moves them.
pub const RACE_BEFORE_RESPAWN: &str = "race.before_respawn";
/// `euc_narrative`: follows the racers, after this tick's movement and respawns and before
/// `narrative.challenge`.
pub const RACE_FOLLOW: &str = "race.follow";
