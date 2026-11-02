//! The login integration (ONLN-02): the SDK over ONLN-11's `GrpcWebTransport` against the real
//! accounts service, served by tonic with gRPC-Web on `127.0.0.1:0`, and the accounts contract
//! suite run through that path. The service runs on a runtime this test owns, on its own thread;
//! the SDK polls on the test thread and nothing sleeps. The server's clock is a `ManualClock`.
#![cfg(feature = "tools")]
#![allow(clippy::disallowed_methods)]

mod common;

use std::net::{SocketAddr, TcpListener};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Instant;

use common::START_MS;
use euc_online::contract::{self, Harness};
use euc_online::dev::{sign_in_token, DevKey};
use euc_online::{
    grpc_web, GrpcWebConnector, GrpcWebDriver, GrpcWebEndpoint, GrpcWebTransport, OnlineClient,
    PlatformToken,
};
use euc_online_svc::{serve_grpc, DevAuth, ManualClock, MemoryStore, Platforms};

/// The accounts service on loopback until the value is dropped.
struct Service {
    addr: SocketAddr,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Service {
    fn start(key: &DevKey) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let platforms = Platforms::new().with(Arc::new(DevAuth::new(key.clone())));
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            let rt = common::runtime();
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let shutdown = async move {
                    let _ = tokio::task::spawn_blocking(move || stopped.recv()).await;
                };
                serve_grpc(
                    listener,
                    Arc::new(MemoryStore::new()),
                    Arc::new(ManualClock::at_ms(START_MS)),
                    platforms,
                    shutdown,
                )
                .await
                .unwrap();
            });
        });
        Self {
            addr,
            stop: Some(stop),
            thread: Some(thread),
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The contract's harness over the real path: each client has its own transport, driven and
/// connected on the test thread.
struct Real {
    service: Service,
    key: DevKey,
    other: DevKey,
    io: Vec<(GrpcWebDriver, GrpcWebConnector)>,
}

impl Harness for Real {
    type Transport = GrpcWebTransport;

    fn client(&mut self) -> OnlineClient<GrpcWebTransport> {
        let endpoint = GrpcWebEndpoint::plain_loopback("127.0.0.1", self.service.addr.port());
        let (front, driver, connector) = grpc_web(endpoint).unwrap();
        self.io.push((driver, connector));
        OnlineClient::new(front)
    }

    fn token(&mut self, name: &str) -> PlatformToken {
        PlatformToken {
            platform: "dev".into(),
            token: sign_in_token(&self.key, name, START_MS / 1000 + 60).unwrap(),
        }
    }

    fn foreign_token(&mut self, name: &str) -> Option<PlatformToken> {
        Some(PlatformToken {
            platform: "dev".into(),
            token: sign_in_token(&self.other, name, START_MS / 1000 + 60).unwrap(),
        })
    }

    fn pump(&mut self, _client: &mut OnlineClient<GrpcWebTransport>) {
        for (driver, connector) in &mut self.io {
            connector.connect(Instant::now());
            driver.drive(Instant::now());
        }
    }
}

fn real() -> Real {
    let key = DevKey::generate().unwrap();
    Real {
        service: Service::start(&key),
        key,
        other: DevKey::generate().unwrap(),
        io: Vec::new(),
    }
}

#[test]
fn login_through_the_sdk_and_grpc_web() {
    let mut h = real();
    let mut client = h.client();
    let token = h.token("integration-player");
    let call = client.login(token).unwrap();
    let profile = contract::wait(&mut h, &mut client, call).unwrap();
    assert_eq!(profile.name, "integration-player");
    assert!(client.is_logged_in());
    assert_eq!(client.account(), Some(profile.account));
    assert_ne!(client.telemetry_id().map(|id| id.0), Some(0));
    assert!(client.telemetry_id().is_some());
    let call = client.get_profile().unwrap();
    assert_eq!(contract::wait(&mut h, &mut client, call).unwrap(), profile);
}

#[test]
fn the_contract_holds_against_the_service() {
    let mut h = real();
    contract::run_all(&mut h);
}
