//! Fleet regions (ONLN-15): the configured table, the `--region` argument, the check against
//! `online.fleet_regions`, and the client's pick from its settings.

use std::net::SocketAddr;

use euc_online::beacon::{PingVector, RegionPing};
use euc_online::*;

fn region(id: &str, port: u16) -> Region {
    Region {
        id: RegionId(id.into()),
        beacon: SocketAddr::from(([10, 0, 0, 1], port)),
    }
}

#[test]
fn a_region_argument_is_an_id_and_an_address() {
    assert_eq!(
        Region::parse("eu-west-1=10.0.0.1:7000").unwrap(),
        region("eu-west-1", 7000)
    );
    assert!(Region::parse("eu=[2001:db8::1]:7000").is_ok());
    for bad in [
        "",
        "eu",
        "=10.0.0.1:7000",
        "EU=10.0.0.1:7000",
        "eu west=10.0.0.1:7000",
        "eu=beacon.example.com:7000",
        "eu=10.0.0.1",
        "eu=10.0.0.1:70000",
    ] {
        assert!(Region::parse(bad).is_err(), "{bad}");
    }
    assert!(valid_region_id(&"a".repeat(REGION_ID_MAX)));
    assert!(!valid_region_id(&"a".repeat(REGION_ID_MAX + 1)));
    assert_eq!(REGION_ID_MAX, 16);
    for bad in ["-eu", "germanywestcentral", ""] {
        assert!(!valid_region_id(bad), "{bad}");
    }
    assert!(valid_region_id("0-eu-west"));
}

#[test]
fn a_table_is_never_empty_and_lists_each_region_once() {
    assert!(RegionTable::new(Vec::new()).is_err());
    assert!(RegionTable::new(vec![region("a", 1), region("a", 2)]).is_err());
    assert!(RegionTable::new(vec![region("A", 1)]).is_err());
    let many = (0..=MAX_REGIONS)
        .map(|i| region(&format!("r{i}"), 1))
        .collect();
    assert!(RegionTable::new(many).is_err());
    let table = RegionTable::new(vec![region("b", 1), region("a", 2)]).unwrap();
    // The configured order, never sorted: the first is the default.
    assert_eq!(table.first(), &RegionId("b".into()));
    assert_eq!(table.pick("").unwrap(), RegionId("b".into()));
    assert_eq!(table.pick("a").unwrap(), RegionId("a".into()));
    for unknown in ["c", "B", " a", "a "] {
        assert_eq!(
            table.pick(unknown),
            Err((StatusCode::InvalidArgument, UNKNOWN_REGION)),
            "{unknown:?}"
        );
    }
}

#[test]
fn configured_regions_are_checked_against_the_fleet_regions_setting() {
    let table = RegionTable::new(vec![region("eu", 1), region("us", 2)]).unwrap();
    // Empty until the project has a fleet: anything goes.
    assert!(table.check_fleet_regions("").is_ok());
    assert!(table.check_fleet_regions(" , ").is_ok());
    assert!(table.check_fleet_regions("us, eu, ap").is_ok());
    let err = table.check_fleet_regions("eu, ap").unwrap_err();
    assert!(
        err.contains("`us`") && err.contains("online.fleet_regions"),
        "{err}"
    );
}

fn pings(samples: &[(&str, Option<u64>)]) -> PingVector {
    PingVector {
        regions: samples
            .iter()
            .map(|(id, rtt)| RegionPing {
                region: RegionId((*id).into()),
                beacon: SocketAddr::from(([10, 0, 0, 1], 7000)),
                median_us: rtt.map(|ms| ms * 1000),
                answered: if rtt.is_some() { 5 } else { 0 },
            })
            .collect(),
    }
}

#[test]
fn the_client_picks_from_its_settings() {
    let settings = |region: &'static str, max: i64| {
        RegionChoice::from_settings(
            move |key| (key == "online.region").then(|| region.to_string()),
            move |key| (key == "online.max_rtt_ms").then_some(max),
        )
    };
    let measured = pings(&[("eu", Some(40)), ("us", Some(120)), ("ap", None)]);
    // No preference: the lowest ping under the limit.
    assert_eq!(
        settings("", 150).pick(&measured),
        Some(RegionId("eu".into()))
    );
    // A preferred region is the only one picked: under the limit it wins, and over it, or
    // with no answer from its beacon, there is no region (ONLN-06's rule: the player asked
    // for that region, so the game says so and never moves them without asking).
    assert_eq!(
        settings("us", 150).pick(&measured),
        Some(RegionId("us".into()))
    );
    assert_eq!(settings("us", 100).pick(&measured), None);
    assert_eq!(settings("ap", 150).pick(&measured), None);
    assert_eq!(settings("", 30).pick(&measured), None);
    // Values outside the settings' ranges are as if unset.
    let odd = settings("Not A Region", 5);
    assert_eq!(
        odd,
        RegionChoice {
            preferred: None,
            max_rtt_ms: RegionChoice::DEFAULT_MAX_RTT_MS,
        }
    );
    assert_eq!(
        RegionChoice::from_settings(|_| None, |_| None),
        RegionChoice {
            preferred: None,
            max_rtt_ms: 150,
        }
    );
}

#[test]
fn a_host_with_no_table_lists_nothing_and_accepts_its_one_region() {
    let host = SessionHost::new(
        1,
        euc_transport::Key::derive("region test", b"token"),
        JoinKey::from_bytes(euc_online::join::JOIN_KEY_ID, [1; 32]),
        SocketAddr::from(([127, 0, 0, 1], 40_000)),
        RegionId("local".into()),
        30,
        10,
    );
    assert!(host.list_regions().regions.is_empty());
    assert_eq!(host.pick_region("").unwrap(), RegionId("local".into()));
    assert_eq!(host.pick_region("local").unwrap(), RegionId("local".into()));
    assert_eq!(host.pick_region("eu"), Err(SessionError::UnknownRegion));
    let host = host.with_regions(RegionTable::new(vec![region("eu", 1), region("us", 2)]).unwrap());
    assert_eq!(host.region, RegionId("eu".into()));
    assert_eq!(host.list_regions().regions.len(), 2);
    assert_eq!(host.pick_region("local"), Err(SessionError::UnknownRegion));
}
