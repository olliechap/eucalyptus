//! Power and thermal state (PLAT-07): injection for headless runs, the poll interval, and the
//! Linux sysfs reader against fixture trees the tests write.

use std::path::{Path, PathBuf};

use euc_platform::{PowerEvent, PowerMonitor, PowerState, ThermalState};

const S: u64 = 1_000_000_000;

/// The spec's task 11 gate: a headless monitor injected with `Serious` reports it once.
#[test]
fn headless_injects_thermal_serious() {
    let mut monitor = PowerMonitor::headless();
    let mut events = Vec::new();
    monitor.poll(0, &mut events);
    assert!(events.is_empty(), "{events:?}");
    monitor.inject_thermal(ThermalState::Serious);
    monitor.poll(1, &mut events);
    assert_eq!(events, vec![PowerEvent::Thermal(ThermalState::Serious)]);
    assert_eq!(monitor.thermal_state(), ThermalState::Serious);
    events.clear();
    monitor.inject_thermal(ThermalState::Serious);
    monitor.poll(2, &mut events);
    assert!(events.is_empty(), "a repeat reports nothing: {events:?}");
}

/// An injected state holds whatever the OS reads, until it is released.
#[test]
fn injection_pins_until_released() {
    let root = Fixture::new("pins");
    root.supply("AC", "Mains", &[("online", "0")]);
    root.supply(
        "BAT0",
        "Battery",
        &[("status", "Discharging"), ("capacity", "50")],
    );
    let mut monitor = PowerMonitor::sysfs(root.path(), 1);
    assert!(monitor.power_state().on_battery);
    let plugged = PowerState {
        on_battery: false,
        battery_pct: Some(50),
        saver: false,
    };
    monitor.inject_power(plugged);
    let mut events = Vec::new();
    for t in 0..5 {
        monitor.poll(t * S, &mut events);
    }
    assert_eq!(events, vec![PowerEvent::Power(plugged)]);
    assert_eq!(monitor.power_state(), plugged);
    events.clear();
    monitor.release_injection();
    monitor.poll(10 * S, &mut events);
    assert!(monitor.power_state().on_battery);
    assert_eq!(events.len(), 1, "{events:?}");
}

/// The OS is read at most once per interval: a change on disk shows at the next due poll.
#[test]
fn poll_respects_the_interval() {
    let root = Fixture::new("interval");
    root.supply("AC", "Mains", &[("online", "1")]);
    root.supply(
        "BAT0",
        "Battery",
        &[("status", "Charging"), ("capacity", "80")],
    );
    let mut monitor = PowerMonitor::sysfs(root.path(), 5);
    let mut events = Vec::new();
    monitor.poll(0, &mut events);
    assert!(events.is_empty());
    root.supply("AC", "Mains", &[("online", "0")]);
    root.supply(
        "BAT0",
        "Battery",
        &[("status", "Discharging"), ("capacity", "79")],
    );
    monitor.poll(4 * S, &mut events);
    assert!(events.is_empty(), "not due yet: {events:?}");
    monitor.poll(5 * S, &mut events);
    assert_eq!(
        events,
        vec![PowerEvent::Power(PowerState {
            on_battery: true,
            battery_pct: Some(79),
            saver: false
        })]
    );
}

#[test]
fn ac_and_charging() {
    let root = Fixture::new("charging");
    root.supply("ADP1", "Mains", &[("online", "1")]);
    root.supply(
        "BAT0",
        "Battery",
        &[
            ("status", "Charging"),
            ("energy_now", "30000000"),
            ("energy_full", "40000000"),
        ],
    );
    let state = PowerMonitor::sysfs(root.path(), 5).power_state();
    assert_eq!(
        state,
        PowerState {
            on_battery: false,
            battery_pct: Some(75),
            saver: false
        }
    );
}

/// Two batteries weigh by their energy, and a mouse's battery does not count.
#[test]
fn discharging_two_batteries() {
    let root = Fixture::new("two");
    root.supply("AC", "Mains", &[("online", "0")]);
    root.supply(
        "BAT0",
        "Battery",
        &[
            ("status", "Discharging"),
            ("energy_now", "10000000"),
            ("energy_full", "20000000"),
        ],
    );
    root.supply(
        "BAT1",
        "Battery",
        &[
            ("status", "Unknown"),
            ("charge_now", "60000"),
            ("charge_full", "60000"),
        ],
    );
    root.supply(
        "hidpp_battery_0",
        "Battery",
        &[
            ("scope", "Device"),
            ("status", "Discharging"),
            ("capacity", "5"),
        ],
    );
    let state = PowerMonitor::sysfs(root.path(), 5).power_state();
    assert!(state.on_battery);
    // (10 + 0.06) / (20 + 0.06) of the summed units: the larger battery dominates.
    assert_eq!(state.battery_pct, Some(50));
}

#[test]
fn desktop_without_battery() {
    let root = Fixture::new("desktop");
    root.supply("AC", "Mains", &[("online", "1")]);
    let state = PowerMonitor::sysfs(root.path(), 5).power_state();
    assert_eq!(state, PowerState::default());
    // No power_supply folder at all.
    let empty = Fixture::new("empty");
    assert_eq!(
        PowerMonitor::sysfs(empty.path(), 5).power_state(),
        PowerState::default()
    );
}

#[test]
fn thermal_trips_map_to_states() {
    let cases = [
        (40_000, ThermalState::Nominal),
        (76_000, ThermalState::Fair),
        (85_000, ThermalState::Serious),
        (96_000, ThermalState::Serious),
        (105_000, ThermalState::Critical),
    ];
    for (temp, want) in cases {
        let root = Fixture::new(&format!("thermal-{temp}"));
        root.zone(
            0,
            temp,
            &[("passive", 80_000), ("hot", 95_000), ("critical", 105_000)],
        );
        // A cool zone without trips does not lower the hottest one.
        root.zone(1, 30_000, &[]);
        assert_eq!(
            PowerMonitor::sysfs(root.path(), 5).thermal_state(),
            want,
            "{temp}"
        );
    }
    // A zone whose trips read 0 (unset) stays Nominal.
    let root = Fixture::new("thermal-unset");
    root.zone(0, 90_000, &[("passive", 0), ("critical", 0)]);
    assert_eq!(
        PowerMonitor::sysfs(root.path(), 5).thermal_state(),
        ThermalState::Nominal
    );
}

/// A sysfs tree in a scratch folder.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc-power-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn supply(&self, name: &str, kind: &str, files: &[(&str, &str)]) {
        let dir = self.0.join("class/power_supply").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("type"), format!("{kind}\n")).unwrap();
        for (file, value) in files {
            std::fs::write(dir.join(file), format!("{value}\n")).unwrap();
        }
    }

    fn zone(&self, n: u32, temp: i64, trips: &[(&str, i64)]) {
        let dir = self
            .0
            .join("class/thermal")
            .join(format!("thermal_zone{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("temp"), format!("{temp}\n")).unwrap();
        for (i, (kind, at)) in trips.iter().enumerate() {
            std::fs::write(
                dir.join(format!("trip_point_{i}_type")),
                format!("{kind}\n"),
            )
            .unwrap();
            std::fs::write(dir.join(format!("trip_point_{i}_temp")), format!("{at}\n")).unwrap();
        }
        // A cooling device sits beside the zones and is not one.
        std::fs::create_dir_all(self.0.join("class/thermal/cooling_device0")).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
