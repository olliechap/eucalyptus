//! A build without the `tools` feature has no dev sign-in at all.
#![cfg(not(feature = "tools"))]

mod common;

use common::*;
use euc_online_svc::Platforms;
use tonic::Code;

#[test]
fn dev_sign_in_refused_without_tools() {
    let setup = setup(Platforms::new());
    let (code, message) = login_code(&setup, "dev", b"anything".to_vec());
    assert_eq!(code, Code::Unauthenticated);
    assert_eq!(message, "sign-in refused");
    assert!(!Platforms::new().dev_on());
}

/// Without `tools` there are no dev session keys: the service refuses to start without both
/// key files, on loopback too (ONLN-04, Q5).
#[test]
fn dev_keys_need_tools_and_loopback() {
    let loopback = [std::net::SocketAddr::from(([127, 0, 0, 1], 50051))];
    let err = euc_online_svc::load_session_keys(&Default::default(), &loopback, || {
        Ok(std::env::temp_dir())
    })
    .unwrap_err();
    assert!(err.contains("--join-key-file"), "{err}");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_online-accounts"))
        .args(["--listen", "127.0.0.1:0", "--health", "127.0.0.1:0"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--token-key-file"), "{err}");
}
