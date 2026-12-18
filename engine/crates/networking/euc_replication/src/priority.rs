//! Priorities and the bandwidth budget (REPL-07, ruled in `reviews/repl07-plan-review.md`).
//!
//! An entity that needs a send has waited `age = tick − covered` ticks (`covered` falls back to
//! `acked` on loss, or to the entity's birth when it was never sent), so the accumulator is
//! evaluated lazily from the hot record: `priority = weight × age`, boosted when the entity's
//! newest change is this tick. Weights are log-quantised to a `u8` and read through a fixed
//! table, so every comparison is on integers and ties break by index.
//!
//! Each send writes owned entities first (to their owner, even in debt), then due entities
//! (waited at least `tick_rate / min_hz` ticks) oldest first, then the rest by priority,
//! until the client's byte budget is spent.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::NetEntity;

/// `2^(k/8) × 2^20`, rounded: the weight table's mantissas.
const MANTISSA: [u64; 8] = [
    1_048_576, 1_143_480, 1_246_974, 1_359_835, 1_482_910, 1_617_125, 1_763_488, 1_923_097,
];

/// The quantised weight of exactly 1.
pub(crate) const UNIT: u8 = 128;

/// A quantised weight's value: `2^((q − 128)/8) × 2^20`, from 2^4 to about 2^36. Never 0.
pub(crate) const fn weight_value(q: u8) -> u64 {
    let e = q as i32 - UNIT as i32;
    let m = MANTISSA[e.rem_euclid(8) as usize];
    let shift = e.div_euclid(8);
    if shift >= 0 {
        m << shift
    } else {
        m >> (-shift)
    }
}

const fn table() -> [u64; 256] {
    let mut t = [0u64; 256];
    let mut q = 0;
    while q < 256 {
        t[q] = weight_value(q as u8);
        q += 1;
    }
    t
}

/// Every quantised weight's value, ascending.
pub(crate) static WEIGHTS: [u64; 256] = table();

/// The quantised weight nearest below or at `w` (at least the smallest): a positive factor
/// such as `base_priority × distance × view × scale`. Not finite or not positive gives the
/// smallest weight, which is still above 0.
pub(crate) fn quantise(w: f64) -> u8 {
    if !(w.is_finite() && w > 0.0) {
        return 0;
    }
    let scaled = w * (1u64 << 20) as f64;
    // The last table entry at or below `scaled`.
    let i = WEIGHTS.partition_point(|&v| (v as f64) <= scaled);
    i.saturating_sub(1).min(255) as u8
}

/// Two quantised weights multiplied: their logs add.
pub(crate) fn combine(a: u8, b: u8) -> u8 {
    (i32::from(a) + i32::from(b) - i32::from(UNIT)).clamp(0, 255) as u8
}

/// The distance factor: `clamp(1 − d / radius, 0.05, 1)²`.
pub(crate) fn distance_factor(distance_m: f64, radius_m: f64) -> f64 {
    let f = if radius_m > 0.0 {
        (1.0 - distance_m / radius_m).clamp(0.05, 1.0)
    } else {
        1.0
    };
    f * f
}

/// The view factor: 2 in front of the view.
pub(crate) fn view_factor(in_view: bool) -> f64 {
    if in_view {
        2.0
    } else {
        1.0
    }
}

/// Ages above this count as this: past every deadline, and it keeps priorities in `u64`.
pub(crate) const MAX_AGE: u64 = 1 << 20;

/// One entity that needs a send this tick, as the selection sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub net: NetEntity,
    /// Ticks since its state was covered (or since birth).
    pub age: u64,
    /// The quantised weight (class, components, distance, view and policy scale).
    pub weight: u8,
    /// Sent to its owner every send, outside the budget (REPL-24).
    pub owned: bool,
    /// Its newest change is this tick (`repl.change_boost`).
    pub changed_now: bool,
    /// Due once its age reaches this: `tick_rate / min_hz` ticks.
    pub due_after: u64,
    /// The order key, set by [`order`]: see [`Candidate::rank`].
    pub rank: u128,
    /// Where the caller keeps the entity's record; not part of the order.
    pub slot: u32,
}

/// The tiers a send writes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Owned,
    Due,
    Ranked,
}

impl Candidate {
    pub fn tier(&self) -> Tier {
        if self.owned {
            Tier::Owned
        } else if self.age >= self.due_after {
            Tier::Due
        } else {
            Tier::Ranked
        }
    }

    /// `weight × age`, boosted by `boost` (numerator over [`BOOST_DEN`]) when it changed this
    /// tick.
    pub fn priority(&self, boost: u64) -> u64 {
        let age = self.age.min(MAX_AGE);
        let p = WEIGHTS[usize::from(self.weight)] * age;
        if self.changed_now {
            p / BOOST_DEN * boost + p % BOOST_DEN * boost / BOOST_DEN
        } else {
            p
        }
    }

    /// The order key, smaller first: owned by index, due by age (oldest first) then index, the
    /// rest by priority (highest first) then index. Unique per entity.
    fn key(&self, boost: u64) -> (Tier, Reverse<u64>, u32) {
        let index = self.net.index();
        match self.tier() {
            Tier::Owned => (Tier::Owned, Reverse(0), index),
            // Earliest deadline first: the most ticks past its deadline.
            Tier::Due => (
                Tier::Due,
                Reverse(self.age.min(MAX_AGE) + (MAX_AGE - self.due_after.min(MAX_AGE))),
                index,
            ),
            Tier::Ranked => (Tier::Ranked, Reverse(self.priority(boost)), index),
        }
    }

    /// [`Self::key`] packed into one integer with the same order: the tier, then the value
    /// from the top down, then the index.
    pub fn rank(&self, boost: u64) -> u128 {
        let (tier, Reverse(value), index) = self.key(boost);
        (u128::from(tier as u8) << 96) | (u128::from(u64::MAX - value) << 32) | u128::from(index)
    }
}

/// `repl.change_boost`'s denominator: the boost is held as sixteenths.
pub const BOOST_DEN: u64 = 16;

/// `repl.change_boost` as sixteenths, at least 16 (no boost).
pub(crate) fn boost_num(change_boost: f32) -> u64 {
    if change_boost.is_finite() {
        ((f64::from(change_boost) * BOOST_DEN as f64).round() as u64)
            .clamp(BOOST_DEN, 64 * BOOST_DEN)
    } else {
        BOOST_DEN
    }
}

/// Orders `cands` for writing: every owned and due entity first, then the top `k` ranked ones,
/// each tier in key order. Entries past the owned, due and top-`k` prefix are in no order.
/// Returns the length of the ordered prefix.
pub fn order(cands: &mut [Candidate], boost: u64, k: usize) -> usize {
    for c in cands.iter_mut() {
        c.rank = c.rank(boost);
    }
    let first = partition(cands, |c| c.tier() != Tier::Ranked);
    cands[..first].sort_unstable_by_key(|c| c.rank);
    first + order_top(&mut cands[first..], k)
}

/// Puts the `k` smallest ranks of `rest` first, in order; returns how many that is.
fn order_top(rest: &mut [Candidate], k: usize) -> usize {
    let k = k.min(rest.len());
    if k > 0 && k < rest.len() {
        rest.select_nth_unstable_by_key(k - 1, |c| c.rank);
    }
    rest[..k].sort_unstable_by_key(|c| c.rank);
    k
}

/// Moves every entry `pred` holds for to the front, keeping no order; returns how many.
fn partition(v: &mut [Candidate], pred: impl Fn(&Candidate) -> bool) -> usize {
    let mut n = 0;
    for i in 0..v.len() {
        if pred(&v[i]) {
            v.swap(n, i);
            n += 1;
        }
    }
    n
}

/// What [`select`] wrote and held back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selected {
    /// Entries written.
    pub written: usize,
    /// Where the budget ended the walk: every entry from here on was held back, in order.
    /// `cands.len()` when nothing was.
    pub held_from: usize,
    /// Bits the written entries took.
    pub bits: u64,
    /// Not owned, held back by the budget.
    pub deferred: usize,
    /// Due, held back by the budget.
    pub deadline_misses: usize,
    /// Owned, written with the budget spent.
    pub owned_in_debt: usize,
}

/// The selection: orders `cands` ([`order`]) and walks them. `visit(c, None)` asks for an
/// entry's bits (`None` back: it cannot go this send, and is skipped as if it were not a
/// candidate); `visit(c, Some(bits))` writes it. Owned entities are always written; the first
/// other entity that does not fit in `budget_bits` ends the walk, so a lower priority never
/// overtakes a higher one. `k` is how many ranked entries to order up front; the rest are
/// ordered if the budget outlasts them.
pub fn select(
    cands: &mut [Candidate],
    boost: u64,
    k: usize,
    budget_bits: u64,
    mut visit: impl FnMut(&Candidate, Option<u64>) -> Option<u64>,
) -> Selected {
    let mut out = Selected {
        held_from: cands.len(),
        ..Selected::default()
    };
    let mut ordered = order(cands, boost, k);
    let mut chunk = k;
    let mut stopped = false;
    for i in 0..cands.len() {
        if i == ordered && !stopped {
            // The budget outlasted the top `k`: order the next `k`, twice as many each time.
            chunk = chunk.saturating_mul(2).max(1);
            ordered = i + order_top(&mut cands[i..], chunk);
        }
        let c = cands[i];
        if stopped {
            // Owned entries sort first, so none is held back here.
            out.deferred += 1;
            if c.tier() == Tier::Due {
                out.deadline_misses += 1;
            }
            continue;
        }
        let Some(bits) = visit(&c, None) else {
            continue;
        };
        let over = out.bits + bits > budget_bits;
        if c.owned {
            if over {
                out.owned_in_debt += 1;
            }
        } else if over {
            stopped = true;
            out.held_from = i;
            out.deferred += 1;
            if c.tier() == Tier::Due {
                out.deadline_misses += 1;
            }
            continue;
        }
        out.bits += bits;
        out.written += 1;
        visit(&c, Some(bits));
    }
    out
}

/// The `k` best ranked priorities a send has judged, smallest on top: the cut a held entry
/// must beat to be judged.
#[derive(Debug, Default)]
pub(crate) struct Best {
    heap: BinaryHeap<Reverse<u64>>,
    k: usize,
    boost: u64,
}

impl Best {
    pub fn reset(&mut self, k: usize, boost: u64) {
        self.heap.clear();
        self.k = k;
        self.boost = boost;
    }

    /// Counts `c` if it is ranked (owned and due entries go first whatever their priority).
    pub fn see(&mut self, c: &Candidate) {
        if c.tier() == Tier::Ranked {
            self.heap.push(Reverse(c.priority(self.boost)));
            if self.heap.len() > self.k {
                self.heap.pop();
            }
        }
    }

    /// The `k`-th best priority, once `k` are known.
    pub fn cut(&self) -> Option<u64> {
        (self.heap.len() >= self.k)
            .then(|| self.heap.peek().map(|r| r.0))
            .flatten()
    }
}

/// Judges the head of `held`, a backlog sorted by `(base tick, NetEntity)` (oldest first, a
/// total order), into `cands`, and returns how many entries it took. Every due entry (age at
/// least `min_due`) is judged; after them the scan stops at the first entry whose best
/// possible priority, `bound × age`, cannot beat the `k`-th best in `best`. One that can only
/// tie it waits, so among held entries ties go oldest first (the REPL-07 review's R3, as
/// amended). `judge` returns the entry's candidate, or `None` when it needs no send now; an
/// entry's age is read from its place, so a caller requeues an entity whose `covered` moved.
pub(crate) fn scan_held(
    held: &[(u64, NetEntity)],
    tick: u64,
    min_due: u64,
    bound: u64,
    best: &mut Best,
    cands: &mut Vec<Candidate>,
    mut judge: impl FnMut(NetEntity) -> Option<Candidate>,
) -> usize {
    let mut scanned = 0;
    while let Some(&(base, net)) = held.get(scanned) {
        let age = tick.saturating_sub(base).min(MAX_AGE);
        if age < min_due
            && best
                .cut()
                .is_some_and(|cut| bound.saturating_mul(age) <= cut)
        {
            break;
        }
        scanned += 1;
        if let Some(c) = judge(net) {
            best.see(&c);
            cands.push(c);
        }
    }
    scanned
}

/// Sorts `held` by base tick, keeping the order of equal ones: a counting sort when the bases
/// span a short range, as they do (ages up to a class's deadline).
pub(crate) fn sort_by_base(
    held: &mut Vec<(u64, NetEntity)>,
    buf: &mut Vec<(u64, NetEntity)>,
    counts: &mut Vec<u32>,
) {
    let (Some(lo), Some(hi)) = (
        held.iter().map(|h| h.0).min(),
        held.iter().map(|h| h.0).max(),
    ) else {
        return;
    };
    let span = hi - lo + 1;
    if span > 4 * held.len() as u64 + 64 {
        held.sort_by_key(|h| h.0);
        return;
    }
    counts.clear();
    counts.resize(span as usize + 1, 0);
    for h in held.iter() {
        counts[(h.0 - lo) as usize + 1] += 1;
    }
    for i in 1..counts.len() {
        counts[i] += counts[i - 1];
    }
    buf.clear();
    buf.extend_from_slice(held);
    for &h in held.iter() {
        let at = &mut counts[(h.0 - lo) as usize];
        buf[*at as usize] = h;
        *at += 1;
    }
    std::mem::swap(held, buf);
}

/// Merges `arrivals` into `backlog[from..]`, both sorted by base tick, dropping
/// `backlog[..from]`; the backlog's go first on ties. Runs are copied whole, found by binary
/// search, since held entries arrive in long runs (REPL-07).
pub(crate) fn merge_backlog(
    backlog: &mut Vec<(u64, NetEntity)>,
    from: usize,
    arrivals: &[(u64, NetEntity)],
    merged: &mut Vec<(u64, NetEntity)>,
) {
    let (mut old, mut new) = (&backlog[from..], arrivals);
    merged.clear();
    while let (Some(&(o, _)), Some(&(n, _))) = (old.first(), new.first()) {
        if o <= n {
            let run = old.partition_point(|e| e.0 <= n);
            merged.extend_from_slice(&old[..run]);
            old = &old[run..];
        } else {
            let run = new.partition_point(|e| e.0 < o);
            merged.extend_from_slice(&new[..run]);
            new = &new[run..];
        }
    }
    merged.extend_from_slice(old);
    merged.extend_from_slice(new);
    std::mem::swap(backlog, merged);
}

/// A client's byte budget: a bucket refilled at the average rate, holding at most one send's
/// worth of the peak rate, which may go into debt down to one second of the peak. Held in bits
/// times the tick rate, so every refill is exact.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Budget {
    scaled: i64,
    last: Option<u64>,
    /// The last refill, scaled as `scaled` is: one send's budget (REPL-31).
    refill: i64,
}

impl Budget {
    /// Refills for the ticks since the last send at `rate` bytes a second, capped at `peak`
    /// bytes a second over those ticks. A first send starts full.
    pub fn refill(&mut self, tick: u64, tick_rate: u16, rate: u32, peak: u32) {
        let hz = i64::from(tick_rate.max(1));
        let dt = self.last.map_or(1, |l| tick.saturating_sub(l).max(1)) as i64;
        let dt = dt.min(hz);
        let cap = i64::from(peak) * 8 * dt;
        let refill = i64::from(rate) * 8 * dt;
        let floor = -(i64::from(peak) * 8 * hz);
        let held = if self.last.is_some() { self.scaled } else { 0 };
        self.scaled = (held + refill).min(cap).max(floor);
        self.last = Some(tick);
        self.refill = refill;
    }

    /// One send's budget in bits: what the last refill added, at the average rate for the
    /// ticks since the send before (REPL-31's mass-enter share is half of it).
    pub fn send_bits(&self, tick_rate: u16) -> u64 {
        (self.refill.max(0) / i64::from(tick_rate.max(1))) as u64
    }

    /// The bits the budget holds now, below 0 in debt.
    pub fn level_bits(&self, tick_rate: u16) -> i64 {
        self.scaled / i64::from(tick_rate.max(1))
    }

    /// The bits available to spend now, 0 in debt.
    pub fn available_bits(&self, tick_rate: u16) -> u64 {
        (self.scaled.max(0) / i64::from(tick_rate.max(1))) as u64
    }

    /// Spends `bits`, into debt when needed.
    pub fn charge(&mut self, bits: u64, tick_rate: u16, peak: u32) {
        let hz = i64::from(tick_rate.max(1));
        let spend = i64::try_from(bits)
            .unwrap_or(i64::MAX / 2)
            .saturating_mul(hz);
        let floor = -(i64::from(peak) * 8 * hz);
        self.scaled = self.scaled.saturating_sub(spend).max(floor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(i: u32) -> NetEntity {
        NetEntity::new(i, 0).unwrap()
    }

    fn cand(i: u32, age: u64, weight: u8) -> Candidate {
        Candidate {
            net: net(i),
            age,
            weight,
            owned: false,
            changed_now: false,
            due_after: 60,
            rank: 0,
            slot: 0,
        }
    }

    #[test]
    fn the_weight_table_is_ascending_and_never_zero() {
        assert!(WEIGHTS.windows(2).all(|w| w[0] < w[1]));
        assert!(WEIGHTS[0] > 0);
        assert_eq!(WEIGHTS[usize::from(UNIT)], 1 << 20);
        assert_eq!(quantise(1.0), UNIT);
        assert_eq!(quantise(2.0), UNIT + 8);
        assert_eq!(quantise(0.5), UNIT - 8);
        assert_eq!(quantise(0.0), 0);
        assert_eq!(quantise(f64::NAN), 0);
        assert_eq!(quantise(1e30), 255);
        assert_eq!(combine(quantise(2.0), quantise(0.25)), quantise(0.5));
        // The smallest weight × the largest age × the largest boost stays in `u64`.
        let top = Candidate {
            changed_now: true,
            ..cand(1, u64::MAX, 255)
        };
        assert!(WEIGHTS[255].checked_mul(MAX_AGE).is_some());
        assert!(top.priority(64 * BOOST_DEN) > top.priority(BOOST_DEN));
    }

    #[test]
    fn order_is_owned_then_due_then_priority_with_ties_by_index() {
        let mut c = vec![
            cand(5, 10, UNIT),
            cand(3, 10, UNIT),
            cand(9, 70, 0),
            cand(1, 80, 0),
            Candidate {
                owned: true,
                ..cand(7, 0, 0)
            },
            cand(2, 20, UNIT),
            Candidate {
                changed_now: true,
                ..cand(4, 10, UNIT)
            },
        ];
        let n = order(&mut c, 24, usize::MAX);
        assert_eq!(n, c.len());
        let got: Vec<u32> = c.iter().map(|c| c.net.index()).collect();
        // Owned 7; due 1 (age 80) then 9 (70); then 2 (20), 4 (10, boosted to 15), 3 and 5.
        assert_eq!(got, vec![7, 1, 9, 2, 4, 3, 5]);
    }

    #[test]
    fn select_stops_at_the_first_miss_and_always_writes_owned() {
        let mut c = vec![
            cand(1, 30, UNIT),
            cand(2, 20, UNIT),
            cand(3, 10, UNIT),
            Candidate {
                owned: true,
                ..cand(4, 0, 0)
            },
        ];
        let mut wrote = Vec::new();
        let s = select(&mut c, 16, 1, 50, |c, take| {
            if take.is_some() {
                wrote.push(c.net.index());
            }
            Some(if c.net.index() == 2 { 100 } else { 10 })
        });
        // Owned 4 (10), then 1 (10); 2 (100) does not fit and ends the walk, so 3 waits too.
        assert_eq!(wrote, vec![4, 1]);
        assert_eq!(s.written, 2);
        assert_eq!(s.deferred, 2);
        assert_eq!(s.bits, 20);
        // With nothing left, owned entries still go, in debt.
        let mut c = vec![Candidate {
            owned: true,
            ..cand(4, 0, 0)
        }];
        let s = select(&mut c, 16, 1, 0, |_, _| Some(10));
        assert_eq!((s.written, s.owned_in_debt), (1, 1));
    }

    #[test]
    fn the_budget_refills_caps_and_holds_debt() {
        let mut b = Budget::default();
        // 64 KB/s at 60 Hz, peak 128 KB/s: a first send starts with one tick's refill.
        b.refill(1, 60, 64_000, 128_000);
        assert_eq!(b.available_bits(60), 64_000 * 8 / 60);
        // Unspent, it caps at one tick of the peak.
        for t in 2..100 {
            b.refill(t, 60, 64_000, 128_000);
        }
        assert_eq!(b.available_bits(60), 128_000 * 8 / 60);
        // Debt floors at a second of the peak.
        b.charge(u64::MAX, 60, 128_000);
        assert_eq!(b.available_bits(60), 0);
        b.refill(100, 60, 64_000, 128_000);
        assert_eq!(b.available_bits(60), 0);
        // Two seconds of the average pays it back.
        for t in 101..=220 {
            b.refill(t, 60, 64_000, 128_000);
        }
        assert!(b.available_bits(60) > 0);
    }
    /// A small deterministic generator for the property test.
    struct Mix(u64);

    impl Mix {
        fn next(&mut self) -> u64 {
            // splitmix64
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// One schedule: up to 16 entities with random weights, sizes, deadlines and change rates,
    /// over 40 ticks, through the send's own backlog and selection ([`sort_by_base`],
    /// [`merge_backlog`], [`scan_held`], [`select`]) with a [`Budget`] that covers the sum of
    /// the minimum rates plus one largest entity a tick, and a random boost and `k`. Returns the
    /// first entity, tick and ticks of staleness past its deadline. Staleness counts from the
    /// first change the client lacks: an entity unchanged since its last send lacks nothing.
    fn schedule(seed: u64, deferred: &mut usize) -> Option<(u32, u64, u64)> {
        let mut r = Mix(seed);
        let n = 1 + r.below(16) as usize;
        let hz: u16 = 60;
        // (weight, bits, due after, change one tick in `rate`)
        let ents: Vec<(u8, u64, u64, u64)> = (0..n)
            .map(|_| {
                (
                    r.below(256) as u8,
                    8 + r.below(600),
                    1 + r.below(12),
                    1 + r.below(4),
                )
            })
            .collect();
        // Bits a tick that cover every entity at its minimum rate, plus one largest entity of
        // slack, since a send stops at the first entry that does not fit.
        let need: u64 = ents.iter().map(|e| e.1.div_ceil(e.2)).sum();
        let largest = ents.iter().map(|e| e.1).max().unwrap_or(0);
        let per_tick = need + largest + r.below(need + 1) / 4;
        let rate = u32::try_from((per_tick * u64::from(hz)).div_ceil(8)).unwrap();
        let boost = BOOST_DEN + r.below(3 * BOOST_DEN + 1);
        let min_due = ents.iter().map(|e| e.2).min().unwrap_or(1);
        let bound = WEIGHTS[usize::from(ents.iter().map(|e| e.0).max().unwrap_or(0))];
        let mut budget = Budget::default();
        // `covered` is the tick of the last write (0: never); `changed` the newest change;
        // `stale_from` the first change the client lacks; `held` whether the backlog holds it.
        let mut covered = vec![0u64; n];
        let mut changed = vec![0u64; n];
        let mut stale_from = vec![1u64; n];
        let mut held = vec![false; n];
        let mut backlog: Vec<(u64, NetEntity)> = Vec::new();
        let (mut arrivals, mut buf, mut counts) = (Vec::new(), Vec::new(), Vec::new());
        let mut best = Best::default();
        let mut cands = Vec::new();
        for tick in 1..=40u64 {
            arrivals.clear();
            for (i, e) in ents.iter().enumerate() {
                if tick == 1 || r.below(e.3) == 0 {
                    if changed[i] <= covered[i] && covered[i] != 0 {
                        stale_from[i] = tick;
                    }
                    changed[i] = tick;
                    if !held[i] {
                        held[i] = true;
                        arrivals.push((covered[i], net(i as u32)));
                    }
                }
            }
            sort_by_base(&mut arrivals, &mut buf, &mut counts);
            merge_backlog(&mut backlog, 0, &arrivals, &mut buf);
            budget.refill(tick, hz, rate, rate);
            let k = 1 + r.below(n as u64) as usize;
            best.reset(k, boost);
            cands.clear();
            let scanned = scan_held(
                &backlog,
                tick,
                min_due,
                bound,
                &mut best,
                &mut cands,
                |id| {
                    let i = id.index() as usize;
                    if !std::mem::take(&mut held[i]) || changed[i] <= covered[i] {
                        return None;
                    }
                    let e = ents[i];
                    Some(Candidate {
                        net: id,
                        age: tick - covered[i],
                        weight: e.0,
                        owned: false,
                        changed_now: changed[i] == tick,
                        due_after: e.2,
                        rank: 0,
                        slot: i as u32,
                    })
                },
            );
            let picked = select(
                &mut cands,
                boost,
                k,
                budget.available_bits(hz),
                |c, take| {
                    if take.is_some() {
                        covered[c.slot as usize] = tick;
                    }
                    Some(ents[c.slot as usize].1)
                },
            );
            budget.charge(picked.bits, hz, rate);
            *deferred += picked.deferred;
            arrivals.clear();
            for c in &cands[picked.held_from..] {
                held[c.slot as usize] = true;
                arrivals.push((tick - c.age, c.net));
            }
            sort_by_base(&mut arrivals, &mut buf, &mut counts);
            merge_backlog(&mut backlog, scanned, &arrivals, &mut buf);
            // No entity that still needs a send has lacked a change for more than its
            // deadline and one tick: a change can land just after a send.
            for (i, e) in ents.iter().enumerate() {
                let stale = tick + 1 - stale_from[i];
                if changed[i] > covered[i] && stale > e.2 + 1 {
                    return Some((i as u32, tick, stale - e.2));
                }
            }
        }
        None
    }

    /// The REPL-07 review's R2: no entity waits past its deadline (and one tick) while the
    /// budget covers the sum of the minimum rates, over 100,000 seeded schedules on the send's
    /// own backlog scan and selection. A failure prints its seed.
    #[test]
    fn no_entity_starves_over_100k_schedules() {
        let mut deferred = 0;
        for seed in 0..100_000u64 {
            if let Some((entity, tick, late)) = schedule(seed, &mut deferred) {
                panic!(
                    "seed {seed}: entity {entity} at tick {tick} is {late} ticks past its deadline"
                );
            }
        }
        // The budget held entities back: the schedules exercise the backlog.
        assert!(deferred > 100_000, "{deferred} deferred");
        eprintln!("{deferred} deferrals over 100,000 schedules");
    }
}
