//! The GPU probe: plain adapter facts in, a recommended preset out.
//!
//! The facts are plain data so this crate needs no edge to the RHI. The game fills them from
//! the RHI's adapter info at boot; that is a one-line conversion where the RHI is created:
//!
//! ```text
//! let facts = AdapterFacts { name: info.name, vendor: info.vendor, kind: .., vram_mb: .., caps: .. };
//! ```
//!
//! The RHI adapter info is being built by the render engineer in the same phase. The timed
//! GPU pass from the spec needs a device and is not part of this probe yet.

use mer_reflect::settings::Tier;

/// The kind of adapter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdapterKind {
    Discrete,
    Integrated,
    /// A software rasteriser (llvmpipe, WARP).
    Software,
    #[default]
    Unknown,
}

/// Capabilities that change the recommendation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdapterCaps {
    pub ray_tracing: bool,
    pub mesh_shaders: bool,
    pub bindless: bool,
}

/// What the probe knows about the GPU.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdapterFacts {
    pub name: String,
    /// PCI vendor id (0x10de NVIDIA, 0x1002 AMD, 0x8086 Intel, 0x106b Apple).
    pub vendor: u32,
    pub kind: AdapterKind,
    /// Dedicated video memory, or the shared budget for integrated parts.
    pub vram_mb: u64,
    pub caps: AdapterCaps,
    /// A handheld PC. It only lowers Recommended.
    pub handheld: bool,
}

/// PCI vendor ids.
pub const VENDOR_APPLE: u32 = 0x106b;

/// The preset to recommend for an adapter.
///
/// Software adapters get Low. Integrated parts get Low, or Medium with 4 GB or more of shared
/// memory and bindless (Apple silicon among them). Discrete parts go by memory: under 4 GB
/// Low, under 8 GB Medium, under 12 GB High, and Ultra at 12 GB with ray tracing. A handheld
/// is capped at Medium.
pub fn recommend(facts: &AdapterFacts) -> Tier {
    let gb = facts.vram_mb as f64 / 1024.0;
    let tier = match facts.kind {
        AdapterKind::Software => Tier::Low,
        AdapterKind::Integrated | AdapterKind::Unknown => {
            if gb >= 4.0 && (facts.caps.bindless || facts.vendor == VENDOR_APPLE) {
                Tier::Medium
            } else {
                Tier::Low
            }
        }
        AdapterKind::Discrete => {
            if gb < 4.0 {
                Tier::Low
            } else if gb < 8.0 {
                Tier::Medium
            } else if gb < 12.0 || !facts.caps.ray_tracing {
                Tier::High
            } else {
                Tier::Ultra
            }
        }
    };
    if facts.handheld && tier > Tier::Medium {
        Tier::Medium
    } else {
        tier
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(kind: AdapterKind, vram_mb: u64, rt: bool) -> AdapterFacts {
        AdapterFacts {
            name: "test".into(),
            vendor: 0x10de,
            kind,
            vram_mb,
            caps: AdapterCaps {
                ray_tracing: rt,
                mesh_shaders: rt,
                bindless: true,
            },
            handheld: false,
        }
    }

    #[test]
    fn recommendations_follow_memory_kind_and_caps() {
        assert_eq!(
            recommend(&facts(AdapterKind::Software, 0, false)),
            Tier::Low
        );
        assert_eq!(
            recommend(&facts(AdapterKind::Integrated, 2048, false)),
            Tier::Low
        );
        assert_eq!(
            recommend(&facts(AdapterKind::Integrated, 8192, false)),
            Tier::Medium
        );
        assert_eq!(
            recommend(&facts(AdapterKind::Discrete, 3072, true)),
            Tier::Low
        );
        assert_eq!(
            recommend(&facts(AdapterKind::Discrete, 6144, true)),
            Tier::Medium
        );
        assert_eq!(
            recommend(&facts(AdapterKind::Discrete, 16384, false)),
            Tier::High
        );
        assert_eq!(
            recommend(&facts(AdapterKind::Discrete, 16384, true)),
            Tier::Ultra
        );
        let mut deck = facts(AdapterKind::Discrete, 16384, true);
        deck.handheld = true;
        assert_eq!(recommend(&deck), Tier::Medium);
    }
}
