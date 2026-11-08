//! Hit claims on the input wire (NETC-06): what a client's own trace of a shot hit, sent with
//! the frame that fired it so the server has both in the same tick.
//!
//! A claim never applies damage: the server traces every shot itself in the shooter's rewound
//! view and only compares the claim with its own result, for a verdict (agreement statistics and
//! anti-cheat signals). The claim's origin is compared with the server's, never used.
//!
//! Wire layout (input message v3, after each frame's view lag): a presence bit, then for a frame
//! with claims a 2-bit count less one (1 to [`MAX_CLAIMS_PER_FRAME`]), and per claim: the weapon
//! slot (3 bits), the low 8 bits of the shot's sequence number, a presence bit and the target's
//! 32-bit `NetEntity`, the hit zone (3 bits), and the origin's offset from the shooter's position
//! in centimetres, 3 × 14-bit two's complement (±81.91 m).

use euc_math::{BitReader, BitWriter};
use euc_replication::NetEntity;

/// Claims one frame carries at most: a tick fires at most this many hitscan shots a client
/// claims (pellets beyond it are traced by the server and resolved without a claim).
pub const MAX_CLAIMS_PER_FRAME: usize = 4;
/// The origin offset's bound in centimetres, per axis.
pub const MAX_ORIGIN_CM: i16 = (1 << 13) - 1;
const ORIGIN_BITS: u32 = 14;

/// One shot's claim, as it travels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShotClaim {
    /// The weapon slot, 0 to 7.
    pub slot: u8,
    /// The low 8 bits of the shot's sequence number.
    pub shot: u8,
    /// What the client's trace hit, if it hit a replicated entity.
    pub target: Option<NetEntity>,
    /// The hit zone, 0 to 7 (gameplay's `HitZone` order).
    pub zone: u8,
    /// The shot's origin less the shooter's position, in centimetres, clamped to
    /// ±[`MAX_ORIGIN_CM`].
    pub origin_cm: [i16; 3],
}

impl ShotClaim {
    /// The origin offset `metres` in centimetres, rounded and clamped; non-finite is 0.
    pub fn origin_from_m(metres: [f32; 3]) -> [i16; 3] {
        metres.map(|m| {
            if m.is_finite() {
                (m * 100.0)
                    .round()
                    .clamp(-f32::from(MAX_ORIGIN_CM), f32::from(MAX_ORIGIN_CM))
                    as i16
            } else {
                0
            }
        })
    }

    /// The origin offset in metres.
    pub fn origin_m(&self) -> [f32; 3] {
        self.origin_cm.map(|c| f32::from(c) / 100.0)
    }
}

/// One frame's claims: up to [`MAX_CLAIMS_PER_FRAME`], kept inline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameClaims {
    claims: [ShotClaim; MAX_CLAIMS_PER_FRAME],
    len: u8,
}

impl FrameClaims {
    /// Adds a claim; false (and nothing kept) when the frame already holds the most.
    pub fn push(&mut self, claim: ShotClaim) -> bool {
        let len = usize::from(self.len);
        if len >= MAX_CLAIMS_PER_FRAME {
            return false;
        }
        self.claims[len] = ShotClaim {
            slot: claim.slot & 7,
            zone: claim.zone & 7,
            origin_cm: claim
                .origin_cm
                .map(|c| c.clamp(-MAX_ORIGIN_CM, MAX_ORIGIN_CM)),
            ..claim
        };
        self.len += 1;
        true
    }

    pub fn as_slice(&self) -> &[ShotClaim] {
        &self.claims[..usize::from(self.len)]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn write(&self, w: &mut BitWriter<'_>) -> Result<(), euc_math::BitError> {
        w.write_bool(!self.is_empty())?;
        if self.is_empty() {
            return Ok(());
        }
        w.write_bits(u64::from(self.len - 1), 2)?;
        for c in self.as_slice() {
            w.write_bits(u64::from(c.slot), 3)?;
            w.write_bits(u64::from(c.shot), 8)?;
            w.write_bool(c.target.is_some())?;
            if let Some(t) = c.target {
                w.write_bits(u64::from(t.to_bits()), 32)?;
            }
            w.write_bits(u64::from(c.zone), 3)?;
            for o in c.origin_cm {
                w.write_bits(u64::from(o as u16) & ((1 << ORIGIN_BITS) - 1), ORIGIN_BITS)?;
            }
        }
        Ok(())
    }

    /// Refuses an origin offset of −2^13 (outside the clamp).
    pub(crate) fn read(r: &mut BitReader<'_>) -> Result<Self, &'static str> {
        let bad = |_| "truncated";
        let mut out = FrameClaims::default();
        if !r.read_bool().map_err(bad)? {
            return Ok(out);
        }
        let n = r.read_bits(2).map_err(bad)? as usize + 1;
        for _ in 0..n {
            let slot = r.read_bits(3).map_err(bad)? as u8;
            let shot = r.read_bits(8).map_err(bad)? as u8;
            let target = if r.read_bool().map_err(bad)? {
                let bits = r.read_bits(32).map_err(bad)? as u32;
                Some(NetEntity::from_bits(bits))
            } else {
                None
            };
            let zone = r.read_bits(3).map_err(bad)? as u8;
            let mut origin_cm = [0i16; 3];
            for o in &mut origin_cm {
                let raw = r.read_bits(ORIGIN_BITS).map_err(bad)? as u16;
                // Sign-extend 14 bits.
                let v = ((raw << 2) as i16) >> 2;
                if v < -MAX_ORIGIN_CM {
                    return Err("a claim origin past the bound");
                }
                *o = v;
            }
            out.push(ShotClaim {
                slot,
                shot,
                target,
                zone,
                origin_cm,
            });
        }
        Ok(out)
    }
}

/// On a client: the claims of the tick being predicted for the first time, which gameplay
/// pushes (at most [`MAX_CLAIMS_PER_FRAME`]; more are counted and dropped) and the client plugin
/// moves into that tick's input frame after the tick.
#[derive(Clone, Debug, Default)]
pub struct ClaimOutbox {
    pub claims: FrameClaims,
    /// Claims dropped because a frame was full.
    pub dropped: u64,
}

impl euc_ecs::Resource for ClaimOutbox {}

impl ClaimOutbox {
    pub fn push(&mut self, claim: ShotClaim) {
        if !self.claims.push(claim) {
            self.dropped += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_round_trip_and_clamp() {
        let mut fc = FrameClaims::default();
        let target = NetEntity::new(12345, 7);
        assert!(fc.push(ShotClaim {
            slot: 2,
            shot: 250,
            target,
            zone: 1,
            origin_cm: ShotClaim::origin_from_m([0.3, 1.62, -90.0]),
        }));
        assert!(fc.push(ShotClaim::default()));
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        fc.write(&mut w).unwrap();
        FrameClaims::default().write(&mut w).unwrap();
        let used = w.finish();
        let mut r = BitReader::new(&buf[..used]);
        let back = FrameClaims::read(&mut r).unwrap();
        assert_eq!(back, fc);
        assert_eq!(back.as_slice()[0].origin_cm, [30, 162, -MAX_ORIGIN_CM]);
        assert!((back.as_slice()[0].origin_m()[1] - 1.62).abs() < 1e-6);
        assert!(FrameClaims::read(&mut r).unwrap().is_empty());
        // The fifth claim of a frame is refused.
        for _ in 0..2 {
            assert!(fc.push(ShotClaim::default()));
        }
        assert!(!fc.push(ShotClaim::default()));
        let mut out = ClaimOutbox::default();
        for _ in 0..5 {
            out.push(ShotClaim::default());
        }
        assert_eq!((out.claims.as_slice().len(), out.dropped), (4, 1));
    }
}
