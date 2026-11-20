//! The movement `Review` window for the server child of the UDP soak (R125 of PHYS-25 PR B's
//! measurement review), printed to stderr when `EUC_SOAK_PUSH_TRACE` is set, as the loopback
//! soak's push trace prints it: for each movement `Review` about a client, its rows from 30
//! ticks before the finding to 5 after. It only reads the server's components.

use std::collections::VecDeque;

use euc_ecs::{Entity, World};
use euc_netcode::{ServerInputs, ServerMotion};
use euc_transport::ConnectionId;

/// Rows kept before a finding.
const BEFORE: usize = 31;
/// Rows printed from a finding's own tick on: it and the 5 after.
const AFTER: u64 = 6;

/// One pawn's state after one server tick.
#[derive(Clone)]
struct Row {
    feet: [f64; 3],
    pushed: [f64; 3],
    tick: u64,
    line: String,
}

/// The rows of the last ticks and the windows still printing.
pub struct ReviewTrace {
    rows: Vec<VecDeque<Row>>,
    /// (client, the finding's tick, rows still to print after it).
    pending: Vec<(usize, u64, u64)>,
    hz: f64,
}

impl ReviewTrace {
    /// On only when `EUC_SOAK_PUSH_TRACE` is set.
    pub fn from_env(clients: usize, hz: u32) -> Option<Self> {
        std::env::var_os("EUC_SOAK_PUSH_TRACE").map(|_| Self {
            rows: vec![VecDeque::new(); clients],
            pending: Vec::new(),
            hz: f64::from(hz),
        })
    }

    /// A movement `Review` about `client` at `tick`: prints the rows kept, and the next 5.
    pub fn review(&mut self, client: usize, tick: u64, detail: &str) {
        eprintln!("review trace: client {client} at tick {tick}: {detail}");
        if let Some(rows) = self.rows.get(client) {
            for r in rows
                .iter()
                .filter(|r| r.tick + 31 >= tick && r.tick <= tick)
            {
                eprintln!("  {}", r.line);
            }
        }
        self.pending.push((client, tick, AFTER));
    }

    /// Records every pawn's row after a server tick and prints those a window still wants.
    pub fn tick(&mut self, world: &World, pawns: &[Entity], conns: &[Option<ConnectionId>]) {
        let inputs = world.resource::<ServerInputs>();
        let feet_of = |e: Entity| {
            world
                .get::<ServerMotion>(e)
                .map(|m| [m.feet.0.x, m.feet.0.z])
        };
        let all: Vec<_> = pawns.iter().map(|&e| feet_of(e)).collect();
        for (i, &e) in pawns.iter().enumerate().take(self.rows.len()) {
            let Some(m) = world.get::<ServerMotion>(e).copied() else {
                continue;
            };
            let feet = [m.feet.0.x, m.feet.0.y, m.feet.0.z];
            let pushed = [m.pushed.x, m.pushed.y, m.pushed.z];
            let rows = &mut self.rows[i];
            let own = rows.back().filter(|p| m.tick > p.tick).map(|p| {
                let dt = (m.tick - p.tick) as f64 / self.hz;
                let push = [
                    pushed[0] - p.pushed[0],
                    pushed[1] - p.pushed[1],
                    pushed[2] - p.pushed[2],
                ];
                let (dx, dz) = (feet[0] - p.feet[0], feet[2] - p.feet[2]);
                (
                    dx.hypot(dz) / dt,
                    (dx - push[0]).hypot(dz - push[2]) / dt,
                    push,
                )
            });
            let c = world.get::<euc_gameplay::CharacterMovement>(e);
            let intent = world
                .get::<euc_gameplay::PawnInput>(e)
                .map(|p| p.0)
                .unwrap_or_default();
            let conn = conns.get(i).copied().flatten();
            let stats = conn.and_then(|c| inputs.and_then(|x| x.stats.get(&c)));
            let real = conn
                .and_then(|c| inputs.and_then(|x| x.timing.get(&c)))
                .map(|t| t.real);
            let diameter =
                2.0 * f64::from(euc_gameplay::MovementParams::default().shape(false).radius);
            let near = all
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .filter_map(|(j, q)| {
                    q.map(|q| ((feet[0] - q[0]).hypot(feet[2] - q[1]) - diameter, j))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let line = format!(
                "tick {}: mode {} {} crouched {} grounded {} speed {:.4}; intent axis {:?} crouch {} sprint {} jump {}; feet {feet:?}; feet speed, own speed (m/s), pushed difference {own:?}; pushed_out {:?}; discontinuity {:?}; input real {real:?}, late {}, synthesised {}; nearest pawn (gap m, client) {near:?}",
                m.tick,
                m.mode,
                c.map(|c| format!("{:?}", c.mode)).unwrap_or_default(),
                c.is_some_and(|c| c.crouched),
                c.is_some_and(|c| c.grounded),
                c.map_or(0.0, |c| c.velocity.x.hypot(c.velocity.z)),
                [intent.move_axis.x, intent.move_axis.y],
                intent.crouch,
                intent.sprint,
                intent.jump,
                c.map_or([0.0; 3], |c| [c.pushed_out.x, c.pushed_out.y, c.pushed_out.z]),
                m.discontinuity_tick,
                stats.map_or(0, |s| s.late),
                stats.map_or(0, |s| s.synthesized),
            );
            if rows.len() >= BEFORE {
                rows.pop_front();
            }
            rows.push_back(Row {
                feet,
                pushed,
                tick: m.tick,
                line: line.clone(),
            });
            for p in self.pending.iter_mut().filter(|p| p.0 == i && p.2 > 0) {
                eprintln!("  {line}");
                p.2 -= 1;
            }
        }
        self.pending.retain(|p| p.2 > 0);
    }
}
