//! Shared set-up for the service tests: a service over a fresh store and a manual clock, and
//! calls straight into the handlers with the caller the interceptor would have found.

#![allow(dead_code)]

pub mod fake_api;

use std::sync::Arc;

use euc_online::{wire, AccountId};
use euc_online_svc::service::Caller;
use euc_online_svc::wire::accounts_server::Accounts;
use euc_online_svc::{AccountsService, ManualClock, MemoryStore, Platforms};
use tonic::{Code, Request};

pub const START_MS: u64 = 1_700_000_000_000;

pub struct Setup {
    pub store: Arc<MemoryStore>,
    pub clock: ManualClock,
    pub service: AccountsService,
}

pub fn setup(platforms: Platforms) -> Setup {
    let store = Arc::new(MemoryStore::new());
    let clock = ManualClock::at_ms(START_MS);
    let service = AccountsService::new(store.clone(), Arc::new(clock.clone()), platforms);
    Setup {
        store,
        clock,
        service,
    }
}

pub fn as_caller<T>(account: AccountId, message: T) -> Request<T> {
    let mut request = Request::new(message);
    request.extensions_mut().insert(Caller(account));
    request
}

pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

pub fn login_code(setup: &Setup, platform: &str, token: Vec<u8>) -> (Code, String) {
    let request = Request::new(wire::LoginRequest {
        platform: platform.into(),
        token,
    });
    let status = runtime()
        .block_on(setup.service.login(request))
        .expect_err("refused");
    (status.code(), status.message().to_string())
}
