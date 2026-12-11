//! A client's link in a networked session: the numbers `netsim_open` and `netsim_link_set` take,
//! the conditioner they build and the seed of each client's stream. A native client and a
//! browser client (VER-34) build their conditioner here, so both sides of a mixed session run
//! one link model.

use euc_transport::{JitterModel, LinkModel, LossModel, NetConditioner};
use serde_json::{json, Value};

/// One client's link: numbers only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    /// Latency each way; the round trip is about twice this.
    pub latency_ms: f32,
    pub jitter_ms: f32,
    pub loss_pct: f32,
    pub reorder_pct: f32,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            latency_ms: 30.0,
            jitter_ms: 2.0,
            loss_pct: 0.0,
            reorder_pct: 0.0,
        }
    }
}

/// Why a link object was refused: the JSON pointer of the field, and what it must be.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkError {
    pub pointer: String,
    pub message: String,
}

impl Link {
    /// Reads and bounds a link object at `pointer`; `None` is the default link. Nothing is built
    /// from a refused link.
    pub fn parse(value: Option<&Value>, pointer: &str) -> Result<Self, LinkError> {
        let Some(value) = value else {
            return Ok(Self::default());
        };
        let default = Self::default();
        let number = |key: &str, default: f32, max: f64| -> Result<f32, LinkError> {
            match value.get(key) {
                None => Ok(default),
                Some(v) => match v.as_f64() {
                    Some(n) if n.is_finite() && (0.0..=max).contains(&n) => Ok(n as f32),
                    _ => Err(LinkError {
                        pointer: format!("{pointer}/{key}"),
                        message: format!("must be a number from 0 to {max}"),
                    }),
                },
            }
        };
        let link = Self {
            latency_ms: number("latency_ms", default.latency_ms, 1000.0)?,
            jitter_ms: number("jitter_ms", default.jitter_ms, 1000.0)?,
            loss_pct: number("loss_pct", default.loss_pct, 50.0)?,
            reorder_pct: number("reorder_pct", default.reorder_pct, 50.0)?,
        };
        // A default jitter above a small latency is lowered; a stated one is refused.
        if link.jitter_ms > link.latency_ms {
            if value.get("jitter_ms").is_some() {
                return Err(LinkError {
                    pointer: format!("{pointer}/jitter_ms"),
                    message: "must not be above latency_ms".into(),
                });
            }
            return Ok(Self {
                jitter_ms: link.latency_ms,
                ..link
            });
        }
        Ok(link)
    }

    /// The link's conditioner, on the stream `seed` (see [`link_seed`]).
    pub fn conditioner(&self, seed: u64) -> NetConditioner {
        NetConditioner::symmetric(
            LinkModel {
                latency_ms: self.latency_ms,
                jitter: if self.jitter_ms > 0.0 {
                    JitterModel::Normal {
                        sigma_ms: self.jitter_ms,
                    }
                } else {
                    JitterModel::None
                },
                loss: if self.loss_pct > 0.0 {
                    LossModel::Random {
                        p: self.loss_pct / 100.0,
                    }
                } else {
                    LossModel::None
                },
                reorder_p: self.reorder_pct / 100.0,
                ..LinkModel::default()
            },
            seed,
        )
    }

    pub fn json(&self) -> Value {
        json!({
            "latency_ms": self.latency_ms,
            "jitter_ms": self.jitter_ms,
            "loss_pct": self.loss_pct,
            "reorder_pct": self.reorder_pct,
        })
    }
}

/// Client `i`'s conditioner seed: the session's seed and the client, mixed (SplitMix64's
/// finaliser), so no two links share a stream.
pub fn link_seed(seed: u64, client: usize) -> u64 {
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15u64.wrapping_mul(client as u64 + 1));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
