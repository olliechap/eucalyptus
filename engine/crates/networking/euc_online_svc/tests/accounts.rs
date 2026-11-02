//! The accounts handlers over the store, with or without dev sign-in: the error mapping, the
//! caps and the refusals that need no SDK.

mod common;

use std::sync::Arc;

use common::*;
use euc_online::{wire, AccountId, PROFILE_BYTES_MAX};
use euc_online_svc::store::AccountStore;
use euc_online_svc::wire::accounts_server::Accounts;
use euc_online_svc::{AuthInterceptor, PlatformIdentity, Platforms};
use tonic::service::Interceptor;
use tonic::{Code, Request};

fn signed_in(setup: &Setup, name: &str) -> (AccountId, [u8; 32]) {
    let login = setup
        .store
        .login(
            &PlatformIdentity {
                platform: "dev".into(),
                platform_account: name.into(),
            },
            START_MS / 1000,
        )
        .unwrap();
    (login.profile.account, login.auth_token)
}

#[test]
fn stale_revision_is_aborted_and_oversized_bytes_are_resource_exhausted() {
    let setup = setup(Platforms::new());
    let (account, _) = signed_in(&setup, "bytes");
    let rt = runtime();
    let put = |data: Vec<u8>, expected_revision: u64| {
        rt.block_on(setup.service.put_profile_bytes(as_caller(
            account,
            wire::PutProfileBytesRequest {
                data,
                expected_revision,
            },
        )))
    };
    let first = put(b"a".to_vec(), 0)
        .unwrap()
        .into_inner()
        .profile_bytes
        .unwrap();
    assert_eq!(first.revision, 1);
    assert_eq!(first.stamp_ms, START_MS);
    assert!(first.data.is_empty());
    assert_eq!(put(b"b".to_vec(), 0).unwrap_err().code(), Code::Aborted);
    assert_eq!(put(b"b".to_vec(), 2).unwrap_err().code(), Code::Aborted);
    // Past the SDK's own check: the service refuses it again.
    let err = put(vec![0; PROFILE_BYTES_MAX + 1], 1).unwrap_err();
    assert_eq!(err.code(), Code::ResourceExhausted);
    setup.clock.advance_s(5);
    let second = put(vec![1; PROFILE_BYTES_MAX], 1)
        .unwrap()
        .into_inner()
        .profile_bytes
        .unwrap();
    assert_eq!((second.revision, second.stamp_ms), (2, START_MS + 5000));
}

#[test]
fn delete_needs_own_account_confirmation() {
    let setup = setup(Platforms::new());
    let (account, token) = signed_in(&setup, "delete-me");
    let rt = runtime();
    let delete = |confirm: Vec<u8>| {
        rt.block_on(setup.service.delete_account(as_caller(
            account,
            wire::DeleteAccountRequest {
                confirm_account: confirm,
            },
        )))
    };
    for confirm in [
        Vec::new(),
        vec![0; 15],
        euc_online::id128_to_wire(account.0 ^ 1),
    ] {
        assert_eq!(delete(confirm).unwrap_err().code(), Code::InvalidArgument);
    }
    delete(euc_online::id128_to_wire(account.0)).unwrap();
    // Every call after a delete is Unauthenticated, through the interceptor and in the store.
    let mut interceptor = AuthInterceptor::new(setup.store.clone(), Arc::new(setup.clock.clone()));
    let mut request = Request::new(());
    let hex: String = token.iter().map(|b| format!("{b:02x}")).collect();
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {hex}").parse().unwrap());
    assert_eq!(
        interceptor.call(request).unwrap_err().code(),
        Code::Unauthenticated
    );
    let err = rt
        .block_on(
            setup
                .service
                .get_profile(as_caller(account, wire::GetProfileRequest {})),
        )
        .unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated);
    let err = rt
        .block_on(setup.service.put_profile_bytes(as_caller(
            account,
            wire::PutProfileBytesRequest {
                data: b"back".to_vec(),
                expected_revision: 0,
            },
        )))
        .unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated);
}

#[test]
fn the_interceptor_authenticates_and_strips_the_token() {
    let setup = setup(Platforms::new());
    let (account, token) = signed_in(&setup, "intercept");
    let mut interceptor = AuthInterceptor::new(setup.store.clone(), Arc::new(setup.clock.clone()));
    let hex: String = token.iter().map(|b| format!("{b:02x}")).collect();
    let mut request = Request::new(());
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {hex}").parse().unwrap());
    let request = interceptor.call(request).unwrap();
    assert!(request.metadata().get("authorization").is_none());
    assert!(!format!("{request:?}").contains(&hex));
    assert_eq!(
        request
            .extensions()
            .get::<euc_online_svc::service::Caller>()
            .unwrap()
            .0,
        account
    );
    // No header: on, unauthenticated, and only Login accepts that.
    let request = interceptor.call(Request::new(())).unwrap();
    assert!(request
        .extensions()
        .get::<euc_online_svc::service::Caller>()
        .is_none());
    let err = runtime()
        .block_on(
            setup
                .service
                .get_profile(Request::new(wire::GetProfileRequest {})),
        )
        .unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated);
    // A malformed or unknown token, and an expired one, are refused with the same message.
    let mut messages = Vec::new();
    for value in [
        "Bearer xyz".to_string(),
        format!("Bearer {}", "00".repeat(32)),
        format!("Basic {hex}"),
    ] {
        let mut request = Request::new(());
        request
            .metadata_mut()
            .insert("authorization", value.parse().unwrap());
        let status = interceptor.call(request).unwrap_err();
        assert_eq!(status.code(), Code::Unauthenticated);
        messages.push(status.message().to_string());
    }
    setup
        .clock
        .advance_s(euc_online_svc::store::AUTH_TOKEN_LIFE_S);
    let mut request = Request::new(());
    request
        .metadata_mut()
        .insert("authorization", format!("Bearer {hex}").parse().unwrap());
    let status = interceptor.call(request).unwrap_err();
    assert_eq!(status.code(), Code::Unauthenticated);
    messages.push(status.message().to_string());
    assert!(messages.iter().all(|m| *m == messages[0]), "{messages:?}");
}

#[test]
fn export_holds_the_account_and_the_status_messages_hold_nothing() {
    let setup = setup(Platforms::new());
    let (account, _) = signed_in(&setup, "export-me");
    let rt = runtime();
    rt.block_on(setup.service.put_profile_bytes(as_caller(
        account,
        wire::PutProfileBytesRequest {
            data: b"doc".to_vec(),
            expected_revision: 0,
        },
    )))
    .unwrap();
    let export = rt
        .block_on(
            setup
                .service
                .export_account(as_caller(account, wire::ExportAccountRequest {})),
        )
        .unwrap()
        .into_inner();
    assert_eq!(export.profile.unwrap().name, "export-me");
    assert_eq!(export.profile_bytes.unwrap().data, b"doc");
    assert_ne!(export.telemetry_id, 0);
    let unknown = login_code(&setup, "nope", b"export-me".to_vec());
    assert_eq!(unknown.0, Code::InvalidArgument);
    assert!(!unknown.1.contains("export-me"));
}
