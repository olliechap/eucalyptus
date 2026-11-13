//! The `online-beacon` process (ONLN-15): it answers pings, caps one source and keeps
//! answering another, and reads its caps from the game's saved settings.

use std::io::{BufRead, BufReader};
use std::net::{SocketAddr, UdpSocket};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use euc_online::beacon::{decode_beacon, encode_beacon, BeaconKind};

/// A beacon process on an OS-chosen loopback port, killed when dropped.
struct Beacon {
    child: Child,
    addr: SocketAddr,
    banner: String,
}

impl Beacon {
    fn start(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_online-beacon"))
            .args(["--listen", "127.0.0.1:0"])
            .args(args)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut banner = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut banner)
            .unwrap();
        let addr = banner
            .split("listening on ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .and_then(|a| a.parse().ok())
            .unwrap_or_else(|| panic!("no address in {banner:?}"));
        Self {
            child,
            addr,
            banner,
        }
    }
}

impl Drop for Beacon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Sends `pings` pings from `from` and counts the pongs that come back.
fn pongs(beacon: &Beacon, from: &str, pings: u64) -> usize {
    let socket = UdpSocket::bind(from).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    for nonce in 0..pings {
        socket
            .send_to(&encode_beacon(BeaconKind::Ping, nonce), beacon.addr)
            .unwrap();
    }
    let mut buf = [0u8; 64];
    let mut got = 0;
    while let Ok((n, from)) = socket.recv_from(&mut buf) {
        assert_eq!(from, beacon.addr);
        assert!(matches!(
            decode_beacon(&buf[..n]),
            Some((BeaconKind::Pong, nonce)) if nonce < pings
        ));
        got += 1;
    }
    got
}

#[test]
fn the_process_caps_one_source_and_still_answers_another() {
    let beacon = Beacon::start(&["--reply-rate", "1", "--reply-burst", "5"]);
    assert!(
        beacon.banner.contains("1 replies/s per source (burst 5)"),
        "{}",
        beacon.banner
    );
    // 200 pings from one source: its burst, and at most what a second refills.
    let loud = pongs(&beacon, "127.0.0.1:0", 200);
    assert!((5..=6).contains(&loud), "the loud source got {loud} pongs");
    // Another address on loopback is another source (every 127.x.y.z is local on Linux).
    #[cfg(target_os = "linux")]
    {
        let quiet = pongs(&beacon, "127.0.0.2:0", 5);
        assert_eq!(quiet, 5, "the quiet source lost pongs to the loud one");
    }
    // The loud source is still capped from another port.
    let again = pongs(&beacon, "127.0.0.1:0", 200);
    assert!(again <= 2, "a new port got {again} pongs");
}

#[test]
fn the_process_reads_its_caps_from_the_settings_file() {
    let dir = std::env::temp_dir().join(format!("euc_online_beacon_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("online-services.ron");
    std::fs::write(
        &file,
        "{\n    \"online.beacon_reply_rate\": 2,\n    \"online.beacon_reply_burst\": 3,\n}\n",
    )
    .unwrap();
    let beacon = Beacon::start(&["--settings", file.to_str().unwrap()]);
    assert!(
        beacon
            .banner
            .contains("2 replies/s per source (burst 3), 5000 replies/s in all"),
        "{}",
        beacon.banner
    );
    let got = pongs(&beacon, "127.0.0.1:0", 100);
    assert!((3..=4).contains(&got), "{got} pongs");
    // A flag overrides the file.
    let beacon = Beacon::start(&["--settings", file.to_str().unwrap(), "--reply-burst", "7"]);
    assert!(beacon.banner.contains("(burst 7)"), "{}", beacon.banner);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_missing_settings_file_or_a_bad_flag_stops_the_process() {
    for args in [
        &["--settings", "/nonexistent/online-services.ron"][..],
        &["--reply-rate", "0"],
        &["--global-rate", "2000000"],
        &["--listen", "beacon.example.com:7000"],
        &["--nope"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_online-beacon"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty());
    }
}
