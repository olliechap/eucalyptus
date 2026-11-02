//! Connect tokens, netcode.io style.
//!
//! Online services mint a token for a client: a public part the client reads (server
//! addresses, expiry, the two traffic keys) and a private part sealed with a key only the
//! backend and game servers hold. The client sends the private part in its connection request;
//! the server opens it, so no key exchange round trip is needed. Transport owns the format;
//! [`TokenMinter`] is how online services (and tests) make tokens.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::crypto::{xopen, xseal, Key, TAG_BYTES};
use crate::TransportError;

/// Bytes of the sealed private part.
pub const PRIVATE_TOKEN_BYTES: usize = 1024;
/// The most server addresses one token lists.
pub const MAX_SERVER_ADDRS: usize = 32;
/// Opaque bytes online services put in the token (a join token, for example).
pub const USER_DATA_BYTES: usize = 256;

const PRIVATE_PLAIN_BYTES: usize = PRIVATE_TOKEN_BYTES - TAG_BYTES;

/// The client's identity, from the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientId(pub u64);

/// The part of a token the client reads. It holds the traffic keys, so it travels to the client
/// over an encrypted channel and is never sent to the game server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectTokenPublic {
    pub protocol_id: u64,
    /// Unix seconds.
    pub created: u64,
    /// Unix seconds.
    pub expires: u64,
    pub nonce: [u8; 24],
    pub server_addrs: Vec<SocketAddr>,
    /// Seconds without packets before either side times the connection out.
    pub timeout_s: u16,
    pub client_to_server_key: Key,
    pub server_to_client_key: Key,
}

/// A connect token: the client's public part and the sealed private part it forwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectToken {
    pub public: ConnectTokenPublic,
    pub private_sealed: Box<[u8; PRIVATE_TOKEN_BYTES]>,
}

/// What a server learns from a token's private part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivateToken {
    pub protocol_id: u64,
    pub created: u64,
    pub expires: u64,
    pub client_id: ClientId,
    pub timeout_s: u16,
    pub client_to_server_key: Key,
    pub server_to_client_key: Key,
    pub user_data: Box<[u8; USER_DATA_BYTES]>,
    pub server_addrs: Vec<SocketAddr>,
}

/// Everything a minted token says.
#[derive(Clone, Debug)]
pub struct TokenParams {
    pub client_id: ClientId,
    pub server_addrs: Vec<SocketAddr>,
    /// Unix seconds.
    pub created: u64,
    /// Unix seconds; at most `net.token_expiry_s` after `created` or servers refuse it.
    pub expires: u64,
    pub timeout_s: u16,
    pub user_data: [u8; USER_DATA_BYTES],
    pub client_to_server_key: Key,
    pub server_to_client_key: Key,
    pub nonce: [u8; 24],
}

/// Mints tokens with the key shared between the backend and game servers.
#[derive(Clone, Debug)]
pub struct TokenMinter {
    protocol_id: u64,
    wire_revision: u16,
    key: Key,
}

fn aad(protocol_id: u64, wire_revision: u16, expires: u64) -> [u8; 31] {
    let mut a = [0u8; 31];
    a[..13].copy_from_slice(b"euc.mnp.token");
    a[13..23].copy_from_slice(&crate::wire::binding(protocol_id, wire_revision));
    a[23..31].copy_from_slice(&expires.to_le_bytes());
    a
}

impl TokenMinter {
    pub fn new(protocol_id: u64, key: Key) -> Self {
        Self {
            protocol_id,
            wire_revision: crate::wire::WIRE_REVISION,
            key,
        }
    }

    /// A minter for another wire revision, to test that builds which disagree are refused.
    #[cfg(test)]
    pub(crate) fn with_wire_revision(mut self, wire_revision: u16) -> Self {
        self.wire_revision = wire_revision;
        self
    }

    /// The well-known key insecure dev tokens are sealed with. Servers accept it only with the
    /// `tools` feature, when the endpoint was built with [`crate::CryptoConfig::insecure_dev`].
    #[cfg(feature = "tools")]
    pub fn insecure_dev(protocol_id: u64) -> Self {
        Self::new(protocol_id, insecure_dev_key())
    }

    /// Mints a token with fresh random traffic keys and nonce.
    pub fn mint_random(
        &self,
        client_id: ClientId,
        server_addrs: &[SocketAddr],
        created: u64,
        lifetime_s: u64,
        timeout_s: u16,
        user_data: [u8; USER_DATA_BYTES],
    ) -> Result<ConnectToken, TransportError> {
        let random = |what| {
            Key::random()
                .map_err(|_| TransportError::Config(format!("no OS randomness for the {what}")))
        };
        let mut nonce = [0u8; 24];
        nonce.copy_from_slice(&random("token nonce")?.0[..24]);
        self.mint(TokenParams {
            client_id,
            server_addrs: server_addrs.to_vec(),
            created,
            expires: created.saturating_add(lifetime_s),
            timeout_s,
            user_data,
            client_to_server_key: random("traffic key")?,
            server_to_client_key: random("traffic key")?,
            nonce,
        })
    }

    /// Mints a token from explicit parameters (deterministic, for tests and simulations).
    pub fn mint(&self, p: TokenParams) -> Result<ConnectToken, TransportError> {
        if p.server_addrs.is_empty() || p.server_addrs.len() > MAX_SERVER_ADDRS {
            return Err(TransportError::Config(format!(
                "a token lists 1 to {MAX_SERVER_ADDRS} server addresses"
            )));
        }
        let mut plain = [0u8; PRIVATE_TOKEN_BYTES];
        let body = &mut plain[..PRIVATE_PLAIN_BYTES];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            body[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(&self.protocol_id.to_le_bytes());
        put(&p.created.to_le_bytes());
        put(&p.expires.to_le_bytes());
        put(&p.client_id.0.to_le_bytes());
        put(&p.timeout_s.to_le_bytes());
        put(&p.client_to_server_key.0);
        put(&p.server_to_client_key.0);
        put(&p.user_data);
        put(&[p.server_addrs.len() as u8]);
        for addr in &p.server_addrs {
            match addr.ip() {
                IpAddr::V4(ip) => {
                    put(&[4]);
                    put(&ip.octets());
                }
                IpAddr::V6(ip) => {
                    put(&[6]);
                    put(&ip.octets());
                }
            }
            put(&addr.port().to_le_bytes());
        }
        let tag = xseal(
            &self.key,
            &p.nonce,
            &aad(self.protocol_id, self.wire_revision, p.expires),
            &mut plain[..PRIVATE_PLAIN_BYTES],
        )
        .ok_or_else(|| TransportError::Config("token sealing failed".into()))?;
        plain[PRIVATE_PLAIN_BYTES..].copy_from_slice(&tag);
        Ok(ConnectToken {
            public: ConnectTokenPublic {
                protocol_id: self.protocol_id,
                created: p.created,
                expires: p.expires,
                nonce: p.nonce,
                server_addrs: p.server_addrs,
                timeout_s: p.timeout_s,
                client_to_server_key: p.client_to_server_key,
                server_to_client_key: p.server_to_client_key,
            },
            private_sealed: Box::new(plain),
        })
    }
}

#[cfg(feature = "tools")]
pub(crate) fn insecure_dev_key() -> Key {
    Key::derive("euc.transport insecure dev connect token key v1", b"public")
}

/// Opens a private token. `None` for any failure: wrong key, tampering, a different protocol
/// id or expiry than the request claimed, or malformed contents.
pub(crate) fn open_private(
    key: &Key,
    protocol_id: u64,
    wire_revision: u16,
    expires: u64,
    nonce: &[u8; 24],
    sealed: &[u8],
) -> Option<PrivateToken> {
    if sealed.len() != PRIVATE_TOKEN_BYTES {
        return None;
    }
    let mut body = [0u8; PRIVATE_PLAIN_BYTES];
    body.copy_from_slice(&sealed[..PRIVATE_PLAIN_BYTES]);
    let mut tag = [0u8; TAG_BYTES];
    tag.copy_from_slice(&sealed[PRIVATE_PLAIN_BYTES..]);
    if !xopen(
        key,
        nonce,
        &aad(protocol_id, wire_revision, expires),
        &mut body,
        &tag,
    ) {
        return None;
    }
    let mut r = Cursor { b: &body, at: 0 };
    let token_protocol = r.u64()?;
    let created = r.u64()?;
    let token_expires = r.u64()?;
    if token_protocol != protocol_id || token_expires != expires {
        return None;
    }
    let client_id = ClientId(r.u64()?);
    let timeout_s = r.u16()?;
    let c2s = Key(r.array()?);
    let s2c = Key(r.array()?);
    let user_data: [u8; USER_DATA_BYTES] = r.array()?;
    let count = usize::from(r.u8()?);
    if count == 0 || count > MAX_SERVER_ADDRS {
        return None;
    }
    let mut server_addrs = Vec::with_capacity(count);
    for _ in 0..count {
        let ip = match r.u8()? {
            4 => IpAddr::V4(Ipv4Addr::from(r.array::<4>()?)),
            6 => IpAddr::V6(Ipv6Addr::from(r.array::<16>()?)),
            _ => return None,
        };
        server_addrs.push(SocketAddr::new(ip, r.u16()?));
    }
    Some(PrivateToken {
        protocol_id,
        created,
        expires,
        client_id,
        timeout_s,
        client_to_server_key: c2s,
        server_to_client_key: s2c,
        user_data: Box::new(user_data),
        server_addrs,
    })
}

/// A 64-bit id for a token, for the single-use cache.
pub(crate) fn token_id(nonce: &[u8; 24]) -> u64 {
    let h = blake3::hash(nonce);
    let mut b = [0u8; 8];
    b.copy_from_slice(&h.as_bytes()[..8]);
    u64::from_le_bytes(b)
}

pub(crate) struct Cursor<'a> {
    pub b: &'a [u8],
    pub at: usize,
}

impl<'a> Cursor<'a> {
    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.b.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        Some(a)
    }
    pub fn u8(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.array()?))
    }
    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.array()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn params(addr: SocketAddr) -> TokenParams {
        TokenParams {
            client_id: ClientId(42),
            server_addrs: vec![addr, "[::1]:4000".parse().unwrap()],
            created: 1000,
            expires: 1030,
            timeout_s: 10,
            user_data: [7; USER_DATA_BYTES],
            client_to_server_key: Key::derive("t", b"c2s"),
            server_to_client_key: Key::derive("t", b"s2c"),
            nonce: [9; 24],
        }
    }

    const W: u16 = crate::wire::WIRE_REVISION;

    #[test]
    fn tokens_open_only_with_the_right_key_and_claims() {
        let key = Key::derive("t", b"server");
        let minter = TokenMinter::new(77, key);
        let addr: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        let token = minter.mint(params(addr)).unwrap();
        let p = &token.public;
        let opened =
            open_private(&key, 77, W, p.expires, &p.nonce, &token.private_sealed[..]).unwrap();
        assert_eq!(opened.client_id, ClientId(42));
        assert_eq!(opened.server_addrs, p.server_addrs);
        assert_eq!(opened.client_to_server_key, p.client_to_server_key);
        assert_eq!(opened.user_data[0], 7);
        assert!(open_private(
            &Key::derive("t", b"x"),
            77,
            W,
            p.expires,
            &p.nonce,
            &token.private_sealed[..]
        )
        .is_none());
        assert!(
            open_private(&key, 78, W, p.expires, &p.nonce, &token.private_sealed[..]).is_none()
        );
        assert!(open_private(
            &key,
            77,
            W,
            p.expires + 1,
            &p.nonce,
            &token.private_sealed[..]
        )
        .is_none());
        let mut bad = token.private_sealed.clone();
        bad[100] ^= 1;
        assert!(open_private(&key, 77, W, p.expires, &p.nonce, &bad[..]).is_none());
        assert!(open_private(&key, 77, W, p.expires, &p.nonce, &bad[..10]).is_none());
        // Another wire revision opens nothing.
        assert!(open_private(
            &key,
            77,
            W + 1,
            p.expires,
            &p.nonce,
            &token.private_sealed[..]
        )
        .is_none());
        let mut too_many = params(addr);
        too_many.server_addrs = vec![addr; 33];
        assert!(minter.mint(too_many).is_err());
    }
}
