//! Telemetry for every game on the client. The client opens a [`TelemetryClient`] with the
//! engine's events and the game's cooked `telemetry/events.ron`, keeps it on the player's
//! `telemetry.*` settings, and forwards each settings commit as `settings.applied`, so no game
//! maps the event itself. Consent decides what the sink keeps; nothing uploads until a game
//! sets an uploader.

use euc_asset_pipeline::Content;
use euc_input::DeviceFamily;
use euc_platform::{now_ns, MonitorInfo};
use euc_settings::PlayerSettings;
use euc_telemetry::{
    BuildId, EventRegistry, SessionId, SettingsApplied, TelemetryClient, TelemetrySettings,
    EVENTS_ASSET,
};

/// The engine's events and the game's from `content`, on the player's settings. A broken
/// events file is reported and the engine's events are used alone.
pub fn open_telemetry(
    content: &Content,
    settings: &PlayerSettings,
    program: &str,
) -> TelemetryClient {
    let registry = match content
        .exists(EVENTS_ASSET)
        .then(|| content.text(EVENTS_ASSET))
    {
        Some(Ok(text)) => EventRegistry::from_cooked(&text).unwrap_or_else(|e| {
            report!("{program}: {EVENTS_ASSET}: {e}");
            engine_events()
        }),
        Some(Err(e)) => {
            report!("{program}: {EVENTS_ASSET}: {e}");
            engine_events()
        }
        None => engine_events(),
    };
    // The installed manifest's release id, as crash reports carry (PKG-14); 0 for a run with
    // none. A session id only has to differ between runs.
    let build = BuildId(crate::client::running_release().map_or(0, |release| release.0));
    let session = SessionId(now_ns() ^ run_salt().rotate_left(32));
    TelemetryClient::new(registry, telemetry_settings(settings), build, session)
}

/// What tells this run's session id from another started at the same moment: the process id, or
/// in a browser (wasm32), which has none, the wall clock in nanoseconds.
fn run_salt() -> u64 {
    #[cfg(not(target_arch = "wasm32"))]
    return u64::from(std::process::id());
    #[cfg(target_arch = "wasm32")]
    return euc_platform::time::SystemTime::now()
        .duration_since(euc_platform::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
}

fn engine_events() -> EventRegistry {
    EventRegistry::engine().expect("the engine's events load")
}

/// The `telemetry.*` settings in force.
pub fn telemetry_settings(settings: &PlayerSettings) -> TelemetrySettings {
    TelemetrySettings::from_settings(|k| settings.value(k))
}

/// Forwards the settings committed since the last call as `settings.applied`, with the seven
/// props player settings publishes. `None` when nothing was committed; otherwise whether the
/// sink kept the event (consent and sampling decide).
pub fn forward_settings(
    settings: &mut PlayerSettings,
    monitors: &[MonitorInfo],
    device: DeviceFamily,
    telemetry: &TelemetryClient,
    time_s: f64,
) -> Option<bool> {
    let a = settings.take_applied(monitors, device)?;
    let props = SettingsApplied {
        preset: a.preset,
        width: a.width,
        height: a.height,
        upscaler: a.upscaler,
        frame_cap: a.frame_cap,
        hdr: a.hdr,
        device_kind: a.device_kind,
    };
    Some(telemetry.settings_applied(time_s, &props).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::settings::SettingValue;
    use euc_settings::{PlayerSettingsDesc, CM_PER_360_KEY};
    use euc_telemetry::Consent;

    #[test]
    fn settings_applied_forwarded_once() {
        let (mut settings, _) = PlayerSettings::open(PlayerSettingsDesc::rows(&[]), None);
        let telemetry = TelemetryClient::new(
            engine_events(),
            TelemetrySettings {
                consent: Consent::Full,
                upload: true,
                ..TelemetrySettings::default()
            },
            BuildId(1),
            SessionId(1),
        );
        let device = DeviceFamily::Gamepad;
        assert_eq!(
            forward_settings(&mut settings, &[], device, &telemetry, 0.0),
            None
        );
        settings
            .store
            .set(CM_PER_360_KEY, SettingValue::Float(31.0))
            .unwrap();
        assert_eq!(
            forward_settings(&mut settings, &[], device, &telemetry, 1.0),
            Some(true)
        );
        assert_eq!(
            forward_settings(&mut settings, &[], device, &telemetry, 2.0),
            None
        );
        let events = telemetry.sink().drain(16);
        assert_eq!(events.len(), 1);
        let json = telemetry.registry().to_json(&events[0]).unwrap();
        assert_eq!(json["name"], "settings.applied", "{json}");
        let props = json["props"].as_object().unwrap();
        let mut names: Vec<&str> = props.keys().map(String::as_str).collect();
        names.sort_unstable();
        let mut want = euc_settings::SettingsApplied::PROPS;
        want.sort_unstable();
        assert_eq!(names, want, "the seven props and no others");
        assert_eq!(props["device_kind"], "gamepad");

        // Without consent the commit is still taken, and nothing is kept.
        telemetry.sink().set_consent(Consent::None);
        settings
            .store
            .set(CM_PER_360_KEY, SettingValue::Float(32.0))
            .unwrap();
        assert_eq!(
            forward_settings(&mut settings, &[], device, &telemetry, 3.0),
            Some(false)
        );
        assert!(telemetry.sink().is_empty());
    }
}
