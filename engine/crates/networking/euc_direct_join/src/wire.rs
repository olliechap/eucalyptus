//! The messages between a player who wants in and a server. Little-endian:
//!
//! ```text
//! every message   version u8 (1), kind u8, nonce u64
//! 1 ask           protocol u64, password length u8, password, ticket length u16, ticket
//! 2 come in       server's time u64, created u64, expires u64, token nonce 24, timeout u16,
//!                 key to the server 32, key to the client 32, sealed token 1,024
//! 3 refused       reason u8
//! ```
//!
//! A message with a byte too few or too many is not read. The answer holds no address: the player
//! connects to the one they picked, so a server cannot aim them at anyone else.

use euc_platform::joining::{Ticket, MAX_TICKET_BYTES};
use euc_transport::{ConnectToken, ConnectTokenPublic, Key, PRIVATE_TOKEN_BYTES};
use std::net::SocketAddr;

/// The version of these messages.
pub const JOIN_MESSAGE_VERSION: u8 = 1;
/// The longest password, in bytes.
pub const MAX_PASSWORD_BYTES: usize = 64;

const ASK: u8 = 1;
const COME_IN: u8 = 2;
const REFUSED: u8 = 3;

/// Why a server does not let a player in. The numbers go over the wire: a new reason takes a new
/// one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[repr(u8)]
pub enum Refusal {
    #[error("the server speaks another version of the join messages")]
    OtherVersion = 1,
    #[error("the server runs another version of the game")]
    OtherBuild = 2,
    #[error("the server is full")]
    Full = 3,
    #[error("the password is wrong")]
    WrongPassword = 4,
    #[error("the player is banned from this server")]
    Banned = 5,
    #[error("the store does not vouch for the player")]
    NotVouchedFor = 6,
    #[error("the server cannot reach the store to check the player")]
    StoreAway = 7,
    #[error("the player's last request is still being looked at")]
    StillLooking = 8,
    #[error("the server could not let the player in")]
    Trouble = 9,
    /// Many players are on their way in. Try again in a few seconds.
    #[error("the server is letting others in; try again shortly")]
    Busy = 10,
}

impl Refusal {
    const ALL: [Refusal; 10] = [
        Refusal::OtherVersion,
        Refusal::OtherBuild,
        Refusal::Full,
        Refusal::WrongPassword,
        Refusal::Banned,
        Refusal::NotVouchedFor,
        Refusal::StoreAway,
        Refusal::StillLooking,
        Refusal::Trouble,
        Refusal::Busy,
    ];
}

/// A player's request, read. `Debug` shows neither secret.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Ask {
    pub nonce: u64,
    pub protocol_id: u64,
    pub password: Vec<u8>,
    pub ticket: Ticket,
}

/// What a server reads.
#[derive(PartialEq, Eq)]
pub(crate) enum FromPlayer {
    Ask(Ask),
    /// A whole header of another version: answered, so an old game says what is wrong.
    OtherVersion {
        nonce: u64,
    },
}

/// What a player reads.
pub(crate) enum FromServer {
    ComeIn {
        nonce: u64,
        server_s: u64,
        token: Box<ConnectToken>,
    },
    Refused {
        nonce: u64,
        why: Refusal,
    },
}

fn header(kind: u8, nonce: u64) -> Vec<u8> {
    let mut out = vec![JOIN_MESSAGE_VERSION, kind];
    out.extend(nonce.to_le_bytes());
    out
}

/// `password` and `ticket` are within their limits.
pub(crate) fn ask(nonce: u64, protocol_id: u64, password: &str, ticket: &Ticket) -> Vec<u8> {
    debug_assert!(password.len() <= MAX_PASSWORD_BYTES && ticket.0.len() <= MAX_TICKET_BYTES);
    let mut out = header(ASK, nonce);
    out.extend(protocol_id.to_le_bytes());
    out.push(password.len() as u8);
    out.extend(password.as_bytes());
    out.extend((ticket.0.len() as u16).to_le_bytes());
    out.extend(&ticket.0);
    out
}

pub(crate) fn refused(nonce: u64, why: Refusal) -> Vec<u8> {
    let mut out = header(REFUSED, nonce);
    out.push(why as u8);
    out
}

pub(crate) fn come_in(nonce: u64, server_s: u64, token: &ConnectToken) -> Vec<u8> {
    let p = &token.public;
    let mut out = header(COME_IN, nonce);
    for n in [server_s, p.created, p.expires] {
        out.extend(n.to_le_bytes());
    }
    out.extend(p.nonce);
    out.extend(p.timeout_s.to_le_bytes());
    out.extend(p.client_to_server_key.0);
    out.extend(p.server_to_client_key.0);
    out.extend(token.private_sealed.as_slice());
    out
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (now, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(now)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn end<T>(&self, value: T) -> Option<T> {
        self.0.is_empty().then_some(value)
    }
}

pub(crate) fn read_from_player(data: &[u8]) -> Option<FromPlayer> {
    let mut r = Reader(data);
    let (version, kind, nonce) = (r.u8()?, r.u8()?, r.u64()?);
    if version != JOIN_MESSAGE_VERSION {
        return Some(FromPlayer::OtherVersion { nonce });
    }
    if kind != ASK {
        return None;
    }
    let protocol_id = r.u64()?;
    let len = usize::from(r.u8()?);
    let password = r.take(len).filter(|_| len <= MAX_PASSWORD_BYTES)?.to_vec();
    let len = usize::from(r.u16()?);
    let ticket = r
        .take(len)
        .filter(|_| (1..=MAX_TICKET_BYTES).contains(&len))?;
    r.end(FromPlayer::Ask(Ask {
        nonce,
        protocol_id,
        password,
        ticket: Ticket(ticket.to_vec()),
    }))
}

/// Reads a server's answer, for a game of `protocol_id` that connects to `address`.
pub(crate) fn read_from_server(
    data: &[u8],
    protocol_id: u64,
    address: SocketAddr,
) -> Option<FromServer> {
    let mut r = Reader(data);
    let (version, kind, nonce) = (r.u8()?, r.u8()?, r.u64()?);
    if version != JOIN_MESSAGE_VERSION {
        let why = Refusal::OtherVersion;
        return Some(FromServer::Refused { nonce, why });
    }
    match kind {
        COME_IN => {
            let (server_s, created, expires) = (r.u64()?, r.u64()?, r.u64()?);
            let token = ConnectToken {
                public: ConnectTokenPublic {
                    protocol_id,
                    created,
                    expires,
                    nonce: r.array()?,
                    server_addrs: vec![address],
                    timeout_s: r.u16()?,
                    client_to_server_key: Key(r.array()?),
                    server_to_client_key: Key(r.array()?),
                },
                private_sealed: Box::new(r.array::<PRIVATE_TOKEN_BYTES>()?),
            };
            r.end(FromServer::ComeIn {
                nonce,
                server_s,
                token: Box::new(token),
            })
        }
        REFUSED => {
            // A reason from a newer server is still a no.
            let code = r.u8()?;
            let why = Refusal::ALL.into_iter().find(|why| *why as u8 == code);
            r.end(FromServer::Refused {
                nonce,
                why: why.unwrap_or(Refusal::Trouble),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_platform::joining::MAX_STORE_MESSAGE;
    use euc_transport::{ClientId, TokenMinter, USER_DATA_BYTES};

    fn address() -> SocketAddr {
        "203.0.113.5:40000".parse().unwrap()
    }

    #[test]
    fn an_ask_reads_back_and_every_cut_or_longer_one_does_not() {
        let ticket = Ticket(vec![7; 300]);
        let bytes = ask(5, 9, "pass", &ticket);
        let Some(FromPlayer::Ask(read)) = read_from_player(&bytes) else {
            panic!("not read");
        };
        assert_eq!((read.nonce, read.protocol_id), (5, 9));
        assert_eq!((&*read.password, read.ticket), (&b"pass"[..], ticket));
        for end in 0..bytes.len() {
            assert!(read_from_player(&bytes[..end]).is_none(), "{end}");
        }
        assert!(read_from_player(&[&bytes[..], &[0]].concat()).is_none());
        let most = ask(5, 9, &"p".repeat(64), &Ticket(vec![7; MAX_TICKET_BYTES]));
        assert!(most.len() <= MAX_STORE_MESSAGE && read_from_player(&most).is_some());
    }

    #[test]
    fn another_version_is_answered_and_nothing_more_of_it_is_read() {
        let mut bytes = ask(5, 9, "", &Ticket(vec![7]));
        bytes[0] = 2;
        bytes.truncate(10);
        assert!(read_from_player(&bytes) == Some(FromPlayer::OtherVersion { nonce: 5 }));
    }

    #[test]
    fn an_answer_reads_back_with_the_address_the_player_picked() {
        let token = TokenMinter::new(9, Key::derive("t", b"k"))
            .mint_random(
                ClientId(3),
                &["192.0.2.1:9".parse().unwrap()],
                1000,
                30,
                10,
                [0; USER_DATA_BYTES],
            )
            .unwrap();
        let bytes = come_in(5, 1002, &token);
        assert!(bytes.len() <= MAX_STORE_MESSAGE);
        let Some(FromServer::ComeIn {
            nonce: 5,
            server_s: 1002,
            token: read,
        }) = read_from_server(&bytes, 9, address())
        else {
            panic!("not read");
        };
        assert_eq!(read.public.server_addrs, [address()]);
        assert_eq!(read.private_sealed, token.private_sealed);
        assert_eq!(
            read.public.server_to_client_key,
            token.public.server_to_client_key
        );
        for end in 0..bytes.len() {
            assert!(
                read_from_server(&bytes[..end], 9, address()).is_none(),
                "{end}"
            );
        }
    }

    #[test]
    fn every_refusal_reads_back_and_an_unknown_one_is_still_a_no() {
        for why in Refusal::ALL {
            let read = read_from_server(&refused(5, why), 9, address());
            assert!(matches!(read, Some(FromServer::Refused { nonce: 5, why: w }) if w == why));
        }
        let mut bytes = refused(5, Refusal::Full);
        bytes[10] = 200;
        let read = read_from_server(&bytes, 9, address());
        assert!(matches!(
            read,
            Some(FromServer::Refused {
                why: Refusal::Trouble,
                ..
            })
        ));
    }
}
