//! `fleet_probe`: allocates or releases one game server through the in-cluster fleet, as the
//! services do, for ONLN-18's cluster test (reviews/onln18-plan-review.md, addendum D2 to D5).
//!
//! ```text
//! fleet_probe allocate <namespace> <fleet> <image sha256 hex> <region>
//! fleet_probe release  <namespace> <fleet> <image sha256 hex> <game server name>
//! ```
//!
//! It is an example, built without `tools` like the services' image, and it builds its fleet
//! through `AgonesFleet::in_cluster_from_env`, the one constructor `online-accounts` uses: the
//! API from `KUBERNETES_SERVICE_HOST` and `KUBERNETES_SERVICE_PORT`, the projected token and CA
//! under `/var/run/secrets/kubernetes.io/serviceaccount`. It calls only `Fleet::allocate` and
//! `Fleet::release`.
//!
//! `allocate` makes a random session id and a throwaway join key (never the services' master
//! key), and prints three lines: `server <name>`, `session <32 hex>` and `key-blake3 <64 hex>`,
//! a BLAKE3 commitment to the key's annotation hex, which the test compares with the
//! annotation it reads. The key itself is never printed. A refusal prints `fleet_probe: ` and
//! the fleet's fixed error text, and exits 1.

use std::time::Duration;

use euc_online::join::{SessionJoinKey, JOIN_KEY_BYTES, JOIN_KEY_ID};
use euc_online::{ImageDigest, RegionId, SessionId};
use euc_online_svc::fleet::{AgonesFleet, AllocationRequest, Fleet, FleetServer};

fn main() {
    if let Err(err) = run() {
        eprintln!("fleet_probe: {err}");
        std::process::exit(1);
    }
}

fn image(hex: &str) -> Result<ImageDigest, String> {
    let ok = hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !ok {
        return Err("the image is 64 lowercase hex characters".into());
    }
    let mut digest = [0u8; 32];
    for (i, d) in digest.iter_mut().enumerate() {
        *d = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(ImageDigest(digest))
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, namespace, fleet, digest, last] = args.as_slice() else {
        return Err(
            "usage: fleet_probe allocate|release <namespace> <fleet> <image> <region|name>".into(),
        );
    };
    let fleet =
        AgonesFleet::in_cluster_from_env(namespace, fleet, image(digest)?, Duration::from_secs(30))
            .map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    match mode.as_str() {
        "allocate" => {
            let mut id = [0u8; 16];
            let mut key = [0u8; JOIN_KEY_BYTES];
            // A probe's session id and join key are real randomness; there is no tick here.
            #[allow(clippy::disallowed_methods)]
            getrandom::fill(&mut id).map_err(|e| e.to_string())?;
            #[allow(clippy::disallowed_methods)]
            getrandom::fill(&mut key).map_err(|e| e.to_string())?;
            let session = SessionId(u128::from_be_bytes(id));
            let join_key = SessionJoinKey::from_bytes(JOIN_KEY_ID, session, key);
            let commitment = blake3::hash(join_key.annotation_hex().as_bytes());
            let request = AllocationRequest {
                session,
                region: RegionId(last.clone()),
                join_key,
            };
            let server = runtime
                .block_on(fleet.allocate(&request))
                .map_err(|e| e.to_string())?;
            println!("server {}", server.name);
            println!("session {:032x}", session.0);
            println!("key-blake3 {}", commitment.to_hex());
            Ok(())
        }
        "release" => {
            let server = FleetServer {
                name: last.clone(),
                endpoint: "0.0.0.0:0".parse().map_err(|_| "endpoint")?,
                image: image(digest)?,
                web_gateway: None,
            };
            runtime
                .block_on(fleet.release(&server))
                .map_err(|e| e.to_string())?;
            println!("released {}", server.name);
            Ok(())
        }
        _ => Err("the mode is allocate or release".into()),
    }
}
