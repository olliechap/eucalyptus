//! The ranges of post's number settings, read from `post-upscaling.settings.ron` (POST-21).
//!
//! The settings file is the one source of truth for a setting's range: `PostStack::apply_setting`
//! and `AccessSettings::apply_setting` clamp a number to the range the file declares, so a value
//! the settings screen refuses is never applied either. The file is built in, as the kernel's is.

use std::sync::OnceLock;

use euc_reflect::settings::{Kind, ModuleSettings};

/// `post-upscaling.settings.ron`, built in.
pub const POST_SETTINGS: &str =
    include_str!("../../../../../docs/game-engine/modules/rendering/post-upscaling.settings.ron");

/// Every `Float` and `Int` setting in [`POST_SETTINGS`], by key, with its range.
pub fn number_ranges() -> &'static [(String, f64, f64)] {
    static RANGES: OnceLock<Vec<(String, f64, f64)>> = OnceLock::new();
    RANGES.get_or_init(|| {
        let module = ModuleSettings::from_ron(POST_SETTINGS)
            .expect("post-upscaling.settings.ron reads (a test checks it)");
        module
            .settings
            .into_iter()
            .filter_map(|setting| match setting.kind {
                Kind::Float { min, max } => Some((setting.key, min, max)),
                Kind::Int { min, max } => Some((setting.key, min as f64, max as f64)),
                _ => None,
            })
            .collect()
    })
}

/// `value` clamped to `key`'s range in the settings file; `None` for a key the file gives no
/// number range, so the setting is not applied.
pub fn clamp(key: &str, value: f64) -> Option<f32> {
    let (_, min, max) = number_ranges().iter().find(|(k, _, _)| k == key)?;
    Some(value.clamp(*min, *max) as f32)
}
