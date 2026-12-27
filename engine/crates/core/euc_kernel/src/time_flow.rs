//! How fast a game's world runs: slow motion, hit stop and a pause that eases back in (KERN-52).
//!
//! A [`TimeFlow`] sits between real time and a [`TickClock`](crate::TickClock): each frame it
//! turns the real seconds that passed into game seconds, and the clock takes those. Slower time
//! means fewer ticks a frame, never shorter ones, so the simulation stays deterministic and the
//! world still draws between ticks. [`App::step_frames`](crate::App::step_frames) does this with
//! the app's own flow; a game that owns its clock calls [`TimeFlow::advance`] itself (the game
//! client does, `Client::game_dt`).
//!
//! Three things set the speed, and they work together:
//!
//! - [`TimeFlow::set_speed`] is the speed the game stays at, reached over an ease. A weapon
//!   wheel sets it to 0.2, and back to 1 as it closes.
//! - [`TimeFlow::slow_motion`] is a moment: down to a speed, held, and back to the speed the game
//!   stays at. A new one replaces the one running, from the speed it had reached.
//! - [`TimeFlow::freeze`] stops the game for a few hundredths of a second, as a big hit lands.
//!   What the other two were doing waits, and goes on after it.
//!
//! [`TimeFlow::pause`] stops all three where they are until [`TimeFlow::resume`], as a pause menu
//! or photo mode wants.
//!
//! Every length is in real seconds. The game time that passes is the exact integral of the
//! eased speed, so the same moment gives the same game time at 30 frames a second and at 240.
//!
//! A networked client's ticks follow the server's, so its flow is held at real time
//! ([`TimeFlow::hold_real_time`]) and these calls do nothing there. A server steps its ticks
//! with no flow at all.

/// The fastest a [`TimeFlow`] runs. A clock drops ticks past `kernel.max_catchup_ticks` a frame,
/// so faster would not be faster.
pub const MAX_GAME_SPEED: f64 = 4.0;

/// The longest [`TimeFlow::freeze`], real seconds. A longer stop is a [`TimeFlow::pause`].
pub const MAX_FREEZE_S: f64 = 1.0;

/// A moment at another speed. Lengths are real seconds; speed 1 is normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlowMotion {
    pub speed: f64,
    pub ease_in_s: f64,
    pub hold_s: f64,
    pub ease_out_s: f64,
}

impl Default for SlowMotion {
    fn default() -> Self {
        Self {
            speed: 0.3,
            ease_in_s: 0.1,
            hold_s: 0.6,
            ease_out_s: 0.4,
        }
    }
}

/// A change to the app's [`TimeFlow`] a phase callback asks for, with
/// [`PhaseContext::request_time`](crate::PhaseContext::request_time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimeRequest {
    /// [`TimeFlow::set_speed`].
    Speed { speed: f64, ease_s: f64 },
    /// [`TimeFlow::slow_motion`].
    SlowMotion(SlowMotion),
    /// [`TimeFlow::freeze`].
    Freeze { secs: f64 },
    /// [`TimeFlow::reset`].
    Reset,
}

/// Turns real time into game time. See the module docs.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeFlow {
    /// The speed the game stays at when no moment runs.
    base: f64,
    ramp: Ramp,
    /// What is left of a slow motion after its ramp in: the hold, and the ease back.
    moment: Option<Moment>,
    freeze_left_s: f64,
    /// Stopped by [`TimeFlow::pause`]: everything above waits.
    paused: bool,
    held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Moment {
    hold_left_s: f64,
    ease_out_s: f64,
}

/// The speed easing between two values. At its end it stays at `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ramp {
    from: f64,
    to: f64,
    len_s: f64,
    at_s: f64,
}

impl Ramp {
    fn still(speed: f64) -> Self {
        Self {
            from: speed,
            to: speed,
            len_s: 0.0,
            at_s: 0.0,
        }
    }

    fn done(&self) -> bool {
        self.at_s >= self.len_s
    }

    fn speed(&self) -> f64 {
        if self.done() {
            return self.to;
        }
        let u = self.at_s / self.len_s;
        self.from + (self.to - self.from) * u * u * (3.0 - 2.0 * u)
    }

    /// Game seconds from the ramp's start to `at` into it: the integral of the smoothstep.
    fn game_until(&self, at: f64) -> f64 {
        let u = at / self.len_s;
        self.len_s * (self.from * u + (self.to - self.from) * (u * u * u - 0.5 * u * u * u * u))
    }

    /// Moves on by at most `left` real seconds: the real time used, and the game time it gave.
    fn take(&mut self, left: f64) -> (f64, f64) {
        let rest = self.len_s - self.at_s;
        let (used, at) = if left >= rest {
            (rest, self.len_s)
        } else {
            (left, self.at_s + left)
        };
        let game = self.game_until(at) - self.game_until(self.at_s);
        self.at_s = at;
        (used, game.max(0.0))
    }
}

impl Default for TimeFlow {
    fn default() -> Self {
        Self {
            base: 1.0,
            ramp: Ramp::still(1.0),
            moment: None,
            freeze_left_s: 0.0,
            paused: false,
            held: false,
        }
    }
}

/// A length in seconds: anything that is not a positive number is 0.
fn secs(s: f64) -> f64 {
    if s.is_finite() {
        s.max(0.0)
    } else {
        0.0
    }
}

/// A speed: 0 to [`MAX_GAME_SPEED`], and 1 for what is not a number.
fn speed_of(speed: f64) -> f64 {
    if speed.is_finite() {
        speed.clamp(0.0, MAX_GAME_SPEED)
    } else {
        1.0
    }
}

impl TimeFlow {
    /// Normal speed.
    pub fn new() -> Self {
        Self::default()
    }

    fn ease_to(&mut self, speed: f64, ease_s: f64) {
        self.ramp = Ramp {
            from: self.ramp.speed(),
            to: speed,
            len_s: secs(ease_s),
            at_s: 0.0,
        };
    }

    /// Runs the game at `speed` from now on (0 pauses it, 1 is normal, at most
    /// [`MAX_GAME_SPEED`]), easing there from the current speed over `ease_s` real seconds.
    /// While a [`slow_motion`](Self::slow_motion) runs, this is the speed it comes back to.
    pub fn set_speed(&mut self, speed: f64, ease_s: f64) {
        if self.held {
            return;
        }
        self.base = speed_of(speed);
        if self.moment.is_none() {
            self.ease_to(self.base, ease_s);
        }
    }

    /// Slows the game for a moment, then eases it back to the speed it stays at. It starts from
    /// the current speed and replaces a slow motion still running.
    pub fn slow_motion(&mut self, slow: SlowMotion) {
        if self.held {
            return;
        }
        self.ease_to(speed_of(slow.speed), slow.ease_in_s);
        self.moment = Some(Moment {
            hold_left_s: secs(slow.hold_s),
            ease_out_s: secs(slow.ease_out_s),
        });
    }

    /// Stops the game for `secs` real seconds (at most [`MAX_FREEZE_S`]), then goes on as it
    /// was: a hit stop. While one runs, the longer of the two is what is left, so many hits at
    /// once do not add up.
    pub fn freeze(&mut self, secs: f64) {
        if self.held {
            return;
        }
        self.freeze_left_s = self.freeze_left_s.max(self::secs(secs).min(MAX_FREEZE_S));
    }

    /// Stops the game until [`Self::resume`], and says whether it is stopped: `false` in a flow
    /// held at real time. A slow motion, a freeze or an ease that runs waits, and goes on where
    /// it was. Pausing twice is one pause: whatever pauses a game that may be paused already
    /// remembers [`Self::paused`] and resumes only what it stopped.
    pub fn pause(&mut self) -> bool {
        self.paused = !self.held;
        self.paused
    }

    /// Goes on after [`Self::pause`].
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Whether [`Self::pause`] holds the game now.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Back to normal speed at once, and out of a pause, as a new level or a cut to a cinematic wants.
    pub fn reset(&mut self) {
        *self = Self {
            held: self.held,
            ..Self::default()
        };
    }

    /// Applies a request.
    pub fn apply(&mut self, request: TimeRequest) {
        match request {
            TimeRequest::Speed { speed, ease_s } => self.set_speed(speed, ease_s),
            TimeRequest::SlowMotion(slow) => self.slow_motion(slow),
            TimeRequest::Freeze { secs } => self.freeze(secs),
            TimeRequest::Reset => self.reset(),
        }
    }

    /// Moves on by one frame of `real_dt` seconds and returns the game seconds in it, for a tick
    /// clock's `advance`. A time that is not a positive number moves nothing.
    pub fn advance(&mut self, real_dt: f64) -> f64 {
        if self.paused {
            return 0.0;
        }
        let mut left = secs(real_dt);
        let mut game = 0.0;
        while left > 0.0 {
            if self.freeze_left_s > 0.0 {
                let used = left.min(self.freeze_left_s);
                self.freeze_left_s -= used;
                left -= used;
            } else if !self.ramp.done() {
                let (used, passed) = self.ramp.take(left);
                left -= used;
                game += passed;
            } else if let Some(moment) = &mut self.moment {
                let used = left.min(moment.hold_left_s);
                moment.hold_left_s -= used;
                left -= used;
                game += self.ramp.to * used;
                if moment.hold_left_s <= 0.0 {
                    let ease = moment.ease_out_s;
                    self.moment = None;
                    self.ease_to(self.base, ease);
                }
            } else {
                game += self.ramp.to * left;
                left = 0.0;
            }
        }
        game
    }

    /// The speed now, 1 for normal. A [`freeze`](Self::freeze) does not show in it: sound that
    /// slows with the game follows this, so the hit that froze the game is still heard. A
    /// [`pause`](Self::pause) does: it is 0.
    pub fn speed(&self) -> f64 {
        if self.paused {
            return 0.0;
        }
        self.ramp.speed()
    }

    /// Whether a [`freeze`](Self::freeze) holds the game now.
    pub fn frozen(&self) -> bool {
        self.freeze_left_s > 0.0
    }

    /// Whether the game runs at another speed than normal, or is about to.
    pub fn altered(&self) -> bool {
        self.paused
            || self.frozen()
            || self.moment.is_some()
            || !self.ramp.done()
            || self.ramp.to != 1.0
    }

    /// Holds the flow at real time for good: from now on nothing changes the speed. A networked
    /// client's plugin calls it, since its ticks must keep up with the server's.
    pub fn hold_real_time(&mut self) {
        *self = Self {
            held: true,
            ..Self::default()
        };
    }

    /// Whether the flow is held at real time ([`hold_real_time`](Self::hold_real_time)).
    pub fn held(&self) -> bool {
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Game seconds over `real` seconds at `fps`, after `start`.
    fn run(start: impl Fn(&mut TimeFlow), real: f64, fps: f64) -> f64 {
        let mut flow = TimeFlow::new();
        start(&mut flow);
        let frames = (real * fps).round() as u32;
        (0..frames).map(|_| flow.advance(1.0 / fps)).sum()
    }

    #[test]
    fn normal_speed_passes_time_through_unchanged() {
        let mut flow = TimeFlow::new();
        for dt in [1.0 / 60.0, 0.1, 1e-9, 3.7] {
            assert_eq!(flow.advance(dt).to_bits(), dt.to_bits());
        }
        for dt in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(flow.advance(dt), 0.0);
        }
        assert!(!flow.altered());
    }

    #[test]
    fn a_moment_gives_the_same_game_time_at_any_frame_rate() {
        let slow = SlowMotion {
            speed: 0.3,
            ease_in_s: 0.13,
            hold_s: 0.41,
            ease_out_s: 0.37,
        };
        let start = |f: &mut TimeFlow| {
            f.slow_motion(slow);
            f.freeze(0.07);
        };
        // The freeze gives nothing, an ease the mean of its ends, the hold its speed.
        let exact = 0.65 * 0.13 + 0.3 * 0.41 + 0.65 * 0.37 + (2.0 - 0.07 - 0.13 - 0.41 - 0.37);
        for fps in [30.0, 60.0, 144.0, 240.0, 0.5] {
            let game = run(start, 2.0, fps);
            assert!((game - exact).abs() < 1e-9, "{fps}: {game} not {exact}");
        }
    }

    #[test]
    fn a_new_speed_eases_from_the_current_one() {
        let mut flow = TimeFlow::new();
        flow.set_speed(0.0, 1.0);
        flow.advance(0.5);
        let half = flow.speed();
        assert!((half - 0.5).abs() < 1e-12);
        flow.slow_motion(SlowMotion::default());
        assert_eq!(flow.speed(), half, "no jump");
        // The moment comes back to the speed set, even one set while it runs.
        flow.set_speed(0.5, 0.0);
        flow.advance(5.0);
        assert_eq!(flow.speed(), 0.5);
        // A menu: stopped at once, eased back.
        flow.set_speed(0.0, 0.0);
        assert_eq!(flow.advance(1.0), 0.0);
        flow.set_speed(1.0, 0.4);
        assert!((flow.advance(0.4) - 0.2).abs() < 1e-12);
        assert_eq!((flow.speed(), flow.altered()), (1.0, false));
    }

    #[test]
    fn freezes_do_not_add_up_and_what_ran_waits() {
        let mut flow = TimeFlow::new();
        flow.freeze(0.05);
        flow.freeze(0.08);
        flow.freeze(0.02);
        assert!(flow.frozen());
        assert_eq!(flow.speed(), 1.0, "sound is not frozen");
        assert!((flow.advance(0.1) - 0.02).abs() < 1e-12);
        flow.freeze(100.0);
        assert!((flow.advance(3.0) - 2.0).abs() < 1e-12, "capped");
    }

    #[test]
    fn odd_values_are_made_safe_and_reset_clears() {
        let mut flow = TimeFlow::new();
        flow.set_speed(f64::NAN, f64::NAN);
        assert_eq!(flow.speed(), 1.0);
        flow.set_speed(1e9, -4.0);
        assert_eq!(flow.speed(), MAX_GAME_SPEED);
        flow.set_speed(-3.0, 0.0);
        assert_eq!(flow.speed(), 0.0);
        flow.freeze(f64::INFINITY);
        assert!(!flow.frozen());
        flow.slow_motion(SlowMotion {
            speed: 0.1,
            ease_in_s: 0.0,
            hold_s: 0.0,
            ease_out_s: 0.0,
        });
        flow.apply(TimeRequest::Reset);
        assert_eq!(flow, TimeFlow::new());
    }

    #[test]
    fn a_pause_holds_what_runs_and_gives_it_back() {
        let slow = SlowMotion::default();
        let moment = |flow: &mut TimeFlow| {
            flow.set_speed(0.8, 0.2);
            flow.slow_motion(slow);
            flow.freeze(0.05);
        };
        let (mut plain, mut stopped) = (TimeFlow::new(), TimeFlow::new());
        moment(&mut plain);
        moment(&mut stopped);
        let mut game = (0.0, 0.0);
        for frame in 0..240 {
            if frame % 7 == 3 {
                let speed = stopped.speed();
                assert!(stopped.pause() && stopped.pause() && stopped.paused());
                assert!(stopped.altered());
                assert_eq!((stopped.advance(5.0), stopped.speed()), (0.0, 0.0));
                stopped.resume();
                assert_eq!(stopped.speed(), speed);
            }
            game.0 += plain.advance(1.0 / 60.0);
            game.1 += stopped.advance(1.0 / 60.0);
        }
        assert_eq!((game.0, &plain), (game.1, &stopped));

        // What is asked for in a pause waits for its end, and a reset ends it.
        stopped.reset();
        stopped.pause();
        stopped.freeze(0.05);
        stopped.set_speed(0.5, 0.0);
        assert_eq!(stopped.advance(1.0), 0.0);
        stopped.resume();
        assert!((stopped.advance(0.15) - 0.05).abs() < 1e-12);
        stopped.pause();
        stopped.reset();
        assert_eq!(stopped, TimeFlow::new());
    }

    #[test]
    fn a_held_flow_stays_at_real_time() {
        let mut flow = TimeFlow::new();
        flow.set_speed(0.2, 0.0);
        flow.hold_real_time();
        flow.set_speed(0.5, 0.0);
        flow.freeze(0.5);
        flow.slow_motion(SlowMotion::default());
        assert!(!flow.pause() && !flow.paused());
        flow.reset();
        assert!(flow.held() && !flow.altered());
        assert_eq!(flow.advance(0.25), 0.25);
    }
}
