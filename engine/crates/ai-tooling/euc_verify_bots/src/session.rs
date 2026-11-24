//! [`SessionWorld`]: bots on an engine-mcp headless session (VER-11).
//!
//! The world goes through `euc_verify`'s [`HeadlessSession`], so it works on an in-process
//! registry ([`euc_verify::scenario::McpSession`]) or any other session. A bot's frame becomes an
//! `input_inject` call for one tick, the session's own input path; each player's view comes from
//! `session_observe` after every step and restore, the detectors' from its `oracle` fields.
//! Snapshots are the session's; it keeps only its latest, and a restore of one it dropped fails,
//! which the bot hears through [`crate::PlaytestBot::restore_failed`].

use std::collections::BTreeMap;
use std::time::Instant;

use euc_math::{DVec3, Vec3, WorldPos};
use euc_verify::scenario::HeadlessSession;
use euc_verify::VerifyError;
use serde_json::{json, Map, Value};

use crate::{
    BotObservation, BotSetup, BotWorld, DetectorObservation, InputFrame, ObjectiveView, SnapshotId,
    VisibleEntity,
};

/// engine-mcp sessions run at 60 ticks a second unless `kernel_set_tick_rate` changes it.
pub const SESSION_TICK_HZ: u32 = 60;
/// The sandbox's move action: x along world X, y along world Z.
pub const SANDBOX_MOVE: &str = "sandbox.move";

/// What only the engine knows about a player, for detectors.
#[derive(Clone, Debug, Default)]
struct Oracle {
    falling: bool,
    ground_height: Option<f64>,
    kill_z: Option<f64>,
    in_bounds: bool,
    bodies: Vec<(u64, f64, f64)>,
}

/// A headless session bots play, one pawn per player.
pub struct SessionWorld<S: HeadlessSession> {
    session: S,
    setup: BotSetup,
    players: Vec<u8>,
    /// The input schema's axis and button names, in frame order.
    axes: Vec<String>,
    buttons: Vec<String>,
    tick: u64,
    views: BTreeMap<u8, (BotObservation, Oracle)>,
    input_active: BTreeMap<u8, bool>,
    snapshots: Vec<String>,
    tick_ms: f64,
    /// A read of the views that failed after a restore that succeeded: the next step reports
    /// it (VER-25).
    unread: Option<String>,
}

impl<S: HeadlessSession> SessionWorld<S> {
    /// Bots for `players` on `session`, moving with the `move_action` 2D axis (the sandbox's
    /// is [`SANDBOX_MOVE`]). Every player needs a pawn in the session.
    pub fn new(mut session: S, players: Vec<u8>, move_action: &str) -> Result<Self, VerifyError> {
        let schema = session.call("input_schema", json!({}))?;
        let names = |key: &str, field: Option<&str>| -> Vec<String> {
            schema[key]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| match field {
                            Some(field) => item[field].as_str(),
                            None => item.as_str(),
                        })
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        let axes = names("axes", Some("name"));
        let buttons = names("buttons", None);
        let axis = |suffix: &str| {
            let name = format!("{move_action}.{suffix}");
            axes.iter().position(|a| *a == name).ok_or_else(|| {
                VerifyError::Session(format!(
                    "the session's input schema has no `{name}` axis: {axes:?}"
                ))
            })
        };
        let setup = BotSetup {
            axes: axes.len(),
            move_axes: [axis("x")?, axis("y")?],
            tick_hz: SESSION_TICK_HZ,
            navigable_cells: None,
            cell_m: 1.0,
        };
        let mut world = Self {
            session,
            setup,
            players,
            axes,
            buttons,
            tick: 0,
            views: BTreeMap::new(),
            input_active: BTreeMap::new(),
            snapshots: Vec::new(),
            tick_ms: 0.0,
            unread: None,
        };
        world.refresh()?;
        Ok(world)
    }

    /// Counts coverage against `cells` navigable cells of `cell_m` metres.
    pub fn with_navigable_cells(mut self, cells: usize, cell_m: f64) -> Self {
        self.setup.navigable_cells = Some(cells);
        self.setup.cell_m = cell_m;
        self
    }

    pub fn session(&mut self) -> &mut S {
        &mut self.session
    }

    pub fn into_session(self) -> S {
        self.session
    }

    /// Reads every player's view after the session moved.
    fn refresh(&mut self) -> Result<(), VerifyError> {
        for &player in &self.players {
            let seen = self.session.call(
                "session_observe",
                json!({ "player": player, "oracle": true }),
            )?;
            if let Some(tick) = seen["tick"].as_u64() {
                self.tick = tick;
            }
            self.views.insert(player, parse_view(player, &seen));
        }
        Ok(())
    }

    /// `input_inject`'s actions for `frame`: each `name.x`/`name.y` pair a 2D value, other
    /// axes 1D, pressed buttons true. Actions not named are at rest.
    fn actions(&self, frame: &InputFrame) -> Map<String, Value> {
        let mut actions = Map::new();
        let mut i = 0;
        while i < self.axes.len() {
            let value = f64::from(frame.axes.get(i).copied().unwrap_or(0.0));
            let pair = self.axes[i].strip_suffix(".x").filter(|base| {
                self.axes.get(i + 1).map(String::as_str) == Some(&format!("{base}.y"))
            });
            if let Some(base) = pair {
                let y = f64::from(frame.axes.get(i + 1).copied().unwrap_or(0.0));
                if value != 0.0 || y != 0.0 {
                    actions.insert(base.to_string(), json!([value, y]));
                }
                i += 2;
            } else {
                if value != 0.0 {
                    actions.insert(self.axes[i].clone(), json!(value));
                }
                i += 1;
            }
        }
        for (bit, name) in self.buttons.iter().enumerate().take(64) {
            if frame.buttons & (1 << bit) != 0 {
                actions.insert(name.clone(), json!(true));
            }
        }
        actions
    }
}

fn vec3(value: &Value) -> Option<[f64; 3]> {
    let items = value.as_array()?;
    Some([
        items.first()?.as_f64()?,
        items.get(1)?.as_f64()?,
        items.get(2)?.as_f64()?,
    ])
}

fn world_pos(p: [f64; 3]) -> WorldPos {
    WorldPos(DVec3::new(p[0], p[1], p[2]))
}

/// A `session_observe` result as the bot's view and the detectors' extras.
fn parse_view(player: u8, seen: &Value) -> (BotObservation, Oracle) {
    let velocity = vec3(&seen["velocity"]).unwrap_or_default();
    let visible = seen["visible"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            Some(VisibleEntity {
                id: v["id"].as_u64()?,
                kind: v["kind"].as_str().unwrap_or_default().to_string(),
                pos: world_pos(vec3(&v["pos"])?),
            })
        })
        .collect();
    let objectives = seen["objectives"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            Some(ObjectiveView {
                id: o["id"].as_str()?.to_string(),
                done: o["done"].as_bool().unwrap_or(false),
                target: vec3(&o["target"]).map(world_pos),
                reachable: o["reachable"].as_bool(),
            })
        })
        .collect();
    let bot = BotObservation {
        player,
        pose: world_pos(vec3(&seen["pose"]).unwrap_or_default()),
        velocity: Vec3 {
            x: velocity[0] as f32,
            y: velocity[1] as f32,
            z: velocity[2] as f32,
        },
        on_ground: seen["on_ground"].as_bool().unwrap_or(true),
        nav_cell: seen["nav_cell"]
            .as_u64()
            .and_then(|c| u32::try_from(c).ok()),
        visible,
        objectives,
    };
    let o = &seen["oracle"];
    let oracle = Oracle {
        falling: o["falling"].as_bool().unwrap_or(false),
        ground_height: o["ground_height"].as_f64(),
        kill_z: o["kill_z"].as_f64(),
        in_bounds: o["in_bounds"].as_bool().unwrap_or(true),
        bodies: o["bodies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| Some((b[0].as_u64()?, b[1].as_f64()?, b[2].as_f64()?)))
            .collect(),
    };
    (bot, oracle)
}

impl<S: HeadlessSession> BotWorld for SessionWorld<S> {
    fn setup(&self) -> BotSetup {
        self.setup.clone()
    }

    fn players(&self) -> Vec<u8> {
        self.players.clone()
    }

    fn tick(&self) -> u64 {
        self.tick
    }

    fn observe(&self, player: u8) -> BotObservation {
        self.views
            .get(&player)
            .map(|(bot, _)| bot.clone())
            .unwrap_or_else(|| BotObservation {
                player,
                pose: WorldPos(DVec3::new(0.0, 0.0, 0.0)),
                velocity: Vec3::ZERO,
                on_ground: true,
                nav_cell: None,
                visible: Vec::new(),
                objectives: Vec::new(),
            })
    }

    fn detector_view(&self, player: u8) -> DetectorObservation {
        let oracle = self
            .views
            .get(&player)
            .map(|(_, o)| o.clone())
            .unwrap_or_default();
        DetectorObservation {
            bot: self.observe(player),
            input_active: self.input_active.get(&player).copied().unwrap_or(false),
            idle_intended: false,
            falling: oracle.falling,
            ground_height: oracle.ground_height,
            kill_z: oracle.kill_z.unwrap_or(f64::NEG_INFINITY),
            in_bounds: oracle.in_bounds,
            bodies: oracle.bodies,
            tick_ms: self.tick_ms,
            tick_budget_ms: 1000.0 / f64::from(self.setup.tick_hz.max(1)),
            tick_hz: self.setup.tick_hz,
        }
    }

    fn step(&mut self, inputs: &[(u8, InputFrame)]) -> Result<(), String> {
        if let Some(error) = self.unread.take() {
            return Err(format!("could not read the views after a restore: {error}"));
        }
        for (player, frame) in inputs {
            if frame.tick != self.tick {
                return Err(format!(
                    "player {player}'s frame is for tick {}, the session is at {}",
                    frame.tick, self.tick
                ));
            }
            let actions = self.actions(frame);
            self.input_active.insert(*player, !actions.is_empty());
            self.session
                .call(
                    "input_inject",
                    json!({ "player": player, "actions": actions, "ticks": 1 }),
                )
                .map_err(|e| e.to_string())?;
        }
        // Wall time only feeds the hitch detector; it never steers play.
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        let stepped = self.session.step(1).map_err(|e| e.to_string())?;
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        let tick_ms = started.elapsed().as_secs_f64() * 1e3;
        self.tick_ms = tick_ms;
        self.tick = stepped.tick;
        self.refresh().map_err(|e| e.to_string())
    }

    fn snapshot(&mut self) -> Option<SnapshotId> {
        let taken = self.session.call("session_snapshot", json!({})).ok()?;
        self.snapshots.push(taken["snapshot"].as_str()?.to_string());
        Some(SnapshotId(self.snapshots.len() as u64 - 1))
    }

    fn restore(&mut self, id: SnapshotId) -> bool {
        let Some(name) = self.snapshots.get(id.0 as usize).cloned() else {
            return false;
        };
        if self
            .session
            .call("session_restore", json!({ "snapshot": name }))
            .is_err()
        {
            return false;
        }
        self.input_active.clear();
        // The world has rewound, so this is a restore, and the run resets its detectors. A
        // view that cannot be read now ends the run at its next step, as one after a step does.
        if let Err(error) = self.refresh() {
            self.unread = Some(error.to_string());
        }
        true
    }
}
