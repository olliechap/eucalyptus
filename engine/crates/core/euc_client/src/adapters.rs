//! Which GPU adapter a window starts on, and what to try when one fails (KERN-58).
//!
//! An adapter can look the best and still not run the engine: its driver refuses a shader while
//! the pipelines are built, and the device is lost. [`Tries`] keeps what failed, so the client
//! goes on to the next adapter, and gives up only when none is left.

use euc_rhi::{AdapterInfo, BackendKind, DeviceType};

use crate::FailedAdapter;

/// Frames drawn on a device before its adapter counts as one that works. A device lost sooner
/// counts against its adapter; one lost later is made again on it, as before.
pub(crate) const PROVEN_FRAMES: u32 = 120;

/// An adapter as a later instance finds it again: ids are given anew by each.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    backend: BackendKind,
    vendor: u32,
    device: u32,
    name: String,
}

impl Key {
    fn of(info: &AdapterInfo) -> Self {
        Self {
            backend: info.backend,
            vendor: info.vendor_id,
            device: info.device_id,
            name: info.name.clone(),
        }
    }
}

/// Moves the adapters with `name` in theirs, in any letter case, to the front, and says whether
/// there is one. The order is otherwise kept, so the best of them is first.
pub(crate) fn named_first(ranked: &mut [AdapterInfo], name: &str) -> bool {
    let name = name.to_lowercase();
    let named = |info: &AdapterInfo| info.name.to_lowercase().contains(&name);
    ranked.sort_by_key(|info| !named(info));
    ranked.first().is_some_and(named)
}

/// Every adapter in `ranked` for the log, best first: its name, its API and its kind.
pub(crate) fn adapter_list(ranked: &[AdapterInfo]) -> String {
    if ranked.is_empty() {
        return "none that can draw to the window".into();
    }
    let each = ranked.iter().map(|info| {
        let kind = match info.device_type {
            DeviceType::Discrete => "discrete",
            DeviceType::Integrated => "integrated",
            DeviceType::Virtual => "virtual",
            DeviceType::Cpu => "software",
            DeviceType::Other => "other",
        };
        format!("{} ({}, {kind})", info.name, info.backend.name())
    });
    each.collect::<Vec<_>>().join("; ")
}

/// The adapters that failed, each with how often and what the last failure said.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tries {
    failed: Vec<(Key, u32, String)>,
}

impl Tries {
    /// Notes that `info`'s adapter failed with `error`.
    pub fn fail(&mut self, info: &AdapterInfo, error: &str) {
        let key = Key::of(info);
        match self.failed.iter_mut().find(|(k, ..)| *k == key) {
            Some((_, times, last)) => {
                *times += 1;
                *last = error.to_string();
            }
            None => self.failed.push((key, 1, error.to_string())),
        }
    }

    /// `info`'s adapter drew for a while: its failures are forgotten, and the others' are kept.
    pub fn worked(&mut self, info: &AdapterInfo) {
        let key = Key::of(info);
        self.failed.retain(|(k, ..)| *k != key);
    }

    fn times(&self, info: &AdapterInfo) -> u32 {
        let key = Key::of(info);
        self.failed
            .iter()
            .find(|(k, ..)| *k == key)
            .map_or(0, |(_, times, _)| *times)
    }

    /// `ranked`, best first, as they should be tried: those that never failed, then those that
    /// failed fewer than `most` times. One that failed `most` times is left out.
    pub fn order(&self, ranked: Vec<AdapterInfo>, most: u32) -> Vec<AdapterInfo> {
        let mut left: Vec<_> = ranked
            .into_iter()
            .filter(|info| self.times(info) < most)
            .collect();
        // Stable, so the ranking holds within a count.
        left.sort_by_key(|info| self.times(info));
        left
    }

    /// The adapters that failed, without the one in use: one that has not drawn for long since
    /// it failed counts still, and a computer with no other goes on with it.
    pub fn failed_beside(&self, used: &AdapterInfo) -> Vec<FailedAdapter> {
        let used = Key::of(used);
        let mut others = self.clone();
        others.failed.retain(|(k, ..)| *k != used);
        others.failed()
    }

    /// The adapters that failed, for a message.
    fn failed(&self) -> Vec<FailedAdapter> {
        self.failed
            .iter()
            .map(|(key, _, error)| FailedAdapter {
                name: key.name.clone(),
                backend: key.backend,
                error: error.clone(),
            })
            .collect()
    }

    /// What to say when no adapter is left.
    pub fn error(&self) -> String {
        if self.failed.is_empty() {
            return "no GPU adapter can draw to the window".into();
        }
        let each: Vec<String> = self.failed().iter().map(ToString::to_string).collect();
        format!("no GPU adapter could start the game: {}", each.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapters() -> Option<Vec<AdapterInfo>> {
        let device = euc_rhi::Device::headless_for_test()?;
        let make = |name: &str, backend| AdapterInfo {
            name: name.into(),
            backend,
            ..device.info().clone()
        };
        Some(vec![
            make("card", BackendKind::Dx12),
            make("card", BackendKind::Vulkan),
            make("software", BackendKind::Vulkan),
        ])
    }

    fn shown(list: &[AdapterInfo]) -> Vec<(&str, BackendKind)> {
        list.iter().map(|i| (i.name.as_str(), i.backend)).collect()
    }

    #[test]
    fn a_named_card_goes_first_and_the_log_lists_them_all() {
        let Some(mut all) = adapters() else { return };
        for (info, kind) in all.iter_mut().zip([
            DeviceType::Discrete,
            DeviceType::Integrated,
            DeviceType::Cpu,
        ]) {
            info.device_type = kind;
        }
        assert_eq!(
            adapter_list(&all),
            "card (d3d12, discrete); card (vulkan, integrated); \
             software (vulkan, software)"
        );
        assert_eq!(adapter_list(&[]), "none that can draw to the window");
        let before = all.clone();
        assert!(!named_first(&mut all, "GeForce"));
        assert_eq!(all, before);
        assert!(named_first(&mut all, "SOFT"));
        assert_eq!(shown(&all)[0], ("software", BackendKind::Vulkan));
        assert_eq!(all[1..], before[..2]);
    }

    #[test]
    fn a_failed_adapter_goes_last_and_then_out() {
        let Some(all) = adapters() else { return };
        let mut tries = Tries::default();
        assert_eq!(shown(&tries.order(all.clone(), 1)), shown(&all));
        assert_eq!(tries.error(), "no GPU adapter can draw to the window");

        // The same card through another API is another adapter.
        tries.fail(&all[0], "Parent device is lost");
        assert_eq!(shown(&tries.order(all.clone(), 1)), shown(&all[1..]));
        let last = tries.order(all.clone(), 2);
        assert_eq!(last[2], all[0]);
        assert_eq!(last.len(), 3);

        tries.fail(&all[0], "Parent device is lost");
        assert_eq!(shown(&tries.order(all.clone(), 2)), shown(&all[1..]));

        // One that drew for a while starts afresh; the one that never started stays out.
        let mut later = tries.clone();
        later.fail(&all[1], "lost");
        later.worked(&all[1]);
        assert_eq!(shown(&later.order(all.clone(), 2)), shown(&all[1..]));
        let failed = tries.failed();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].to_string(), "card (d3d12): Parent device is lost");
        // The only adapter there is, used again after it failed, is not one that failed.
        assert!(tries.failed_beside(&all[0]).is_empty());
        assert_eq!(tries.failed_beside(&all[1]), failed);
        tries.fail(&all[1], "no memory");
        tries.fail(&all[2], "refused");
        assert!(tries.order(all, 1).is_empty());
        assert_eq!(
            tries.error(),
            "no GPU adapter could start the game: card (d3d12): Parent device is lost; \
             card (vulkan): no memory; software (vulkan): refused"
        );
    }
}
