//! The server's local seats (BEH-10): players the server runs itself, such as fill bots.
//!
//! A seat is a [`ConnectionId`] in the range transport never allocates
//! ([`ConnectionId::local_seat`]), so a bot is keyed like a client everywhere input and ownership
//! are: its frame goes in [`crate::ServerInputs::by_connection`] each tick, its pawn carries
//! `Owner(seat)`, and the server's one prediction step moves and fires it. There is no second
//! movement or fire path, and the server's input record replays a bot without its brain.
//!
//! "Has an `Owner`" therefore no longer means "a remote client owns it". Every server path that
//! asks that question reads [`LocalSeats`] or [`ConnectionId::is_local_seat`].
//!
//! **Generations.** A seat refilled after its bot left takes the seat number's next generation
//! (1 to 255, then 1 again), so a `ConnectionId` is never reused between two ticks and the new
//! bot never inherits the old one's per-connection state. [`LocalSeats::take_left`] hands the
//! closed seats to the host, which reports them to anti-cheat as having left.
//!
//! **Order.** Seats sort after every transport connection (their ids are above every 24-bit
//! transport id), so in every map keyed by `ConnectionId` the clients come first and the seats
//! after, in id order. Nothing may depend on seats being first.

use euc_transport::ConnectionId;

/// The most seats a server opens at once: one per seat number.
pub const MAX_LOCAL_SEATS: usize = 256;

/// The live seats, sorted, and the ones closed since the host last took them. A server
/// resource, installed by `NetcodeServerPlugin`.
#[derive(Clone, Debug)]
pub struct LocalSeats {
    live: Vec<ConnectionId>,
    /// The generation each seat number last used; 0 never used.
    generations: [u8; MAX_LOCAL_SEATS],
    left: Vec<ConnectionId>,
}

impl Default for LocalSeats {
    fn default() -> Self {
        Self {
            live: Vec::new(),
            generations: [0; MAX_LOCAL_SEATS],
            left: Vec::new(),
        }
    }
}

impl euc_ecs::Resource for LocalSeats {}

impl LocalSeats {
    /// Opens the lowest free seat number in its next generation. `None` when all are taken.
    pub fn open(&mut self) -> Option<ConnectionId> {
        let n = (0..MAX_LOCAL_SEATS).find(|&n| {
            !self
                .live
                .iter()
                .any(|s| s.seat().is_some_and(|(m, _)| usize::from(m) == n))
        })?;
        let generation = match self.generations[n] {
            u8::MAX => 1,
            g => g + 1,
        };
        self.generations[n] = generation;
        let seat = ConnectionId::local_seat(n as u8, generation);
        let at = self.live.binary_search(&seat).unwrap_or_else(|at| at);
        self.live.insert(at, seat);
        Some(seat)
    }

    /// Closes `seat`; it is reported by the next [`Self::take_left`]. False if it was not live.
    pub fn close(&mut self, seat: ConnectionId) -> bool {
        let Ok(at) = self.live.binary_search(&seat) else {
            return false;
        };
        self.live.remove(at);
        if let Err(at) = self.left.binary_search(&seat) {
            self.left.insert(at, seat);
        }
        true
    }

    /// The live seats, sorted.
    pub fn live(&self) -> &[ConnectionId] {
        &self.live
    }

    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// Whether `id` is a live seat.
    pub fn contains(&self, id: ConnectionId) -> bool {
        self.live.binary_search(&id).is_ok()
    }

    /// The seats closed since the last call, sorted.
    pub fn take_left(&mut self) -> Vec<ConnectionId> {
        std::mem::take(&mut self.left)
    }
}

/// The number of bots that fill a session to `fill` participants with `clients` connected:
/// `ai.bot_fill` is the participant count to fill to, not a bot count (BEH-10).
pub fn bots_to_fill(fill: u32, clients: usize) -> usize {
    (fill as usize).saturating_sub(clients).min(MAX_LOCAL_SEATS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refilled_seat_takes_a_new_generation_and_reports_the_old() {
        let mut seats = LocalSeats::default();
        let a = seats.open().unwrap();
        let b = seats.open().unwrap();
        assert_eq!(a.seat(), Some((0, 1)));
        assert_eq!(b.seat(), Some((1, 1)));
        assert!(a.is_local_seat() && b.is_local_seat());
        assert!(seats.close(a));
        assert!(!seats.close(a));
        let c = seats.open().unwrap();
        assert_eq!(c.seat(), Some((0, 2)));
        assert_ne!(a, c);
        assert_eq!(seats.take_left(), vec![a]);
        assert!(seats.take_left().is_empty());
        // Sorted by id: generation, then seat number.
        assert_eq!(seats.live(), &[b, c]);
        // Every seat sorts after every transport id.
        assert!(ConnectionId(1023 << 14 | 0x3FFF) < ConnectionId::local_seat(0, 1));
        assert_eq!(bots_to_fill(16, 4), 12);
        assert_eq!(bots_to_fill(2, 4), 0);
    }

    #[test]
    fn the_generation_wraps_past_zero() {
        let mut seats = LocalSeats::default();
        for g in 1..=u8::MAX {
            let s = seats.open().unwrap();
            assert_eq!(s.seat(), Some((0, g)));
            seats.close(s);
        }
        assert_eq!(seats.open().unwrap().seat(), Some((0, 1)));
    }
}
