//! The NETC-42 trace class: corrections a client took because it predicted its pawn against
//! another pawn where the server did not have it (ruling (a) of
//! `reviews/p4-architect-questions-2026-12-15-ruling.md`, "add a NETC-42 trace class").
//!
//! A correction of client `i` at frame `f` is in the class when, over the [`WINDOW`] frames up
//! to it:
//! - the server ran `i` on no synthesised input frame and pushed it out of no pawn (the
//!   classes PHYS-25 PR B's push trace names apart), and
//! - on some frame the client had its pawn within [`CONTACT_M`] of another pawn's collision
//!   proxy (its led pose when the prediction led one, else its newest server pose) while the
//!   server had the two at least [`APART_M`] further apart.
//!
//! That is the signature NETC-42's WP gives (R111 of PHYS-25 PR B's measurement review). The
//! row is always kept: it reads the worlds the soak already holds.

use std::collections::VecDeque;

use serde::Serialize;

/// Frames of context before a correction.
pub const WINDOW: u64 = 30;
/// A client gap at or under this (surface to surface, metres) is contact.
pub const CONTACT_M: f64 = 0.05;
/// The server's gap at least this much more than the client's.
pub const APART_M: f64 = 0.1;

/// The run's corrections and the class's, over every client.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Netc42Row {
    /// Every correction (a frame on which a client's corrected count moved).
    pub corrections: u64,
    /// Of those, 0.25 m or more.
    pub over_quarter_m: u64,
    /// Of those, over 2 m.
    pub over_2_m: u64,
    pub largest_m: f32,
    /// Corrections in the class.
    pub class: u64,
    pub class_over_quarter_m: u64,
    pub class_largest_m: f32,
    /// The client and frame of the class's largest.
    pub class_largest_at: Option<(usize, u64)>,
    /// Anti-cheat's movement findings at `Review` or above about a client.
    pub movement_findings: u64,
    /// Over every client's prediction: proxies led, stopped at the client's own pawn, and
    /// stopped short of static geometry.
    pub led_posed: u64,
    pub led_met: u64,
    pub led_blocked: u64,
}

#[derive(Clone, Copy, Default)]
struct Frame {
    frame: u64,
    /// Client gap and the server's at the same frame, when both were seen.
    gaps: Option<(f64, f64)>,
    synthesised: bool,
    pushed: bool,
}

/// The per-client window and the row.
pub struct Netc42Trace {
    windows: Vec<VecDeque<Frame>>,
    last_pushed: Vec<Option<[f64; 3]>>,
    pub row: Netc42Row,
}

impl Netc42Trace {
    pub fn new(clients: usize) -> Self {
        Self {
            windows: vec![VecDeque::with_capacity(WINDOW as usize + 2); clients],
            last_pushed: vec![None; clients],
            row: Netc42Row::default(),
        }
    }

    fn at(&mut self, i: usize, frame: u64) -> &mut Frame {
        let w = &mut self.windows[i];
        if w.back().is_none_or(|f| f.frame != frame) {
            while w.front().is_some_and(|f| f.frame + WINDOW < frame) {
                w.pop_front();
            }
            w.push_back(Frame {
                frame,
                ..Frame::default()
            });
        }
        w.back_mut().expect("pushed")
    }

    /// Client `i`'s gap to its nearest other pawn's proxy and the server's gap between the same
    /// two, on `frame`.
    pub fn gaps(&mut self, i: usize, frame: u64, client: f64, server: f64) {
        if client.is_finite() && server.is_finite() {
            self.at(i, frame).gaps = Some((client, server));
        }
    }

    /// The server's push-out total for `i` after `frame`: a change is a push.
    pub fn pushed(&mut self, i: usize, frame: u64, total: [f64; 3]) {
        if self.last_pushed[i].is_some_and(|last| last != total) {
            self.at(i, frame).pushed = true;
        }
        self.last_pushed[i] = Some(total);
    }

    /// The server ran `i` on a synthesised input frame on `frame`.
    pub fn synthesised(&mut self, i: usize, frame: u64) {
        self.at(i, frame).synthesised = true;
    }

    pub fn movement_finding(&mut self) {
        self.row.movement_findings += 1;
    }

    /// A correction of `moved` metres of client `i` on `frame`.
    pub fn correction(&mut self, i: usize, frame: u64, moved: f32) {
        let r = &mut self.row;
        r.corrections += 1;
        r.over_quarter_m += u64::from(moved >= 0.25);
        r.over_2_m += u64::from(moved > 2.0);
        r.largest_m = r.largest_m.max(moved);
        let w = &self.windows[i];
        let near = w
            .iter()
            .filter(|f| f.frame + WINDOW >= frame && f.frame <= frame);
        let clean = near.clone().all(|f| !f.synthesised && !f.pushed);
        let contact = near
            .filter_map(|f| f.gaps)
            .any(|(c, s)| c <= CONTACT_M && s >= c + APART_M);
        if clean && contact {
            r.class += 1;
            r.class_over_quarter_m += u64::from(moved >= 0.25);
            if moved > r.class_largest_m {
                r.class_largest_m = moved;
                r.class_largest_at = Some((i, frame));
            }
        }
    }
}

/// The row's line in the soak's summary.
pub fn summary(r: &Netc42Row) -> String {
    {
        format!(
            "  NETC-42 class (reported): corrections {}, of 0.25 m or more {}, over 2 m {}, largest {:.3} m; in the class {}, of 0.25 m or more {}, largest {:.3} m at {:?}; movement findings {}; led proxies {} (met the client's pawn {}, blocked by statics {})\n",
            r.corrections,
            r.over_quarter_m,
            r.over_2_m,
            r.largest_m,
            r.class,
            r.class_over_quarter_m,
            r.class_largest_m,
            r.class_largest_at,
            r.movement_findings,
            r.led_posed,
            r.led_met,
            r.led_blocked
        )
    }
}
