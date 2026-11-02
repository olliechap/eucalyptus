//! Dev sign-in (the `tools` feature): token refusals, the key file and the loopback rule.
#![cfg(feature = "tools")]

mod common;

use std::net::SocketAddr;
use std::sync::Arc;

use common::*;
use euc_online::dev::{sign_in_token, DevKey, DEV_TOKEN_MAX_LIFE_S};
use euc_online::wire;
use euc_online_svc::wire::accounts_server::Accounts;
use euc_online_svc::{check_dev_binds, DevAuth, Platforms, ServeError};
use tonic::{Code, Request};

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-onln02-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn dev_platforms(key: &DevKey) -> Platforms {
    Platforms::new().with(Arc::new(DevAuth::new(key.clone())))
}

#[test]
fn dev_token_refusals() {
    let key = DevKey::generate().unwrap();
    let other = DevKey::generate().unwrap();
    let setup = setup(dev_platforms(&key));
    let now = START_MS / 1000;
    let good = sign_in_token(&key, "dev-player", now + 60).unwrap();
    let rt = runtime();
    let ok = rt
        .block_on(setup.service.login(Request::new(wire::LoginRequest {
            platform: "dev".into(),
            token: good.clone(),
        })))
        .unwrap()
        .into_inner();
    assert_eq!(ok.profile.unwrap().name, "dev-player");
    assert_ne!(ok.telemetry_id, 0);

    let mut wrong_version = good.clone();
    wrong_version[0] = 2;
    let mut bad_tag = good.clone();
    *bad_tag.last_mut().unwrap() ^= 1;
    let mut bad_char = good.clone();
    bad_char[2] = b' ';
    let refused = [
        Vec::new(),
        wrong_version,
        good[..good.len() - 1].to_vec(),
        bad_tag,
        bad_char,
        sign_in_token(&key, "dev-player", now - 1).unwrap(),
        sign_in_token(&key, "dev-player", now + DEV_TOKEN_MAX_LIFE_S + 1).unwrap(),
        sign_in_token(&other, "dev-player", now + 60).unwrap(),
    ];
    let answers: Vec<(Code, String)> = refused
        .into_iter()
        .map(|token| login_code(&setup, "dev", token))
        .collect();
    for (code, message) in &answers {
        assert_eq!(*code, Code::Unauthenticated);
        assert_eq!(message, "sign-in refused");
    }
    // A known platform that is off says the same.
    assert_eq!(
        login_code(&setup, "steam", b"ticket".to_vec()),
        (Code::Unauthenticated, "sign-in refused".to_string())
    );
}

#[test]
fn dev_auth_refuses_non_loopback() {
    let key = DevKey::generate().unwrap();
    let platforms = dev_platforms(&key);
    let local: SocketAddr = "127.0.0.1:1".parse().unwrap();
    check_dev_binds(&platforms, &[local, "[::1]:2".parse().unwrap()]).unwrap();
    for bad in ["0.0.0.0:1", "[::]:1", "10.0.0.2:1"] {
        let bad: SocketAddr = bad.parse().unwrap();
        assert!(matches!(
            check_dev_binds(&platforms, &[local, bad]),
            Err(ServeError::DevNotLoopback(a)) if a == bad
        ));
    }
    // Without dev sign-in any address is fine.
    check_dev_binds(&Platforms::new(), &["0.0.0.0:1".parse().unwrap()]).unwrap();
}

#[cfg(unix)]
#[test]
fn key_file_created_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("key-private");
    let path = dir.join("nested").join("dev.key");
    let key = DevKey::create(&path).unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert_eq!(meta.len(), 32);
    // It reads back as the same key, and creating over it is refused.
    let token = sign_in_token(&key, "k", 10).unwrap();
    let read = DevKey::read(&path).unwrap();
    assert_eq!(
        euc_online::dev::verify_sign_in_token(&read, &token, 5).unwrap(),
        "k"
    );
    assert!(DevKey::create(&path).is_err());
    assert!(DevKey::read_or_create(&path).is_ok());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn key_file_readable_by_others_refused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("key-open");
    let path = dir.join("dev.key");
    DevKey::create(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(DevKey::read(&path).is_err());
    // A symlink to a private key is refused too, as is a key of the wrong length.
    let real = dir.join("real.key");
    DevKey::create(&real).unwrap();
    let link = dir.join("link.key");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(DevKey::read(&link).is_err());
    let short = dir.join("short.key");
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&short)
            .unwrap();
        f.write_all(&[1; 31]).unwrap();
    }
    assert!(DevKey::read(&short).is_err());
    let _ = std::fs::remove_dir_all(dir);
}
