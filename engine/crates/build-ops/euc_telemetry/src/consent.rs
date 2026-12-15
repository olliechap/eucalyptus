//! Consent levels and the `telemetry.*` settings the client reads.

use euc_reflect::settings::SettingValue;

use crate::event::EventClass;

/// The consent setting: what the player agreed to send.
pub const CONSENT_KEY: &str = "telemetry.consent";
/// The upload switch. Live ops can turn it off remotely (the kill switch).
pub const UPLOAD_KEY: &str = "telemetry.upload";
/// Steady performance samples per second.
pub const PERF_HZ_KEY: &str = "telemetry.perf_hz";
/// Seconds between batch uploads.
pub const BATCH_S_KEY: &str = "telemetry.batch_s";
/// Seconds between remote config fetches.
pub const CONFIG_POLL_S_KEY: &str = "telemetry.config_poll_s";

/// What the player agreed to send. Nothing leaves the machine without consent.
///
/// Gates go through the methods ([`Consent::allows`], [`Consent::allows_crashes`],
/// [`Consent::allows_unasked_crash`] and the rest), never a comparison with a level:
/// `Unasked` is ordered below `None`, so "above none" is not "some consent".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Consent {
    /// The player has not chosen yet (`telemetry.consent` is `unasked`, written only by a true
    /// first launch). No event class and no ordinary crash report is allowed. A minimal crash
    /// report may go only where the signed config and the region's signed policy both allow it
    /// (TELE-14).
    Unasked,
    /// Nothing is sent. The default: a lost, reset or unknown value is this.
    #[default]
    None,
    /// Crash reports and crash summaries only.
    Crashes,
    /// Crashes, performance, session, gameplay and economy events.
    Full,
}

impl Consent {
    /// Reads the setting's value (`unasked`, `none`, `crashes`, `full`). Anything else is
    /// `None`, so a garbled value is an objection, never "not asked".
    pub fn parse(text: &str) -> Consent {
        match text {
            "unasked" => Consent::Unasked,
            "crashes" => Consent::Crashes,
            "full" => Consent::Full,
            _ => Consent::None,
        }
    }

    /// The setting's value for this level.
    pub fn as_str(self) -> &'static str {
        match self {
            Consent::Unasked => "unasked",
            Consent::None => "none",
            Consent::Crashes => "crashes",
            Consent::Full => "full",
        }
    }

    /// Whether an event of `class` may be kept for upload at this level.
    pub fn allows(self, class: EventClass) -> bool {
        match self {
            Consent::Unasked | Consent::None => false,
            Consent::Crashes => class == EventClass::Crash,
            Consent::Full => true,
        }
    }

    /// Whether every event class may be kept at this level.
    pub fn allows_every_class(self) -> bool {
        EventClass::ALL.iter().all(|&c| self.allows(c))
    }

    /// Whether no event class may be kept at this level.
    pub fn allows_no_class(self) -> bool {
        !EventClass::ALL.iter().any(|&c| self.allows(c))
    }

    /// Whether nothing at all may be sent at this level: no event class and no crash report.
    pub fn allows_nothing(self) -> bool {
        self.allows_no_class() && !self.allows_crashes()
    }

    /// Whether crash reports may be uploaded at this level.
    pub fn allows_crashes(self) -> bool {
        matches!(self, Consent::Crashes | Consent::Full)
    }

    /// Whether this is the level at which a minimal crash report may go before the player
    /// chooses, where the signed config and the region's policy allow it: `Unasked` only.
    pub fn allows_unasked_crash(self) -> bool {
        self == Consent::Unasked
    }

    /// Whether a crash report spooled before the player chose is kept: at `Unasked`, and once
    /// crash reports are allowed. Choosing Nothing removes it.
    pub fn keeps_unasked_crashes(self) -> bool {
        self.allows_unasked_crash() || self.allows_crashes()
    }

    pub(crate) fn to_u8(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_u8(v: u8) -> Consent {
        match v {
            0 => Consent::Unasked,
            2 => Consent::Crashes,
            3 => Consent::Full,
            _ => Consent::None,
        }
    }
}

/// The live `telemetry.*` settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TelemetrySettings {
    /// `telemetry.consent`.
    pub consent: Consent,
    /// `telemetry.upload`: off sends nothing, whatever the consent.
    pub upload: bool,
    /// `telemetry.perf_hz`, 1 to 10.
    pub perf_hz: u32,
    /// `telemetry.batch_s`, 5 to 600.
    pub batch_s: u32,
    /// `telemetry.config_poll_s`, 10 to 180.
    pub config_poll_s: u32,
}

impl Default for TelemetrySettings {
    fn default() -> Self {
        Self {
            consent: Consent::None,
            upload: false,
            perf_hz: 1,
            batch_s: 30,
            config_poll_s: 60,
        }
    }
}

impl TelemetrySettings {
    /// Reads the settings by key; missing keys keep their defaults and numbers are clamped to
    /// their declared ranges.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        if let Some(v) = get(CONSENT_KEY) {
            s.consent = v.as_str().map(Consent::parse).unwrap_or_default();
        }
        if let Some(v) = get(UPLOAD_KEY).and_then(|v| v.as_bool()) {
            s.upload = v;
        }
        let int = |key: &str, lo: u32, hi: u32| {
            get(key)
                .and_then(|v| v.as_f64())
                .map(|v| (v.round().max(0.0) as u32).clamp(lo, hi))
        };
        if let Some(v) = int(PERF_HZ_KEY, 1, 10) {
            s.perf_hz = v;
        }
        if let Some(v) = int(BATCH_S_KEY, 5, 600) {
            s.batch_s = v;
        }
        if let Some(v) = int(CONFIG_POLL_S_KEY, 10, 180) {
            s.config_poll_s = v;
        }
        s
    }

    /// The consent that applies: none while upload is off.
    pub fn effective_consent(&self) -> Consent {
        if self.upload {
            self.consent
        } else {
            Consent::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_read_by_key_and_upload_off_means_no_consent() {
        let s = TelemetrySettings::from_settings(|k| match k {
            CONSENT_KEY => Some(SettingValue::Text("full".into())),
            PERF_HZ_KEY => Some(SettingValue::Int(50)),
            BATCH_S_KEY => Some(SettingValue::Int(10)),
            _ => None,
        });
        assert_eq!(s.consent, Consent::Full);
        assert_eq!(s.perf_hz, 10, "clamped");
        assert_eq!(s.batch_s, 10);
        assert_eq!(s.config_poll_s, 60);
        assert_eq!(s.effective_consent(), Consent::None, "upload defaults off");
        let on = TelemetrySettings { upload: true, ..s };
        assert_eq!(on.effective_consent(), Consent::Full);
        assert!(!Consent::Crashes.allows(EventClass::Perf));
        assert!(Consent::Crashes.allows(EventClass::Crash));
        assert!(!Consent::None.allows_crashes());
    }
}
