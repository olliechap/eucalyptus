//! How many pieces of debris may move, by how long steps take (PHYS-13b).

/// Steps in a row over the target before fewer may move. One long step alone may be anything.
const LATE: u32 = 3;
/// The steps after which more may move again, once each took no more than [`IN_HAND`] of the target.
const CALM: u32 = 60;
const IN_HAND: f32 = 0.6;
/// How much of the target the steps are to take once some of it is frozen.
const AIM: f32 = 0.9;
/// The least that is left of what moves when it is cut, and what comes back at a time.
const LEAST_LEFT: f32 = 0.5;
const MORE: f32 = 1.25;

/// Cuts how much debris moves while physics steps take too long, and lets it grow back once they have room again.
///
/// After each step, [`DebrisLod::keep`] says how many pieces may move: hand that to [`crate::PhysicsWorld::freeze_to_count`] with
/// the debris in order, least important first.
///
/// **Only for a client's own, cosmetic pieces, that touch nothing predicted or shared.** How long a step takes differs from machine to
/// machine and from run to run, so a server, a replay, or a world stepped in lockstep that freezes by it would part from the others.
/// Those freeze by a count that all agree on. A piece that freezes changes what it touches, so give these a layer of their own that only
/// meets the ground, or a world of their own.
///
/// What it does not do:
/// - It lets nothing go. When it says that more may move, call [`crate::PhysicsWorld::unfreeze_bodies`] or let new pieces have the room.
/// - It does not know whether debris is what takes long. Where the rest of a step is over the target, the debris goes down to one piece
///   and the steps stay long, and it comes back over many seconds.
/// - Pieces that are awake may stop in the air, once none that sleep are left to freeze. Fade them, or remove them.
///
/// ```
/// use euc_physics::DebrisLod;
///
/// let mut lod = DebrisLod::new(3.0, 1_500);
/// assert_eq!(lod.keep(2.0, 1_500), 1_500);
/// // Two long steps are let be, and the third is one too many.
/// lod.keep(4.0, 1_500);
/// lod.keep(4.0, 1_500);
/// assert_eq!(lod.keep(4.0, 1_500), 1_012);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct DebrisLod {
    target_ms: f32,
    most: usize,
    keep: usize,
    late: u32,
    calm: u32,
    /// Whether some was frozen after the last step. The next one takes longer for it.
    is_cut: bool,
}

impl DebrisLod {
    /// `target_ms` is how long a step may take, in milliseconds, and `most` how many pieces may move while it does not.
    pub fn new(target_ms: f32, most: usize) -> DebrisLod {
        DebrisLod {
            target_ms: target_ms.max(0.0),
            most,
            keep: most,
            late: 0,
            calm: 0,
            is_cut: false,
        }
    }

    /// Notes that the last step took `step_ms` with `moving` pieces of debris not frozen, asleep or not, and says how many may be from
    /// now on. Never none, or a game whose steps are long for another reason would have all its debris stop in the air.
    pub fn keep(&mut self, step_ms: f32, moving: usize) -> usize {
        if std::mem::take(&mut self.is_cut) {
            return self.keep;
        }
        self.late = if step_ms > self.target_ms {
            self.late + 1
        } else {
            0
        };
        let is_calm = step_ms <= self.target_ms * IN_HAND;
        self.calm = if is_calm { self.calm + 1 } else { 0 };
        if self.late == LATE {
            // What it takes grows about as the number of those awake does. Sleeping ones are in `moving` too, so it may cut too few.
            let share = (self.target_ms * AIM / step_ms).max(LEAST_LEFT);
            let now = moving.min(self.keep);
            self.keep = ((now as f32 * share) as usize).max(1).min(self.most);
            (self.late, self.is_cut) = (0, true);
        } else if self.calm == CALM {
            self.keep = ((self.keep as f32 * MORE).ceil() as usize).min(self.most);
            self.calm = 0;
        }
        self.keep
    }
}

#[cfg(test)]
mod tests {
    use super::DebrisLod;

    /// Steps that take as long as what moves is many, plus what the rest of the world takes: the debris comes under the target soon and
    /// stays, neither far under it nor to and fro.
    #[test]
    fn debris_comes_down_to_what_the_steps_have_room_for() {
        for rest in [0.0, 1.0, 2.0] {
            let mut lod = DebrisLod::new(3.0, 20_000);
            let mut moving = 20_000;
            let mut counts = Vec::new();
            for _ in 0..600 {
                let took = rest + moving as f32 * 0.001;
                moving = moving.min(lod.keep(took, moving));
                counts.push(moving);
            }
            let fits = (3.0 - rest) * 1000.0;
            assert!(counts[40] as f32 <= fits, "{rest}: {} after 40", counts[40]);
            assert!(
                counts[599] as f32 >= fits * 0.4,
                "{rest}: {} in the end",
                counts[599]
            );
        }
    }

    #[test]
    fn one_long_step_freezes_nothing() {
        let mut lod = DebrisLod::new(3.0, 1_500);
        for tick in 0..600 {
            let took = if tick % 3 == 2 { 2.0 } else { 30.0 };
            assert_eq!(lod.keep(took, 1_500), 1_500, "{tick}");
        }
    }

    #[test]
    fn debris_comes_back_when_there_is_room() {
        let mut lod = DebrisLod::new(3.0, 1_000);
        let few = (0..61).map(|_| lod.keep(12.0, 1_000)).last().unwrap();
        assert!((1..20).contains(&few), "{few}");
        // Not where it is only just under the target.
        (0..600).for_each(|_| assert_eq!(lod.keep(2.5, few), few));
        assert_eq!((0..3_000).map(|_| lod.keep(1.0, few)).last(), Some(1_000));
    }

    #[test]
    fn what_is_no_number_does_no_harm() {
        let mut lod = DebrisLod::new(f32::NAN, 10);
        assert_eq!(lod.keep(1.0, 0), 10);
        assert!((0..9).all(|_| lod.keep(f32::INFINITY, 10) >= 1));
        assert!((0..9).all(|_| lod.keep(f32::NAN, 10) >= 1));
        assert_eq!(DebrisLod::new(3.0, 0).keep(9.0, 0), 0);
    }
}
