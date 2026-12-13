//! The gateway raises a lowered open-file soft limit to what `max_ports` needs, and refuses to
//! start when the hard limit is below it (TRAN-43; reviews/tran43-design-ruling.md, call 1).
//!
//! Its own test binary with one test: rlimits are per process, and lowering the hard limit
//! cannot be undone.
#![cfg(unix)]

use std::net::{IpAddr, SocketAddr};

use euc_webtransport_gw::{Gateway, GatewayConfig, GatewayError};
use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};

fn config(max_ports: usize) -> GatewayConfig {
    GatewayConfig {
        bind: SocketAddr::from(([127, 0, 0, 1], 0)),
        server: SocketAddr::from(([127, 0, 0, 1], 40_123)),
        relay_source: IpAddr::from([127, 0, 0, 13]),
        origins: vec!["https://play.example".into()],
        max_ports,
        ..GatewayConfig::default()
    }
}

fn set(soft: u64, hard: Option<u64>) {
    setrlimit(
        Resource::Nofile,
        Rlimit {
            current: Some(soft),
            maximum: hard,
        },
    )
    .unwrap();
}

#[test]
fn a_lowered_soft_limit_is_raised_and_a_low_hard_limit_refuses() {
    let dev = euc_tls::webtransport_dev_certificate(&["localhost"]).unwrap();
    let tls =
        euc_tls::QuicServerTls::from_pem(dev.cert_pem.as_bytes(), dev.key_pem.as_bytes(), &[b"h3"])
            .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _inside = runtime.enter();
    let start = getrlimit(Resource::Nofile);
    // Fails rather than skips on a host whose hard limit cannot hold the raise.
    assert!(
        start.maximum.is_none_or(|hard| hard >= 576),
        "this test needs a hard open-file limit of at least 576, not {start:?}"
    );

    // 1. A soft limit of 256 and max_ports 512: the bind raises it to 512 + 64.
    set(256, start.maximum);
    let gateway = Gateway::bind(config(512), &tls).unwrap();
    assert_eq!(getrlimit(Resource::Nofile).current, Some(576));
    assert_eq!(getrlimit(Resource::Nofile).maximum, start.maximum);
    drop(gateway);

    // 2. A hard limit of 300: the soft limit is raised to 300 at most, and the bind is refused
    // with a message that names the hard limit.
    set(256, Some(300));
    let err = match Gateway::bind(config(512), &tls) {
        Err(GatewayError::Config(err)) => err,
        Err(other) => panic!("refused for another reason: {other}"),
        Ok(_) => panic!("a hard limit of 300 cannot hold 512 ports"),
    };
    assert!(err.contains("hard limit is 300"), "{err}");
    assert!(err.contains("(576)"), "{err}");
    assert_eq!(getrlimit(Resource::Nofile).current, Some(300));
}
