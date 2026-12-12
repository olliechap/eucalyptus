//! The ONLN-26 sign-in from the page (VER-34): `FetchTransport` to `online-accounts` on
//! loopback, a dev sign-in token the host minted for this page, then the caller's profile. The
//! host keeps the per-user dev key; the page holds only the token. The outcome is
//! `globalThis.eucSignIn`, as JSON, for the child to read.

use std::task::Poll;

use euc_online::grpc_web::FetchEndpoint;
use euc_online::{Call, FetchTransport, OnlineClient, OnlineError, PlatformToken, PlayerProfile};
use serde_json::{json, Value};

/// Where the sign-in is.
enum Stage {
    Login(Call<PlayerProfile>),
    Profile {
        login_name: String,
        call: Call<PlayerProfile>,
    },
}

pub struct SignIn {
    client: OnlineClient<FetchTransport>,
    stage: Stage,
}

/// The outcome the child judges: `{"ok": true, "name", "profile_name"}`, or `{"ok": false,
/// "error"}` with the error the SDK gave (a CORS refusal is `fetch failed`).
fn refused(err: &OnlineError) -> Value {
    json!({ "ok": false, "error": err.to_string() })
}

impl SignIn {
    /// Starts the login: `services` is the services' loopback port, `token` the dev token.
    pub fn start(services: u16, token: Vec<u8>) -> Result<Self, Value> {
        let endpoint =
            FetchEndpoint::plain_loopback("127.0.0.1", services).map_err(|e| refused(&e))?;
        let transport = FetchTransport::new(endpoint).map_err(|e| refused(&e))?;
        let mut client = OnlineClient::new(transport);
        let call = client
            .login(PlatformToken {
                platform: "dev".into(),
                token,
            })
            .map_err(|e| refused(&e))?;
        Ok(Self {
            client,
            stage: Stage::Login(call),
        })
    }

    /// Polls the sign-in: the outcome once it has one.
    pub fn poll(&mut self) -> Option<Value> {
        match &mut self.stage {
            Stage::Login(call) => match self.client.poll(call) {
                Poll::Pending => None,
                Poll::Ready(Err(err)) => Some(refused(&err)),
                Poll::Ready(Ok(profile)) => match self.client.get_profile() {
                    Ok(call) => {
                        self.stage = Stage::Profile {
                            login_name: profile.name,
                            call,
                        };
                        None
                    }
                    Err(err) => Some(refused(&err)),
                },
            },
            Stage::Profile { login_name, call } => match self.client.poll(call) {
                Poll::Pending => None,
                Poll::Ready(Err(err)) => Some(refused(&err)),
                Poll::Ready(Ok(profile)) => Some(json!({
                    "ok": true,
                    "name": login_name,
                    "profile_name": profile.name,
                })),
            },
        }
    }
}

/// `signin=<port>.<token hex>` from the fragment.
pub fn parse(text: &str) -> Option<(u16, Vec<u8>)> {
    let (port, token) = text.split_once('.')?;
    Some((port.parse().ok()?, euc_verify_scenes::udp::unhex(token)?))
}
