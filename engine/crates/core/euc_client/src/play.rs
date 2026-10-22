//! The studio's Play in a game's window: pause, resume, step, eject, possess and stop over the
//! Play link.
//!
//! A client opened with [`ClientDesc::play`](crate::ClientDesc::play) reads the studio's
//! commands at the start of each frame. The game asks [`Client::play_ticks`](crate::Client::play_ticks)
//! how many of the fixed ticks it has due may run: all of them while running, none while paused,
//! and exactly the ticks a step asks for. Frames go on while paused, so the window stays live.
//! Eject and possess only flip [`Client::play_ejected`](crate::Client::play_ejected): the game
//! owns its camera, so it draws from a free camera while that is true.

use euc_kernel::pie::{PieCommand, PieLink, TickGate, MAX_TICKS_PER_PASS};

/// Play's state in a window: the link, its gate and the ticks the game has run.
pub(crate) struct WindowPlay {
    link: PieLink,
    gate: TickGate,
    ticks: u64,
    stopped: bool,
    /// The studio ejected the window to a free camera.
    ejected: bool,
    /// A step was running, so its end sends a status.
    stepping: bool,
}

impl WindowPlay {
    pub(crate) fn new(link: PieLink, paused: bool) -> Self {
        let play = Self {
            link,
            gate: TickGate::new(paused),
            ticks: 0,
            stopped: false,
            ejected: false,
            stepping: false,
        };
        play.status();
        play
    }

    /// Applies the commands that came in since the last frame.
    pub(crate) fn poll(&mut self) {
        let mut report = false;
        for command in self.link.poll() {
            match command {
                PieCommand::Stop => self.stopped = true,
                PieCommand::Status => report = true,
                PieCommand::Eject | PieCommand::Possess => {
                    let ejected = command == PieCommand::Eject;
                    if ejected != self.ejected {
                        self.ejected = ejected;
                        self.link.camera(ejected);
                    }
                }
                other => report |= self.gate.apply(other),
            }
        }
        self.stepping |= self.gate.pending_steps() > 0;
        if report {
            self.status();
        }
    }

    /// How many of `due` ticks may run this frame.
    pub(crate) fn allow(&mut self, due: u32) -> u32 {
        let ran = self.gate.allow(due, MAX_TICKS_PER_PASS);
        self.ticks += u64::from(ran);
        if self.stepping && self.gate.pending_steps() == 0 {
            self.stepping = false;
            self.status();
        }
        ran
    }

    pub(crate) fn paused(&self) -> bool {
        self.gate.paused()
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stopped
    }

    pub(crate) fn ejected(&self) -> bool {
        self.ejected
    }

    pub(crate) fn ticks(&self) -> u64 {
        self.ticks
    }

    fn status(&self) {
        self.link.status(Some(self.ticks), self.gate.paused(), None);
    }

    /// The last status and the bye, as the window closes.
    pub(crate) fn finish(&self, result: &Result<(), String>) {
        self.status();
        match result {
            Ok(()) if self.stopped => self.link.bye(0, "stopped"),
            Ok(()) => self.link.bye(0, "quit"),
            Err(error) => self.link.bye(1, error),
        }
    }
}
