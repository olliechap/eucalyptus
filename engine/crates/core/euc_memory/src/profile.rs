//! Budget profiles: a budget for every subsystem's tag on one hardware tier, applied at boot
//! with the platform limit and the pressure thresholds in one call (MEM-13). And the frame
//! owner, the one caller of [`MemorySystem::end_frame`] in a process.
//!
//! Memory depends on nothing, so it cannot read settings or files: the built-in profiles are
//! data here, and `euc_diagnostics::memory_config` reads a game's settings and profile files
//! into a [`MemoryConfig`].

use std::sync::atomic::{AtomicBool, Ordering};

use crate::{MemTag, MemoryBudget, MemorySystem, PressureConfig, PressureLevel};

/// Which profile loads at boot: `auto`, or one of [`BUILTIN_PROFILES`].
pub const BUDGET_PROFILE_SETTING: &str = "mem.budget_profile";
/// The platform limit in GB; 0 uses the profile's.
pub const PLATFORM_LIMIT_SETTING: &str = "mem.platform_limit_gb";
pub const PRESSURE_SOFT_SETTING: &str = "mem.pressure_soft_pct";
pub const PRESSURE_HARD_SETTING: &str = "mem.pressure_hard_pct";
pub const PRESSURE_CRITICAL_SETTING: &str = "mem.pressure_critical_pct";
/// Frames a refused tag reads as Hard ([`MemorySystem::set_refusal_hold_frames`]).
pub const REFUSAL_HOLD_SETTING: &str = "mem.pressure_refusal_hold_frames";

/// The engine's profiles, one per hardware tier (README §2.1) and one for a browser tab, in the
/// order of the `mem.budget_profile` setting's options.
pub const BUILTIN_PROFILES: [&str; 5] = ["pc_min", "pc_high", "console", "server", "web"];

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// Soft and hard MiB per tag, for the client tiers. `pc_high` and `console` take these; `pc_min`
/// takes the third column pair.
const CLIENT: [(MemTag, u64, u64, u64, u64); 21] = [
    // tag,                  high soft, high hard, min soft, min hard
    (MemTag::Untagged, 128, 256, 128, 256),
    (MemTag::Kernel, 256, 384, 128, 192),
    (MemTag::Ecs, 1536, 2048, 768, 1024),
    (MemTag::Reflect, 128, 256, 64, 128),
    (MemTag::Platform, 128, 256, 64, 128),
    (MemTag::Diagnostics, 128, 256, 64, 128),
    (MemTag::World, 1024, 1280, 512, 640),
    (MemTag::Streaming, 2048, 2560, 1024, 1280),
    (MemTag::Assets, 768, 1024, 384, 512),
    (MemTag::Renderer, 7168, 8192, 3584, 4096),
    (MemTag::RendererTextures, 4608, 5120, 2304, 2560),
    (MemTag::RendererGeometry, 1792, 2048, 896, 1024),
    (MemTag::GpuStaging, 512, 768, 256, 384),
    (MemTag::Physics, 768, 1024, 384, 512),
    (MemTag::Animation, 512, 768, 256, 384),
    (MemTag::Audio, 512, 640, 256, 320),
    (MemTag::Ai, 384, 512, 192, 256),
    (MemTag::Network, 256, 384, 128, 192),
    (MemTag::Gameplay, 512, 768, 256, 384),
    (MemTag::Script, 256, 384, 128, 192),
    (MemTag::Ui, 256, 384, 128, 192),
];

/// Soft and hard MiB per tag on a dedicated server: no renderer, sound or UI.
const SERVER: [(MemTag, u64, u64); 15] = [
    (MemTag::Untagged, 128, 256),
    (MemTag::Kernel, 256, 512),
    (MemTag::Ecs, 4096, 6144),
    (MemTag::Reflect, 128, 256),
    (MemTag::Platform, 128, 256),
    (MemTag::Diagnostics, 128, 256),
    (MemTag::World, 2048, 3072),
    (MemTag::Streaming, 1024, 1536),
    (MemTag::Assets, 1024, 1536),
    (MemTag::Physics, 2048, 3072),
    (MemTag::Animation, 512, 768),
    (MemTag::Ai, 1024, 1536),
    (MemTag::Network, 2048, 3072),
    (MemTag::Gameplay, 1024, 1536),
    (MemTag::Script, 512, 768),
];

/// Soft and hard MiB per tag in a browser tab (MEM-18): every client tag, inside a 2 GiB limit
/// less 256 MiB of headroom, which the hard budgets fill exactly.
const WEB: [(MemTag, u64, u64); 21] = [
    (MemTag::Untagged, 96, 128),
    (MemTag::Kernel, 24, 32),
    (MemTag::Ecs, 128, 160),
    (MemTag::Reflect, 24, 32),
    (MemTag::Platform, 24, 32),
    (MemTag::Diagnostics, 12, 16),
    (MemTag::World, 48, 64),
    (MemTag::Streaming, 128, 160),
    (MemTag::Assets, 72, 96),
    (MemTag::Renderer, 576, 640),
    (MemTag::RendererTextures, 384, 448),
    (MemTag::RendererGeometry, 128, 160),
    (MemTag::GpuStaging, 48, 64),
    (MemTag::Physics, 48, 64),
    (MemTag::Animation, 36, 48),
    (MemTag::Audio, 48, 64),
    (MemTag::Ai, 24, 32),
    (MemTag::Network, 24, 32),
    (MemTag::Gameplay, 48, 64),
    (MemTag::Script, 24, 32),
    (MemTag::Ui, 24, 32),
];

/// Why a profile or a config cannot be applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileError {
    /// The tag's soft budget is over its hard one.
    SoftOverHard(MemTag),
    /// The tag has two budgets.
    ListedTwice(MemTag),
    /// The tag's hard budget is over its parent's, which covers it.
    OverParent { tag: MemTag, parent: MemTag },
    /// The top-level hard budgets add up to more than the platform limit less the headroom, so
    /// the process could reach the limit before any tag is refused.
    OverLimit {
        hard_bytes: u64,
        available_bytes: u64,
    },
    /// The headroom is not below the platform limit.
    HeadroomOverLimit,
    /// The pressure thresholds are not each 1 to 100 and rising from soft to critical.
    BadThresholds,
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SoftOverHard(tag) => write!(f, "{}: soft budget over hard", tag.name()),
            Self::ListedTwice(tag) => write!(f, "{}: listed twice", tag.name()),
            Self::OverParent { tag, parent } => write!(
                f,
                "{}: hard budget over its parent {}'s",
                tag.name(),
                parent.name()
            ),
            Self::OverLimit {
                hard_bytes,
                available_bytes,
            } => write!(
                f,
                "top-level hard budgets total {hard_bytes} bytes, over the {available_bytes} the limit less headroom leaves"
            ),
            Self::HeadroomOverLimit => write!(f, "headroom is not below the platform limit"),
            Self::BadThresholds => write!(
                f,
                "pressure thresholds must be 1 to 100 and rise from soft to hard to critical"
            ),
        }
    }
}

impl std::error::Error for ProfileError {}

/// Every subsystem's budget on one hardware tier (memory spec, "Data formats and schemas").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BudgetProfile {
    pub name: String,
    /// Total bytes the process may reserve, which pressure is measured against; 0 for no limit.
    pub platform_limit_bytes: u64,
    /// What the top-level hard budgets leave below the limit.
    pub headroom_bytes: u64,
    /// At most one per tag, ascending by tag id. A tag with none has no budget.
    pub budgets: Vec<MemoryBudget>,
}

impl BudgetProfile {
    /// An empty profile: no limit and no budgets.
    pub fn empty(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            platform_limit_bytes: 0,
            headroom_bytes: 0,
            budgets: Vec::new(),
        }
    }

    /// One of [`BUILTIN_PROFILES`]. `pc_min` is a 16 GB machine; `pc_high` an enthusiast one of
    /// 32 GB or more; `console` the spec's 24 GB game budget with 2 GB of headroom; `server` a
    /// 32 GB VM, with no renderer, sound or UI budgets; `web` a browser tab, 2 GiB in all with
    /// 256 MiB of headroom, under wasm32's 4 GiB of linear memory. `Editor` and `Tools` have
    /// none anywhere.
    pub fn builtin(name: &str) -> Option<BudgetProfile> {
        let mib = |soft: u64, hard: u64, tag: MemTag| MemoryBudget {
            tag,
            soft_bytes: soft * MIB,
            hard_bytes: hard * MIB,
        };
        let (limit, headroom, budgets): (u64, u64, Vec<MemoryBudget>) = match name {
            "pc_min" => (
                12 * GIB,
                GIB,
                CLIENT
                    .iter()
                    .map(|&(tag, _, _, soft, hard)| mib(soft, hard, tag))
                    .collect(),
            ),
            "pc_high" | "console" => (
                24 * GIB,
                2 * GIB,
                CLIENT
                    .iter()
                    .map(|&(tag, soft, hard, _, _)| mib(soft, hard, tag))
                    .collect(),
            ),
            "server" => (
                28 * GIB,
                4 * GIB,
                SERVER
                    .iter()
                    .map(|&(tag, soft, hard)| mib(soft, hard, tag))
                    .collect(),
            ),
            "web" => (
                2 * GIB,
                256 * MIB,
                WEB.iter()
                    .map(|&(tag, soft, hard)| mib(soft, hard, tag))
                    .collect(),
            ),
            _ => return None,
        };
        let mut profile = Self {
            name: name.to_string(),
            platform_limit_bytes: limit,
            headroom_bytes: headroom,
            budgets: Vec::new(),
        };
        for budget in budgets {
            profile.set(budget);
        }
        Some(profile)
    }

    /// The tag's budget in this profile.
    pub fn budget(&self, tag: MemTag) -> Option<&MemoryBudget> {
        self.budgets.iter().find(|b| b.tag == tag)
    }

    /// Adds `budget`, or replaces the tag's, keeping the list ascending by tag id.
    pub fn set(&mut self, budget: MemoryBudget) {
        match self
            .budgets
            .binary_search_by_key(&budget.tag.id(), |b| b.tag.id())
        {
            Ok(at) => self.budgets[at] = budget,
            Err(at) => self.budgets.insert(at, budget),
        }
    }

    /// Takes the tag's budget out, so it has none.
    pub fn remove(&mut self, tag: MemTag) {
        self.budgets.retain(|b| b.tag != tag);
    }

    /// Checks the rules every profile keeps: soft at most hard, one budget a tag, a child's
    /// hard budget at most its nearest budgeted ancestor's, and, with a limit, the headroom
    /// below it and the top-level hard budgets (tags with no budgeted ancestor) within the limit
    /// less the headroom, so `Critical` pressure comes before the limit.
    pub fn validate(&self) -> Result<(), ProfileError> {
        let mut listed = [false; 256];
        for budget in &self.budgets {
            if std::mem::replace(&mut listed[usize::from(budget.tag.id())], true) {
                return Err(ProfileError::ListedTwice(budget.tag));
            }
            if budget.soft_bytes > budget.hard_bytes {
                return Err(ProfileError::SoftOverHard(budget.tag));
            }
        }
        let mut top_level = 0u64;
        for budget in &self.budgets {
            match self.budgeted_ancestor(budget.tag) {
                Some(parent) if budget.hard_bytes > parent.hard_bytes => {
                    return Err(ProfileError::OverParent {
                        tag: budget.tag,
                        parent: parent.tag,
                    });
                }
                Some(_) => {}
                None => top_level = top_level.saturating_add(budget.hard_bytes),
            }
        }
        if self.platform_limit_bytes > 0 {
            if self.headroom_bytes >= self.platform_limit_bytes {
                return Err(ProfileError::HeadroomOverLimit);
            }
            let available = self.platform_limit_bytes - self.headroom_bytes;
            if top_level > available {
                return Err(ProfileError::OverLimit {
                    hard_bytes: top_level,
                    available_bytes: available,
                });
            }
        }
        Ok(())
    }

    fn budgeted_ancestor(&self, tag: MemTag) -> Option<&MemoryBudget> {
        std::iter::successors(tag.parent(), |t| t.parent())
            .take(256)
            .find_map(|t| self.budget(t))
    }
}

/// The profile `auto` stands for where this build runs: [`auto_profile_for`], in a browser when
/// the build is wasm32.
pub fn auto_profile(server: bool, physical_bytes: Option<u64>) -> &'static str {
    auto_profile_for(cfg!(target_arch = "wasm32"), server, physical_bytes)
}

/// The profile `auto` stands for: `server` on a dedicated server, else `web` in a browser,
/// else `pc_high` on a machine with 24 GiB of physical memory or more, else `pc_min`, also
/// when the size is not known.
pub fn auto_profile_for(browser: bool, server: bool, physical_bytes: Option<u64>) -> &'static str {
    if server {
        "server"
    } else if browser {
        "web"
    } else if physical_bytes.is_some_and(|bytes| bytes >= 24 * GIB) {
        "pc_high"
    } else {
        "pc_min"
    }
}

/// The machine's physical memory, where the OS says.
pub fn physical_memory_bytes() -> Option<u64> {
    sys::physical_memory_bytes()
}

/// The wasm module's linear memory in bytes, which a browser build's whole heap lives in and
/// which only grows; `None` off wasm32.
pub fn linear_memory_bytes() -> Option<u64> {
    #[cfg(target_arch = "wasm32")]
    {
        const WASM_PAGE: u64 = 64 * 1024;
        Some(core::arch::wasm32::memory_size::<0>() as u64 * WASM_PAGE)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

#[cfg(all(unix, not(miri)))]
mod sys {
    pub fn physical_memory_bytes() -> Option<u64> {
        // SAFETY: `sysconf` reads a system value and takes no pointers.
        let (pages, page) = unsafe {
            (
                libc::sysconf(libc::_SC_PHYS_PAGES),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        let pages = u64::try_from(pages).ok().filter(|&p| p > 0)?;
        let page = u64::try_from(page).ok().filter(|&p| p > 0)?;
        pages.checked_mul(page)
    }
}

#[cfg(all(windows, not(miri)))]
mod sys {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    pub fn physical_memory_bytes() -> Option<u64> {
        // SAFETY: `status` is a zeroed MEMORYSTATUSEX with its length set, as the call requires,
        // and lives across it.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        (ok != 0 && status.ullTotalPhys > 0).then_some(status.ullTotalPhys)
    }
}

#[cfg(any(miri, not(any(unix, windows))))]
mod sys {
    pub fn physical_memory_bytes() -> Option<u64> {
        None
    }
}

/// What [`MemorySystem::configure`] applies at boot: a profile, the platform limit and the
/// pressure thresholds, as the `mem.*` settings give them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryConfig {
    pub profile: BudgetProfile,
    /// The limit pressure is measured against; 0 takes the profile's.
    pub platform_limit_bytes: u64,
    pub soft_pct: u8,
    pub hard_pct: u8,
    pub critical_pct: u8,
    /// Frames a refused tag reads as Hard when it does nothing else; at least 1.
    pub refusal_hold_frames: u32,
}

impl MemoryConfig {
    /// `profile` with its own limit and the settings' default thresholds and hold.
    pub fn new(profile: BudgetProfile) -> Self {
        let pressure = PressureConfig::default();
        Self {
            profile,
            platform_limit_bytes: 0,
            soft_pct: pressure.soft_pct,
            hard_pct: pressure.hard_pct,
            critical_pct: pressure.critical_pct,
            refusal_hold_frames: crate::REFUSAL_HOLD_FRAMES,
        }
    }

    /// The limit and thresholds as [`MemorySystem::configure_pressure`] takes them.
    pub fn pressure(&self) -> PressureConfig {
        PressureConfig {
            platform_limit_bytes: if self.platform_limit_bytes > 0 {
                self.platform_limit_bytes
            } else {
                self.profile.platform_limit_bytes
            },
            soft_pct: self.soft_pct,
            hard_pct: self.hard_pct,
            critical_pct: self.critical_pct,
        }
    }

    /// The profile's rules, and thresholds of 1 to 100 that rise from soft to critical.
    pub fn validate(&self) -> Result<(), ProfileError> {
        self.profile.validate()?;
        let (soft, hard, critical) = (self.soft_pct, self.hard_pct, self.critical_pct);
        if soft == 0 || soft > hard || hard > critical || critical > 100 {
            return Err(ProfileError::BadThresholds);
        }
        Ok(())
    }
}

impl MemorySystem {
    /// Applies `config` in one call: the profile's budgets, the platform limit, the thresholds
    /// and the refusal hold, under one lock, then settles. Live reservations are kept, as with
    /// [`init`](Self::init). Nothing changes when `config` does not validate.
    pub fn configure(config: &MemoryConfig) -> Result<(), ProfileError> {
        config.validate()?;
        let state = Self::state();
        Self::set_budgets(
            state,
            config.profile.budgets.clone(),
            Some(config.pressure()),
            Some(config.refusal_hold_frames),
        );
        Ok(())
    }

    /// The process's frame owner, if no one holds it: whoever does calls
    /// [`FrameOwner::end_frame`] once per process frame (a server, once per tick). Several
    /// kernels or clients can run in one process, as the studio's multi-client Play does; the
    /// one that holds the owner advances the frame, so it advances once however many run, and
    /// another can claim it once that one drops it.
    pub fn claim_frame() -> Option<FrameOwner> {
        FRAME_OWNED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
            .then_some(FrameOwner { _owned: () })
    }
}

static FRAME_OWNED: AtomicBool = AtomicBool::new(false);

/// The right to end the process's memory frame ([`MemorySystem::claim_frame`]); released on drop.
#[derive(Debug)]
pub struct FrameOwner {
    _owned: (),
}

impl FrameOwner {
    /// [`MemorySystem::end_frame`]: ages refusals and tells frame subscribers.
    pub fn end_frame(&self) -> PressureLevel {
        MemorySystem::end_frame()
    }
}

impl Drop for FrameOwner {
    fn drop(&mut self) {
        FRAME_OWNED.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::test_budgets;
    use crate::{MemoryError, PressureScope};

    // Natively and, in node, on wasm32 by `xtask wasm-test` (BUILD-33).
    #[cfg_attr(not(target_family = "wasm"), test)]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn every_builtin_profile_validates() {
        for name in BUILTIN_PROFILES {
            let profile = BudgetProfile::builtin(name).unwrap();
            assert_eq!(profile.name, name);
            profile.validate().unwrap();
            assert!(profile.budget(MemTag::Editor).is_none());
            assert!(profile.budget(MemTag::Tools).is_none());
            assert!(
                profile.budget(MemTag::Untagged).is_some(),
                "untagged is budgeted"
            );
            assert!(profile
                .budgets
                .windows(2)
                .all(|w| w[0].tag.id() < w[1].tag.id()));
            MemoryConfig::new(profile).validate().unwrap();
        }
        assert!(BudgetProfile::builtin("auto").is_none());
        let server = BudgetProfile::builtin("server").unwrap();
        assert!(server.budget(MemTag::Renderer).is_none());
        assert!(server.budget(MemTag::Audio).is_none());
    }

    // Natively and, in node, on wasm32 by `xtask wasm-test` (BUILD-33).
    #[cfg_attr(not(target_family = "wasm"), test)]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn builtin_hard_budgets_fit_the_limit_less_headroom() {
        for name in BUILTIN_PROFILES {
            let profile = BudgetProfile::builtin(name).unwrap();
            let top: u64 = profile
                .budgets
                .iter()
                .filter(|b| b.tag.parent().is_none())
                .map(|b| b.hard_bytes)
                .sum();
            assert!(
                top <= profile.platform_limit_bytes - profile.headroom_bytes,
                "{name}: {top}"
            );
        }
        // The spec's console figure: 24 GB with 2 GB of headroom, so at most 22 GB of hard budgets.
        let console = BudgetProfile::builtin("console").unwrap();
        assert_eq!(console.platform_limit_bytes, 24 * GIB);
        assert_eq!(console.headroom_bytes, 2 * GIB);
    }

    #[test]
    fn a_profile_that_breaks_a_rule_is_refused() {
        let base = BudgetProfile::builtin("pc_min").unwrap();
        let budget = |tag, soft, hard| MemoryBudget {
            tag,
            soft_bytes: soft,
            hard_bytes: hard,
        };

        let mut soft_over = base.clone();
        soft_over.set(budget(MemTag::Ai, 2 * MIB, MIB));
        assert_eq!(
            soft_over.validate(),
            Err(ProfileError::SoftOverHard(MemTag::Ai))
        );

        let mut twice = base.clone();
        twice.budgets.push(budget(MemTag::Ai, 0, MIB));
        assert_eq!(twice.validate(), Err(ProfileError::ListedTwice(MemTag::Ai)));

        let mut over_parent = base.clone();
        over_parent.set(budget(MemTag::RendererTextures, 0, 5 * GIB));
        assert_eq!(
            over_parent.validate(),
            Err(ProfileError::OverParent {
                tag: MemTag::RendererTextures,
                parent: MemTag::Renderer
            })
        );
        // Without a parent budget, a child is top-level and counts toward the limit.
        let mut orphan = base.clone();
        orphan.remove(MemTag::Renderer);
        orphan.validate().unwrap();

        let mut over_limit = base.clone();
        over_limit.set(budget(MemTag::Ecs, 0, 4 * GIB));
        assert!(matches!(
            over_limit.validate(),
            Err(ProfileError::OverLimit { .. })
        ));
        // With no limit, nothing is too much.
        over_limit.platform_limit_bytes = 0;
        over_limit.validate().unwrap();

        let mut headroom = base.clone();
        headroom.headroom_bytes = headroom.platform_limit_bytes;
        assert_eq!(headroom.validate(), Err(ProfileError::HeadroomOverLimit));

        let mut thresholds = MemoryConfig::new(base);
        thresholds.hard_pct = 99;
        thresholds.critical_pct = 98;
        assert_eq!(thresholds.validate(), Err(ProfileError::BadThresholds));
        assert_eq!(
            MemorySystem::configure(&thresholds),
            Err(ProfileError::BadThresholds)
        );
    }

    #[test]
    fn configure_applies_budgets_limit_thresholds_and_hold() {
        let _guard = test_budgets();
        let mut profile = BudgetProfile::empty("test");
        profile.platform_limit_bytes = 1000 * MIB;
        profile.headroom_bytes = 100 * MIB;
        profile.set(MemoryBudget {
            tag: MemTag(240),
            soft_bytes: 0,
            hard_bytes: 10 * MIB,
        });
        let mut config = MemoryConfig::new(profile);
        config.soft_pct = 50;
        config.hard_pct = 60;
        config.critical_pct = 70;
        config.refusal_hold_frames = 2;
        MemorySystem::configure(&config).unwrap();

        let report = MemorySystem::report();
        assert_eq!(report.platform_limit_bytes, 1000 * MIB);
        let row = report.tags.iter().find(|t| t.tag == MemTag(240)).unwrap();
        assert_eq!(row.hard_bytes, 10 * MIB);

        // The hold: a refusal reads Hard through two frame ends, then decays.
        let scope = PressureScope::Tag(MemTag(240));
        MemorySystem::try_reserve(MemTag(240), 5 * MIB).unwrap();
        assert!(matches!(
            MemorySystem::try_reserve(MemTag(240), 6 * MIB),
            Err(MemoryError::OutOfMemory { .. })
        ));
        for _ in 0..2 {
            MemorySystem::end_frame();
            assert_eq!(
                MemorySystem::scope_pressure(scope).level,
                PressureLevel::Hard
            );
        }
        MemorySystem::end_frame();
        assert_eq!(MemorySystem::scope_pressure(scope).level, PressureLevel::Ok);
        MemorySystem::release(MemTag(240), 5 * MIB);

        // The thresholds: 60% of the 1000 MiB limit is Hard for the platform scope.
        let other = MemTag(241);
        MemorySystem::try_reserve(other, 650 * MIB).unwrap();
        assert_eq!(
            MemorySystem::scope_pressure(PressureScope::Global).level,
            PressureLevel::Hard
        );
        MemorySystem::release(other, 650 * MIB);

        // The config's own limit wins over the profile's.
        config.platform_limit_bytes = 2000 * MIB;
        MemorySystem::configure(&config).unwrap();
        assert_eq!(MemorySystem::report().platform_limit_bytes, 2000 * MIB);

        MemorySystem::init(Vec::new());
        MemorySystem::configure_pressure(PressureConfig::default());
        MemorySystem::set_refusal_hold_frames(crate::REFUSAL_HOLD_FRAMES);
    }

    #[test]
    fn auto_picks_by_role_and_memory() {
        assert_eq!(auto_profile(true, Some(64 * GIB)), "server");
        assert_eq!(auto_profile(true, None), "server");
        assert_eq!(auto_profile(false, Some(32 * GIB)), "pc_high");
        assert_eq!(auto_profile(false, Some(24 * GIB)), "pc_high");
        assert_eq!(auto_profile(false, Some(16 * GIB)), "pc_min");
        assert_eq!(auto_profile(false, None), "pc_min");
        #[cfg(all(any(unix, windows), not(miri)))]
        assert!(physical_memory_bytes().is_some_and(|b| b >= 64 * MIB));
    }

    // Natively and, in node, on wasm32 by `xtask wasm-test` (BUILD-33).
    #[cfg_attr(not(target_family = "wasm"), test)]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn the_web_profile_fits_a_tab() {
        let web = BudgetProfile::builtin("web").unwrap();
        assert_eq!(web.platform_limit_bytes, 2 * GIB);
        assert_eq!(web.headroom_bytes, 256 * MIB);
        let top: u64 = web
            .budgets
            .iter()
            .filter(|b| b.tag.parent().is_none())
            .map(|b| b.hard_bytes)
            .sum();
        assert!(top <= 1792 * MIB, "{top}");
        // Every subsystem a desktop client budgets is budgeted, and never above `pc_min`.
        let pc_min = BudgetProfile::builtin("pc_min").unwrap();
        assert_eq!(web.budgets.len(), pc_min.budgets.len());
        for min in &pc_min.budgets {
            let budget = web.budget(min.tag).expect("every pc_min tag");
            assert!(budget.hard_bytes <= min.hard_bytes, "{}", min.tag.name());
            assert!(budget.soft_bytes > 0, "{}", min.tag.name());
        }
    }

    // Natively and, in node, on wasm32 by `xtask wasm-test` (BUILD-33).
    #[cfg_attr(not(target_family = "wasm"), test)]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn auto_picks_web_in_a_browser() {
        assert_eq!(auto_profile_for(true, false, None), "web");
        assert_eq!(auto_profile_for(true, false, Some(64 * GIB)), "web");
        assert_eq!(auto_profile_for(true, true, None), "server");
        assert_eq!(auto_profile_for(false, false, Some(32 * GIB)), "pc_high");
        assert_eq!(auto_profile_for(false, false, None), "pc_min");
        let browser = cfg!(target_arch = "wasm32");
        for physical in [None, Some(16 * GIB), Some(32 * GIB)] {
            assert_eq!(
                auto_profile(false, physical),
                auto_profile_for(browser, false, physical)
            );
        }
    }

    // Natively and, in node, on wasm32 by `xtask wasm-test` (BUILD-33).
    #[cfg_attr(not(target_family = "wasm"), test)]
    #[cfg_attr(target_family = "wasm", wasm_bindgen_test::wasm_bindgen_test)]
    fn linear_memory_is_known_only_on_wasm32() {
        let bytes = linear_memory_bytes();
        if cfg!(target_arch = "wasm32") {
            assert!(bytes.is_some_and(|b| b > 0 && b % (64 * 1024) == 0));
        } else {
            assert_eq!(bytes, None);
        }
    }

    #[test]
    fn only_one_frame_owner_at_a_time() {
        let _guard = test_budgets();
        let owner = MemorySystem::claim_frame().expect("no one owns the frame in tests");
        assert!(MemorySystem::claim_frame().is_none());
        let frame = MemorySystem::frame();
        owner.end_frame();
        assert_eq!(MemorySystem::frame(), frame + 1);
        drop(owner);
        let again = MemorySystem::claim_frame();
        assert!(again.is_some(), "the next claim after a drop succeeds");
    }
}
