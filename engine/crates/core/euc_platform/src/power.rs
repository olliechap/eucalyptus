//! Power and thermal state (PLAT-07, `reviews/plat07-ruling.md`): whether the machine runs on
//! battery, how full it is, whether the OS saves power, and how hot it runs.
//!
//! A [`PowerMonitor`] reads the OS at most every `plat.power_poll_s` seconds and reports a
//! change as a [`PowerEvent`]. Linux reads sysfs (`/sys/class/power_supply` and
//! `/sys/class/thermal`); Windows reads `GetSystemPowerStatus` and has no thermal reading; macOS,
//! Android and a browser report the defaults (PLAT-41). Tests and headless runs inject a state
//! ([`PowerMonitor::inject_thermal`]), which holds until released. These are the values the
//! module spec's `PlatformEvent::Power` and `PlatformEvent::Thermal` will carry.

use std::path::{Path, PathBuf};

use euc_reflect::settings::{SettingValue, Values};

/// The machine's power source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PowerState {
    /// Running on battery: no mains power and a battery discharging.
    pub on_battery: bool,
    /// How full the batteries are, 0 to 100, weighted by their energy; `None` with no battery
    /// (a desktop) or where the OS does not say.
    pub battery_pct: Option<u8>,
    /// The OS's battery or power saver is on.
    pub saver: bool,
}

/// How hot the machine runs, as the OS judges it: [`ThermalState::Nominal`] where the OS says
/// nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThermalState {
    #[default]
    Nominal,
    /// Warm, near where the OS starts to throttle.
    Fair,
    /// The OS throttles: a game should lower its load.
    Serious,
    /// At the OS's critical limit.
    Critical,
}

/// A change of power or thermal state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerEvent {
    Power(PowerState),
    Thermal(ThermalState),
}

/// `plat.power_poll_s`' default and range.
pub const POWER_POLL_S_DEFAULT: u32 = 5;
pub const POWER_POLL_S_RANGE: std::ops::RangeInclusive<u32> = 1..=60;

/// `plat.power_poll_s` from a game's saved values, clamped to its range; the default when
/// absent.
pub fn power_poll_s(values: &Values) -> u32 {
    values
        .get("plat.power_poll_s")
        .and_then(SettingValue::as_f64)
        .filter(|v| v.is_finite())
        .map_or(POWER_POLL_S_DEFAULT, |v| {
            (v.round() as i64).clamp(
                i64::from(*POWER_POLL_S_RANGE.start()),
                i64::from(*POWER_POLL_S_RANGE.end()),
            ) as u32
        })
}

/// Where readings come from.
#[derive(Debug)]
enum Reader {
    /// Nothing: the defaults, and what is injected.
    Headless,
    /// Linux's sysfs under `root` (`/sys` on a real machine).
    Sysfs(PathBuf),
    #[cfg(windows)]
    Windows,
}

impl Reader {
    fn read(&self) -> (PowerState, ThermalState) {
        match self {
            Reader::Headless => Default::default(),
            Reader::Sysfs(root) => (read_power_supply(root), read_thermal(root)),
            #[cfg(windows)]
            Reader::Windows => (windows_power(), ThermalState::Nominal),
        }
    }
}

/// Watches the machine's power and thermal state.
#[derive(Debug)]
pub struct PowerMonitor {
    reader: Reader,
    poll_ns: u64,
    /// When the OS was last read, on the caller's clock.
    last_read: Option<u64>,
    read_power: PowerState,
    read_thermal: ThermalState,
    injected_power: Option<PowerState>,
    injected_thermal: Option<ThermalState>,
    /// What was last reported, so only a change is.
    reported_power: PowerState,
    reported_thermal: ThermalState,
}

impl PowerMonitor {
    /// The OS's readings, read now and then at most every `poll_s` seconds (at least 1).
    pub fn new(poll_s: u32) -> Self {
        #[cfg(target_os = "linux")]
        let reader = Reader::Sysfs(PathBuf::from("/sys"));
        #[cfg(windows)]
        let reader = Reader::Windows;
        #[cfg(not(any(target_os = "linux", windows)))]
        let reader = Reader::Headless;
        Self::with_reader(reader, poll_s)
    }

    /// No OS readings: the defaults (mains power, [`ThermalState::Nominal`]) until something is
    /// injected.
    pub fn headless() -> Self {
        Self::with_reader(Reader::Headless, POWER_POLL_S_DEFAULT)
    }

    /// Readings from a sysfs tree under `root` laid out as Linux's `/sys`: tests point it at
    /// a fixture.
    pub fn sysfs(root: impl Into<PathBuf>, poll_s: u32) -> Self {
        Self::with_reader(Reader::Sysfs(root.into()), poll_s)
    }

    fn with_reader(reader: Reader, poll_s: u32) -> Self {
        let (power, thermal) = reader.read();
        Self {
            reader,
            poll_ns: u64::from(poll_s.max(1)) * 1_000_000_000,
            last_read: None,
            read_power: power,
            read_thermal: thermal,
            injected_power: None,
            injected_thermal: None,
            reported_power: power,
            reported_thermal: thermal,
        }
    }

    /// The power state: the injected one while there is one, else the last reading.
    pub fn power_state(&self) -> PowerState {
        self.injected_power.unwrap_or(self.read_power)
    }

    /// The thermal state: the injected one while there is one, else the last reading.
    pub fn thermal_state(&self) -> ThermalState {
        self.injected_thermal.unwrap_or(self.read_thermal)
    }

    /// Reads the OS when `poll_s` has passed since the last read (`now_ns` on any clock that
    /// only goes forward; the first call reads), and pushes onto `events` what changed since
    /// the last call: at most one power and one thermal event.
    pub fn poll(&mut self, now_ns: u64, events: &mut Vec<PowerEvent>) {
        let due = self
            .last_read
            .is_none_or(|last| now_ns.saturating_sub(last) >= self.poll_ns);
        if due {
            (self.read_power, self.read_thermal) = self.reader.read();
            self.last_read = Some(now_ns);
        }
        let power = self.power_state();
        if power != self.reported_power {
            self.reported_power = power;
            events.push(PowerEvent::Power(power));
        }
        let thermal = self.thermal_state();
        if thermal != self.reported_thermal {
            self.reported_thermal = thermal;
            events.push(PowerEvent::Thermal(thermal));
        }
    }

    /// Holds the power state at `state` until [`PowerMonitor::release_injection`]; the next
    /// [`PowerMonitor::poll`] reports it if it changed.
    pub fn inject_power(&mut self, state: PowerState) {
        self.injected_power = Some(state);
    }

    /// Holds the thermal state at `state` (`ThermalState::Serious`, say) until
    /// [`PowerMonitor::release_injection`].
    pub fn inject_thermal(&mut self, state: ThermalState) {
        self.injected_thermal = Some(state);
    }

    /// Goes back to the OS's readings.
    pub fn release_injection(&mut self) {
        self.injected_power = None;
        self.injected_thermal = None;
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_owned())
}

fn read_number(path: &Path) -> Option<i64> {
    read_trimmed(path)?.parse().ok()
}

/// Sorted entries of a sysfs class folder.
fn class_entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|read| read.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    entries.sort();
    entries
}

/// `root/class/power_supply`: mains (`Mains`, `USB`) online is AC; a system battery (not a
/// `Device` scope one, such as a mouse's) discharging without AC is battery. The level is the
/// batteries' energy (or charge) now over full, summed; a battery that gives only `capacity`
/// counts as that percent of 100.
fn read_power_supply(root: &Path) -> PowerState {
    let mut ac = false;
    let mut discharging = false;
    let (mut now, mut full) = (0i64, 0i64);
    let mut batteries = 0;
    for supply in class_entries(&root.join("class/power_supply")) {
        let kind = read_trimmed(&supply.join("type")).unwrap_or_default();
        match kind.as_str() {
            "Mains" | "USB" => ac |= read_number(&supply.join("online")) == Some(1),
            "Battery" => {
                if read_trimmed(&supply.join("scope")).as_deref() == Some("Device") {
                    continue;
                }
                let level = [("energy_now", "energy_full"), ("charge_now", "charge_full")]
                    .iter()
                    .find_map(|(n, f)| {
                        let n = read_number(&supply.join(n))?;
                        let f = read_number(&supply.join(f))?;
                        (f > 0).then_some((n.clamp(0, f), f))
                    })
                    .or_else(|| {
                        read_number(&supply.join("capacity")).map(|c| (c.clamp(0, 100), 100))
                    });
                let Some((n, f)) = level else { continue };
                batteries += 1;
                now += n;
                full += f;
                discharging |=
                    read_trimmed(&supply.join("status")).as_deref() == Some("Discharging");
            }
            _ => {}
        }
    }
    PowerState {
        on_battery: discharging && !ac,
        battery_pct: (batteries > 0 && full > 0)
            .then(|| ((now * 100 + full / 2) / full).clamp(0, 100) as u8),
        saver: false,
    }
}

/// `root/class/thermal/thermal_zone*`: each zone's temperature against its trip points (all in
/// millidegrees): at or above `critical` is Critical; at or above `hot` or `passive` Serious;
/// within 5 °C below `passive` Fair. The hottest state of any zone.
fn read_thermal(root: &Path) -> ThermalState {
    let mut state = ThermalState::Nominal;
    for zone in class_entries(&root.join("class/thermal")) {
        let is_zone = zone
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("thermal_zone"));
        if !is_zone {
            continue;
        }
        let Some(temp) = read_number(&zone.join("temp")) else {
            continue;
        };
        let mut trips: Vec<(String, i64)> = Vec::new();
        for n in 0..64 {
            let Some(kind) = read_trimmed(&zone.join(format!("trip_point_{n}_type"))) else {
                break;
            };
            if let Some(at) =
                read_number(&zone.join(format!("trip_point_{n}_temp"))).filter(|at| *at > 0)
            {
                trips.push((kind, at));
            }
        }
        let lowest = |kind: &str| {
            trips
                .iter()
                .filter(|(k, _)| k == kind)
                .map(|(_, at)| *at)
                .min()
        };
        let zone_state = if lowest("critical").is_some_and(|at| temp >= at) {
            ThermalState::Critical
        } else if ["hot", "passive"]
            .iter()
            .any(|kind| lowest(kind).is_some_and(|at| temp >= at))
        {
            ThermalState::Serious
        } else if lowest("passive").is_some_and(|at| temp >= at - 5000) {
            ThermalState::Fair
        } else {
            ThermalState::Nominal
        };
        state = state.max(zone_state);
    }
    state
}

/// A `SYSTEM_POWER_STATUS`' fields as a [`PowerState`]: `ac_line` 0 is battery (1 mains, 255
/// unknown); `battery_flag` bit 128 is no battery; `percent` 255 is unknown; `status_flag` bit 1
/// is the battery saver.
pub fn decode_power_status(
    ac_line: u8,
    battery_flag: u8,
    percent: u8,
    status_flag: u8,
) -> PowerState {
    let no_battery = battery_flag != 255 && battery_flag & 128 != 0;
    PowerState {
        on_battery: ac_line == 0,
        battery_pct: (percent != 255 && !no_battery).then_some(percent.min(100)),
        saver: status_flag & 1 != 0,
    }
}

#[cfg(windows)]
fn windows_power() -> PowerState {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: SYSTEM_POWER_STATUS is plain data, so all-zero is a valid value, and
    // GetSystemPowerStatus only writes the struct it is given, which lives on this stack frame
    // for the call. A zero return means it failed and the defaults stand.
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: as above: a valid pointer to a properly aligned, writable SYSTEM_POWER_STATUS.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return PowerState::default();
    }
    decode_power_status(
        status.ACLineStatus,
        status.BatteryFlag,
        status.BatteryLifePercent,
        status.SystemStatusFlag,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_power_status_decodes() {
        let battery = decode_power_status(0, 0, 42, 0);
        assert_eq!(
            battery,
            PowerState {
                on_battery: true,
                battery_pct: Some(42),
                saver: false
            }
        );
        let mains = decode_power_status(1, 8, 100, 1);
        assert!(!mains.on_battery && mains.saver);
        assert_eq!(mains.battery_pct, Some(100));
        let unknown = decode_power_status(255, 255, 255, 0);
        assert!(!unknown.on_battery);
        assert_eq!(unknown.battery_pct, None);
        // A desktop: no system battery.
        assert_eq!(decode_power_status(1, 128, 100, 0).battery_pct, None);
    }

    #[test]
    fn power_poll_s_reads_and_clamps() {
        let mut values = Values::default();
        assert_eq!(power_poll_s(&values), POWER_POLL_S_DEFAULT);
        values.set("plat.power_poll_s", SettingValue::Int(12));
        assert_eq!(power_poll_s(&values), 12);
        values.set("plat.power_poll_s", SettingValue::Int(0));
        assert_eq!(power_poll_s(&values), 1);
        values.set("plat.power_poll_s", SettingValue::Int(600));
        assert_eq!(power_poll_s(&values), 60);
    }
}
