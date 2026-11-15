//! The services binary's TLS arguments (ONLN-18, C8): both files or neither, and a plain gRPC
//! port only on loopback.

use std::process::Command;

fn run(args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_online-accounts"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn one_tls_flag_without_the_other_is_refused() {
    for args in [
        ["--tls-cert", "/nonexistent/tls.crt"],
        ["--tls-key", "/nonexistent/tls.key"],
    ] {
        let (code, err) = run(&args);
        assert_eq!(code, Some(1), "{err}");
        assert!(
            err.contains("--tls-cert and --tls-key go together"),
            "{err}"
        );
    }
}

#[test]
fn a_plain_grpc_port_off_loopback_is_refused() {
    let (code, err) = run(&["--listen", "0.0.0.0:0", "--health", "127.0.0.1:0"]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("plain gRPC listens only on loopback"), "{err}");
}

#[test]
fn a_missing_tls_file_stops_the_service() {
    let (code, err) = run(&[
        "--listen",
        "0.0.0.0:0",
        "--health",
        "127.0.0.1:0",
        "--tls-cert",
        "/nonexistent/tls.crt",
        "--tls-key",
        "/nonexistent/tls.key",
    ]);
    assert_eq!(code, Some(1), "{err}");
    assert!(err.contains("tls file /nonexistent/tls.crt"), "{err}");
}
