//! The GPU probe: plain adapter facts in, a recommended preset out.
//!
//! The facts are plain data, so [`recommend`] is a pure function a test can drive.
//! [`crate::adapter_facts`] fills them from an RHI device: its adapter info, and the time of
//! the RHI's canned timed pass scaled to a 1080p frame ([`AdapterFacts::pass_us`]).

use euc_reflect::settings::Tier;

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
    /// The canned timed pass at 1920×1080, in microseconds, when it ran. Software adapters
    /// and machines with no device skip it.
    pub pass_us: Option<u32>,
}

/// PCI vendor ids.
pub const VENDOR_APPLE: u32 = 0x106b;

/// The most the timed pass allows: the canned pass's 1080p frame within 3 ms allows Ultra,
/// within 8 ms High, within 20 ms Medium, and anything slower Low.
///
/// Calibrated on the reference GPU (SET-02, 2026-10-23): an NVIDIA GeForce RTX 4070 Laptop
/// GPU on driver 566.24 (Vulkan) runs it in 5.15 to 5.22 ms over five runs, so the reference
/// sits in High with half again of headroom for a hot or throttled run. Ultra asks for about
/// 1.7 times the reference's speed (a desktop card a class or two above), and Medium reaches
/// to four times slower; an integrated Intel Iris Xe takes 13.7 ms, in Medium. lavapipe on four
/// cores takes about 270 ms.
pub fn timed_tier(pass_us: u32) -> Tier {
    match pass_us {
        0..=3_000 => Tier::Ultra,
        3_001..=8_000 => Tier::High,
        8_001..=20_000 => Tier::Medium,
        _ => Tier::Low,
    }
}

/// The preset to recommend for an adapter.
///
/// Software adapters get Low. Integrated parts get Low, or Medium with 4 GB or more of shared
/// memory and bindless (Apple silicon among them). Discrete parts go by memory: under 4 GB
/// Low, under 8 GB Medium, under 12 GB High, and Ultra at 12 GB with ray tracing. The timed
/// pass, when it ran, can only lower that ([`timed_tier`]): a big card that is slow (a laptop
/// part, a hot one) gets less, and memory still caps a fast one.
///
/// A hardware adapter with `vram_mb` 0 has unknown memory (the RHI on `wgpu` reports none).
/// Then the timed pass decides, up to High for a discrete part and Medium for any other, since
/// Ultra needs 12 GB known. With no pass either, a discrete part gets Medium and any other Low.
/// A handheld is capped at Medium.
pub fn recommend(facts: &AdapterFacts) -> Tier {
    let discrete = facts.kind == AdapterKind::Discrete;
    let tier = match (memory_tier(facts), facts.pass_us) {
        (Some(by_memory), Some(us)) => by_memory.min(timed_tier(us)),
        (Some(by_memory), None) => by_memory,
        (None, Some(us)) if discrete => timed_tier(us).min(Tier::High),
        (None, Some(us)) => timed_tier(us).min(Tier::Medium),
        (None, None) if discrete => Tier::Medium,
        (None, None) => Tier::Low,
    };
    if facts.handheld && tier > Tier::Medium {
        Tier::Medium
    } else {
        tier
    }
}

/// The preset memory, kind and caps allow, or `None` for a hardware adapter whose memory is
/// unknown.
fn memory_tier(facts: &AdapterFacts) -> Option<Tier> {
    if facts.kind == AdapterKind::Software {
        return Some(Tier::Low);
    }
    if facts.vram_mb == 0 {
        return None;
    }
    let gb = facts.vram_mb as f64 / 1024.0;
    Some(match facts.kind {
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
    })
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
            pass_us: None,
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

    #[test]
    fn the_timed_pass_only_lowers_the_recommendation() {
        let timed = |kind, vram_mb, us| AdapterFacts {
            pass_us: Some(us),
            ..facts(kind, vram_mb, true)
        };
        assert_eq!(timed_tier(900), Tier::Ultra);
        assert_eq!(timed_tier(4_000), Tier::High);
        // The reference GPU's median (SET-02).
        assert_eq!(timed_tier(5_196), Tier::High);
        assert_eq!(timed_tier(8_001), Tier::Medium);
        // An integrated Intel Iris Xe's median (SET-02).
        assert_eq!(timed_tier(13_731), Tier::Medium);
        assert_eq!(timed_tier(20_001), Tier::Low);
        assert_eq!(timed_tier(12_000), Tier::Medium);
        assert_eq!(timed_tier(224_000), Tier::Low);
        // A fast big card keeps Ultra; a slow one is lowered by its time.
        assert_eq!(
            recommend(&timed(AdapterKind::Discrete, 16384, 1_200)),
            Tier::Ultra
        );
        assert_eq!(
            recommend(&timed(AdapterKind::Discrete, 16384, 4_500)),
            Tier::High
        );
        assert_eq!(
            recommend(&timed(AdapterKind::Discrete, 16384, 30_000)),
            Tier::Low
        );
        // Memory still caps a fast card.
        assert_eq!(
            recommend(&timed(AdapterKind::Discrete, 6144, 500)),
            Tier::Medium
        );
        // A slow integrated part drops to Low.
        assert_eq!(
            recommend(&timed(AdapterKind::Integrated, 8192, 25_000)),
            Tier::Low
        );
        assert_eq!(
            recommend(&timed(AdapterKind::Integrated, 8192, 4_000)),
            Tier::Medium
        );
    }

    #[test]
    fn with_memory_unknown_the_timed_pass_decides() {
        let timed = |kind, us| AdapterFacts {
            pass_us: Some(us),
            ..facts(kind, 0, true)
        };
        // A fast discrete card gets High, not Ultra, without its memory known.
        assert_eq!(recommend(&timed(AdapterKind::Discrete, 900)), Tier::High);
        assert_eq!(
            recommend(&timed(AdapterKind::Discrete, 12_000)),
            Tier::Medium
        );
        assert_eq!(recommend(&timed(AdapterKind::Discrete, 40_000)), Tier::Low);
        assert_eq!(
            recommend(&timed(AdapterKind::Integrated, 900)),
            Tier::Medium
        );
        assert_eq!(recommend(&timed(AdapterKind::Unknown, 30_000)), Tier::Low);
        // No memory and no pass: the middle for a discrete card.
        assert_eq!(
            recommend(&facts(AdapterKind::Discrete, 0, true)),
            Tier::Medium
        );
        assert_eq!(
            recommend(&facts(AdapterKind::Integrated, 0, true)),
            Tier::Low
        );
        // A software adapter is Low whatever it reports.
        assert_eq!(recommend(&timed(AdapterKind::Software, 900)), Tier::Low);
    }
}
