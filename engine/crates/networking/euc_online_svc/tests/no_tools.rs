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
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_online-accounts"));
    command.args(["--listen", "127.0.0.1:0", "--health", "127.0.0.1:0"]);
    let out = refused_output(command);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--token-key-file"), "{err}");
}

/// Without `tools` the only fleet is the static one: `--fleet` refuses to start (ONLN-05, R2.2).
#[test]
fn the_agones_fleet_needs_tools() {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_online-accounts"));
    command.args([
        "--listen",
        "127.0.0.1:0",
        "--health",
        "127.0.0.1:0",
        "--fleet",
        "agones",
    ]);
    let out = refused_output(command);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("--fleet agones needs a build with the tools feature"),
        "{err}"
    );
}

/// `--fleet agones-in-cluster` is the deployment mode, so it exists without `tools` (ONLN-18):
/// it takes no `--fleet-api`, and refuses an API address that is a name or absent (C11, C15).
#[test]
fn the_in_cluster_fleet_exists_without_tools_and_takes_no_url() {
    let image = "ab".repeat(32);
    let run = |host: Option<&str>, extra: &[&str]| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_online-accounts"));
        command.env_remove("KUBERNETES_SERVICE_HOST");
        command.env_remove("KUBERNETES_SERVICE_PORT");
        if let Some(host) = host {
            command.env("KUBERNETES_SERVICE_HOST", host);
            command.env("KUBERNETES_SERVICE_PORT", "443");
        }
        command.args([
            "--listen",
            "127.0.0.1:0",
            "--health",
            "127.0.0.1:0",
            "--fleet",
            "agones-in-cluster",
            "--fleet-name",
            "euc-fleet",
            "--fleet-image",
            &image,
        ]);
        command.args(extra);
        let out = refused_output(command);
        assert!(!out.status.success());
        String::from_utf8_lossy(&out.stderr).to_string()
    };
    let err = run(Some("10.96.0.1"), &["--fleet-api", "http://127.0.0.1:8001"]);
    assert!(err.contains("takes no --fleet-api"), "{err}");
    for host in [None, Some("kubernetes.default.svc"), Some("fe80::1%eth0")] {
        let err = run(host, &[]);
        assert!(
            err.contains("KUBERNETES_SERVICE_HOST must be an IP address"),
            "{host:?}: {err}"
        );
    }
    // A good address gets as far as the CA, which is not in this test's file system.
    let err = run(Some("10.96.0.1"), &[]);
    assert!(err.contains("the cluster CA could not be read"), "{err}");
}

/// Runs `command` to completion, killing it and failing if it has not exited within 30 s: a
/// binary that should refuse to start but serves instead must fail the test, not hang it.
fn refused_output(mut command: std::process::Command) -> std::process::Output {
    use std::io::Read;
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // 600 polls 50 ms apart: about 30 s.
    let mut polls = 0;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        polls += 1;
        if polls > 600 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the binary did not refuse within 30 s; was it built with the tools feature?");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut stdout)
        .unwrap();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut stderr)
        .unwrap();
    std::process::Output {
        status,
        stdout,
        stderr,
    }
}
