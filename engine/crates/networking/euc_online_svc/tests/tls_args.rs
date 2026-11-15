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

/// #439 review F2: the binary installs its log subscriber before it loads the TLS pair, so the
/// loaded-certificate line, with the certificate's fingerprint, reaches stderr, and no key
/// does.
#[test]
fn the_binary_logs_the_loaded_certificate_and_no_key() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::OpenOptionsExt;
    let dir = std::env::temp_dir().join(format!("euc_tls_args_log_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap()
            .write_all(bytes)
            .unwrap();
        path.to_str().unwrap().to_string()
    };
    let ca = euc_tls::LocalCa::new("euc binary log test CA").unwrap();
    let leaf = ca.issue(&["127.0.0.1"]).unwrap();
    let cert = write("tls.crt", leaf.cert_pem.as_bytes());
    let key = write("tls.key", leaf.key_pem.as_bytes());
    let token_key = write("token-key", &[0x11; 32]);
    let join_key = write("join-key", &[0x22; 32]);
    let fingerprint = euc_tls::AsyncTlsServer::from_pem(
        leaf.cert_pem.as_bytes(),
        leaf.key_pem.as_bytes(),
        &[b"h2"],
    )
    .unwrap()
    .info()
    .fingerprint_hex();
    let mut child = Command::new(env!("CARGO_BIN_EXE_online-accounts"))
        .args([
            "--listen",
            "127.0.0.1:0",
            "--health",
            "127.0.0.1:0",
            "--tls-cert",
            &cert,
            "--tls-key",
            &key,
            "--token-key-file",
            &token_key,
            "--join-key-file",
            &join_key,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut log = String::new();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let mut line = String::new();
    while stderr.read_line(&mut line).unwrap() > 0 {
        log.push_str(&line);
        if line.contains("listening on") {
            break;
        }
        line.clear();
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&dir);
    let loaded = log
        .lines()
        .find(|l| l.contains("tls certificate loaded"))
        .unwrap_or_else(|| panic!("no loaded line in: {log}"));
    assert!(loaded.contains(" INFO "), "{loaded}");
    assert!(loaded.contains(&fingerprint), "{loaded}");
    assert!(!log.contains('\u{1b}'), "ANSI escapes: {log}");
    for secret in leaf
        .key_pem
        .lines()
        .filter(|l| !l.starts_with("-----") && l.len() >= 16)
    {
        assert!(!log.contains(secret), "a TLS key line is in the log");
    }
    assert!(!log.contains(&"11".repeat(32)) && !log.contains(&"22".repeat(32)));
}
