//! The game's resolved `online.*` settings, read by key (ONLN-15).
//!
//! A deployed service or beacon is started with `--settings <file>`: the game's saved values
//! for this module, `config/online-services.ron` in the game's repository, in the settings
//! format (`docs/game-engine/settings.md`). Each reader takes the value by its key and keeps
//! the declared default for a key the file does not hold. A flag on the command line overrides
//! the file, for dev runs.

use std::path::Path;

use euc_reflect::settings::Values;

/// The file a game saves this module's values in, relative to its project root.
pub const SETTINGS_FILE: &str = "config/online-services.ron";
/// The setting that names the regions every environment's fleet runs in.
pub const FLEET_REGIONS_KEY: &str = "online.fleet_regions";

/// The game's saved `online.*` values. Empty when no file was given: every reader then keeps
/// its declared default.
#[derive(Clone, Debug, Default)]
pub struct OnlineSettings(Values);

impl OnlineSettings {
    /// No saved values.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Reads the file `--settings` names. A file that is missing or does not read is an error:
    /// a service never starts on defaults when it was told to read a file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_ron(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn from_ron(text: &str) -> Result<Self, String> {
        Values::from_ron(text).map(Self)
    }

    /// A whole-number setting by key.
    pub fn int(&self, key: &str) -> Option<i64> {
        match self.0.get(key)? {
            euc_reflect::settings::SettingValue::Int(v) => Some(*v),
            _ => None,
        }
    }

    /// A text setting by key.
    pub fn text(&self, key: &str) -> Option<String> {
        self.0.get(key)?.as_str().map(str::to_string)
    }

    /// `online.fleet_regions`, empty when unset.
    pub fn fleet_regions(&self) -> String {
        self.text(FLEET_REGIONS_KEY).unwrap_or_default()
    }
}

/// The beacon's reply caps: each flag when given, otherwise the game's saved value by key
/// (`online.beacon_reply_rate`, `online.beacon_reply_burst`, `online.beacon_global_rate`),
/// otherwise the declared default.
pub fn beacon_limits(
    settings: &OnlineSettings,
    reply_rate: Option<i64>,
    reply_burst: Option<i64>,
    global_rate: Option<i64>,
) -> euc_online::BeaconLimits {
    euc_online::BeaconLimits::from_settings(|key| {
        let flag = match key {
            "online.beacon_reply_rate" => reply_rate,
            "online.beacon_reply_burst" => reply_burst,
            "online.beacon_global_rate" => global_rate,
            _ => None,
        };
        flag.or_else(|| settings.int(key))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_by_key() {
        use euc_reflect::settings::SettingValue;
        let mut values = Values::new();
        values.set("online.party_cap", SettingValue::Int(6));
        values.set("online.fleet_regions", SettingValue::Text("eu, us".into()));
        // The file a game saves: euc_reflect's values format.
        let settings = OnlineSettings::from_ron(&values.to_ron("saved by the studio")).unwrap();
        assert_eq!(settings.int("online.party_cap"), Some(6));
        assert_eq!(settings.text("online.party_cap"), None);
        assert_eq!(settings.fleet_regions(), "eu, us");
        assert_eq!(settings.int("online.mint_per_account"), None);
        assert_eq!(OnlineSettings::empty().fleet_regions(), "");
    }

    #[test]
    fn a_flag_overrides_the_file_and_the_file_the_default() {
        use euc_reflect::settings::SettingValue;
        let mut values = Values::new();
        values.set("online.beacon_reply_rate", SettingValue::Int(4));
        values.set("online.beacon_reply_burst", SettingValue::Int(8));
        let settings = OnlineSettings::from_ron(&values.to_ron("")).unwrap();
        let limits = beacon_limits(&settings, Some(2), None, None);
        assert_eq!(
            (limits.reply_rate, limits.reply_burst, limits.global_rate),
            (2, 8, 5_000)
        );
    }

    #[test]
    fn a_named_file_that_is_missing_is_an_error() {
        let err = OnlineSettings::load(Path::new("/nonexistent/online-services.ron")).unwrap_err();
        assert!(err.contains("online-services.ron"), "{err}");
        assert!(OnlineSettings::from_ron("not ron (").is_err());
    }
}
