//! The player's region pick (ONLN-15): [`RegionChoice`] from the client's resolved settings.
//! `online.region` is a profile row and reaches it as the player saved it. `online.max_rtt_ms`
//! is a game row with no player scope: it is the game's saved value, which the game hands the
//! client in `ClientDesc::settings` (`PlayerSettingsDesc::with_game_values`, SET-11), else
//! the row's default.

use euc_online::RegionChoice;
use euc_reflect::settings::SettingValue;
use euc_settings::PlayerSettings;

use crate::Client;

/// `RegionChoice::from_settings` over `settings`' resolved values.
pub fn region_choice(settings: &PlayerSettings) -> RegionChoice {
    RegionChoice::from_settings(
        |k| {
            settings
                .value(k)
                .and_then(|v| v.as_str().map(str::to_string))
        },
        |k| match settings.value(k) {
            Some(SettingValue::Int(v)) => Some(v),
            _ => None,
        },
    )
}

impl Client {
    /// How this client picks its region from the player's and the game's settings, read now:
    /// call it when matchmaking starts, so a change on the Settings screen is used.
    pub fn region_choice(&self) -> RegionChoice {
        region_choice(&self.settings)
    }
}

#[cfg(test)]
mod tests {
    use euc_online::{valid_region_id, RegionId, REGION_ID_MAX};
    use euc_reflect::settings::SettingValue;
    use euc_settings::PlayerSettingsDesc;
    use euc_telemetry::valid_region;

    use super::*;

    #[test]
    fn the_profiles_region_reaches_the_choice() {
        let mut settings = PlayerSettings::open(PlayerSettingsDesc::rows(&[]), None).0;
        assert_eq!(
            region_choice(&settings),
            RegionChoice {
                preferred: None,
                max_rtt_ms: RegionChoice::DEFAULT_MAX_RTT_MS,
            }
        );
        settings
            .store
            .set("online.region", SettingValue::Text("eu-west".into()))
            .unwrap();
        assert_eq!(
            region_choice(&settings).preferred,
            Some(RegionId("eu-west".into()))
        );
        // A game row with no player scope: the player cannot save it, and with no saved value
        // of the game's the client reads the row's default.
        assert!(settings
            .store
            .set("online.max_rtt_ms", SettingValue::Int(90))
            .is_err());
        assert_eq!(
            region_choice(&settings).max_rtt_ms,
            RegionChoice::DEFAULT_MAX_RTT_MS
        );
        // A game that does not show the row leaves the player's choice unset.
        let hidden = PlayerSettings::open(PlayerSettingsDesc::rows(&["ui.scale"]), None).0;
        assert_eq!(region_choice(&hidden).preferred, None);
    }

    /// A game's saved ping limit reaches the choice, whether or not its Settings screen lists
    /// the row, and the player cannot change it (SET-11).
    #[test]
    fn a_games_saved_ping_limit_reaches_the_choice() {
        let mut saved = euc_reflect::settings::Values::new();
        saved.set("online.max_rtt_ms", SettingValue::Int(90));
        for rows in [&[][..], &["ui.scale"][..]] {
            let (mut settings, report) = PlayerSettings::open(
                PlayerSettingsDesc::rows(rows).with_game_values(saved.clone().into()),
                None,
            );
            assert!(report.game_values.is_empty(), "{:?}", report.game_values);
            assert_eq!(region_choice(&settings).max_rtt_ms, 90);
            assert!(settings
                .store
                .set("online.max_rtt_ms", SettingValue::Int(400))
                .is_err());
            assert_eq!(region_choice(&settings).max_rtt_ms, 90);
        }
    }

    /// Every fleet region id is one telemetry's `online.session` can report, so no session's
    /// region is quietly dropped from the report (ONLN-15 review, C3).
    #[test]
    fn every_region_id_is_a_region_telemetry_reports() {
        const BYTES: &[u8] = b"az09-A_ .";
        let mut tried = 0;
        // Every id of up to three bytes from a mix of allowed and refused bytes, and the
        // edges of the length.
        let mut ids: Vec<String> = vec![String::new()];
        for _ in 0..3 {
            let longer: Vec<String> = ids
                .iter()
                .flat_map(|id| BYTES.iter().map(move |&b| format!("{id}{}", b as char)))
                .collect();
            ids.extend(longer);
        }
        ids.dedup();
        for n in [REGION_ID_MAX - 1, REGION_ID_MAX, REGION_ID_MAX + 1] {
            ids.push("a".repeat(n));
            ids.push(format!("-{}", "a".repeat(n - 1)));
            ids.push(format!("{}-", "9".repeat(n - 1)));
        }
        for id in &ids {
            if valid_region_id(id) {
                assert!(
                    valid_region(id),
                    "{id:?} is a fleet region telemetry refuses"
                );
                tried += 1;
            }
        }
        assert!(tried > 100, "{tried}");
    }
}
