//! Hybrid post-quantum key exchange: X25519MLKEM768 (RFC 10024, codepoint 0x11EC), built on
//! ring's provider (TRAN-48; reviews/tran48-ruling.md).
//!
//! rustls 0.23 offers this group only through aws-lc-rs, which is banned (TELE-03), so this
//! module builds it from two halves:
//!
//! - **classical:** rustls's own ring X25519 group, which checks lengths and refuses the
//!   all-zero (small-order) result as RFC 10024 requires;
//! - **post-quantum:** ML-KEM-768 from RustCrypto `ml-kem`, used nowhere else.
//!
//! The client's share is the ML-KEM-768 encapsulation key (1184 bytes) then its X25519 public key
//! (32), 1216 bytes. The server's share is the ML-KEM ciphertext (1088) then its X25519 public key
//! (32), 1120 bytes. The shared secret is the ML-KEM shared key (32) then the X25519 secret (32):
//! ML-KEM first in all three, as RFC 10024 orders them. The secret feeds TLS 1.3's key schedule,
//! so a weak or wrong ML-KEM leaves the connection as strong as X25519 alone; a wrong output fails
//! the handshake at `Finished`.
//!
//! It is offered for TLS 1.3 only. Randomness comes from ring's `SystemRandom`, the source the
//! rest of the provider uses; `ml-kem` takes no RNG of its own.
//!
//! Wiping secrets is best effort. This module draws the seed and the encapsulation randomness into
//! the buffers `ml-kem` takes, and wipes those and the ML-KEM shared key after use; the
//! decapsulation key wipes itself on drop, and so does rustls's `SharedSecret`, which holds the
//! combined secret. Copies made as values move (`from_seed` takes the seed by value, and the
//! decapsulation key is moved into its box) and `ml-kem`'s own intermediates are not wiped, so
//! parts of a secret can stay in freed stack memory until it is reused. Public keys and ciphertexts
//! are not secret.
//!
//! Nothing here panics on a peer's bytes: every length is checked before the bytes are split or
//! converted.

use ml_kem::kem::{Decapsulate, KeyExport};
use ml_kem::{ml_kem_768, DecapsulationKey768, EncapsulationKey768, Seed, B32};
use ring::rand::{SecureRandom, SystemRandom};
use rustls::crypto::{ActiveKeyExchange, CompletedKeyExchange, SharedSecret, SupportedKxGroup};
use rustls::ffdhe_groups::FfdheGroup;
use rustls::{Error, NamedGroup, PeerMisbehaved, ProtocolVersion};
use zeroize::Zeroize;

/// The hybrid group, placed first in [`crate::stream::provider`]'s `kx_groups`.
pub(crate) static X25519MLKEM768: &dyn SupportedKxGroup = &X25519MlKem768;

/// An ML-KEM-768 encapsulation key.
pub(crate) const MLKEM768_EK_LEN: usize = 1184;
/// An ML-KEM-768 ciphertext.
pub(crate) const MLKEM768_CT_LEN: usize = 1088;
/// An X25519 public key.
pub(crate) const X25519_LEN: usize = 32;
/// The client's key share: encapsulation key, then X25519.
pub(crate) const CLIENT_SHARE_LEN: usize = MLKEM768_EK_LEN + X25519_LEN;
/// The server's key share: ciphertext, then X25519.
pub(crate) const SERVER_SHARE_LEN: usize = MLKEM768_CT_LEN + X25519_LEN;
/// The shared secret: ML-KEM's 32 bytes, then X25519's 32.
const SECRET_LEN: usize = 64;

/// The classical half: rustls's ring X25519 group.
fn x25519() -> &'static dyn SupportedKxGroup {
    rustls::crypto::ring::kx_group::X25519
}

fn invalid_share() -> Error {
    Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare)
}

/// Fills the caller's buffer in place, so no copy of the bytes is left behind here.
fn fill_random(bytes: &mut [u8]) -> Result<(), Error> {
    SystemRandom::new()
        .fill(bytes)
        .map_err(|_| Error::FailedToGetRandomBytes)
}

/// `ml_kem (32) ‖ x25519 (32)`, built in place and moved into a `SharedSecret`, which wipes
/// itself on drop.
fn combine(ml_kem: &[u8], x25519: &[u8]) -> SharedSecret {
    let mut secret = Vec::with_capacity(SECRET_LEN);
    secret.extend_from_slice(ml_kem);
    secret.extend_from_slice(x25519);
    SharedSecret::from(secret)
}

#[derive(Debug)]
struct X25519MlKem768;

impl SupportedKxGroup for X25519MlKem768 {
    /// The client's side: a fresh X25519 key and a fresh ML-KEM-768 key from a 64-byte seed
    /// (FIPS 203 KeyGen from `d ‖ z`).
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let classical = x25519().start()?;
        let mut seed = Seed::default();
        fill_random(&mut seed)?;
        let decap = DecapsulationKey768::from_seed(seed);
        seed.zeroize();
        let mut pub_key = Vec::with_capacity(CLIENT_SHARE_LEN);
        pub_key.extend_from_slice(&decap.encapsulation_key().to_bytes());
        pub_key.extend_from_slice(classical.pub_key());
        Ok(Box::new(Active {
            classical,
            decap,
            pub_key,
        }))
    }

    /// The server's side: checks the client's share, encapsulates to its ML-KEM key and
    /// completes X25519 in one step.
    fn start_and_complete(&self, client_share: &[u8]) -> Result<CompletedKeyExchange, Error> {
        if client_share.len() != CLIENT_SHARE_LEN {
            return Err(invalid_share());
        }
        let (ek, x25519_share) = client_share
            .split_at_checked(MLKEM768_EK_LEN)
            .ok_or_else(invalid_share)?;
        // FIPS 203 §7.2's type and modulus check, which RFC 10024 requires of the server.
        let ek = EncapsulationKey768::new(ek.try_into().map_err(|_| invalid_share())?)
            .map_err(|_| invalid_share())?;
        let classical = x25519().start_and_complete(x25519_share)?;
        // `encapsulate_deterministic` (the reason for `hazmat`) is what the crate's own
        // `encapsulate_with_rng` does inside, but a failed RNG returns an error here instead of
        // panicking.
        let mut m = B32::default();
        fill_random(&mut m)?;
        let (ciphertext, mut shared) = EncapsulationKey768::encapsulate_deterministic(&ek, &m);
        m.zeroize();
        let mut pub_key = Vec::with_capacity(SERVER_SHARE_LEN);
        pub_key.extend_from_slice(&ciphertext);
        pub_key.extend_from_slice(&classical.pub_key);
        let secret = combine(&shared, classical.secret.secret_bytes());
        shared.zeroize();
        Ok(CompletedKeyExchange {
            group: NamedGroup::X25519MLKEM768,
            pub_key,
            secret,
        })
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }

    fn fips(&self) -> bool {
        false
    }

    /// TLS 1.3 only: `euc_tls` still offers TLS 1.2, and the hybrid must never be picked there.
    fn usable_for_version(&self, version: ProtocolVersion) -> bool {
        version == ProtocolVersion::TLSv1_3
    }
}

/// A client's key exchange in flight.
struct Active {
    classical: Box<dyn ActiveKeyExchange>,
    /// Wipes itself on drop (`ml-kem`'s `zeroize` feature).
    decap: DecapsulationKey768,
    pub_key: Vec<u8>,
}

impl ActiveKeyExchange for Active {
    fn complete(self: Box<Self>, server_share: &[u8]) -> Result<SharedSecret, Error> {
        if server_share.len() != SERVER_SHARE_LEN {
            return Err(invalid_share());
        }
        let (ciphertext, x25519_share) = server_share
            .split_at_checked(MLKEM768_CT_LEN)
            .ok_or_else(invalid_share)?;
        let ciphertext: &ml_kem_768::Ciphertext =
            ciphertext.try_into().map_err(|_| invalid_share())?;
        let classical = self.classical.complete(x25519_share)?;
        // Implicit rejection: decapsulation never fails, so a bad ciphertext gives a key the
        // server does not hold and the handshake fails at `Finished`.
        let mut shared = self.decap.decapsulate(ciphertext);
        let secret = combine(&shared, classical.secret_bytes());
        shared.zeroize();
        Ok(secret)
    }

    /// The X25519 half, so one X25519 key serves both the hybrid share and a plain X25519 share.
    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        Some((self.classical.group(), self.classical.pub_key()))
    }

    /// Completes the X25519 half alone, when the server chose plain X25519.
    fn complete_hybrid_component(
        self: Box<Self>,
        server_share: &[u8],
    ) -> Result<SharedSecret, Error> {
        self.classical.complete(server_share)
    }

    fn pub_key(&self) -> &[u8] {
        &self.pub_key
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }
}

#[cfg(test)]
#[path = "kx_acvp.rs"]
mod acvp;

#[cfg(test)]
mod tests {
    use super::*;

    /// splitmix64: a seeded stream for the hostile-input sweep, so a failure replays.
    struct Stream(u64);

    impl Stream {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn bytes(&mut self, len: usize) -> Vec<u8> {
            (0..len).map(|_| self.next() as u8).collect()
        }
    }

    fn is_invalid_share<T>(result: Result<T, Error>) -> bool {
        matches!(
            result,
            Err(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))
        )
    }

    #[test]
    fn the_group_is_tls13_only_and_named_0x11ec() {
        assert_eq!(X25519MLKEM768.name(), NamedGroup::X25519MLKEM768);
        assert_eq!(u16::from(X25519MLKEM768.name()), 0x11EC);
        assert!(X25519MLKEM768.usable_for_version(ProtocolVersion::TLSv1_3));
        assert!(!X25519MLKEM768.usable_for_version(ProtocolVersion::TLSv1_2));
        assert!(!X25519MLKEM768.fips());
        assert!(X25519MLKEM768.ffdhe_group().is_none());
        let active = X25519MLKEM768.start().unwrap();
        assert_eq!(active.group(), NamedGroup::X25519MLKEM768);
        assert!(active.ffdhe_group().is_none());
    }

    /// RFC 10024's layout, pinned by taking the shares apart by hand: ML-KEM first in the
    /// client's share, the server's share and the secret.
    #[test]
    fn shares_and_secret_put_ml_kem_first() {
        // The client's share, and its X25519 half, which a plain X25519 share reuses.
        let client = X25519MLKEM768.start().unwrap();
        let client_share = client.pub_key().to_vec();
        assert_eq!(client_share.len(), CLIENT_SHARE_LEN);
        assert_eq!(CLIENT_SHARE_LEN, 1216);
        let (group, x25519_pub) = client.hybrid_component().unwrap();
        assert_eq!(group, NamedGroup::X25519);
        assert_eq!(x25519_pub, &client_share[MLKEM768_EK_LEN..]);

        // A second, independent client whose decapsulation key the test keeps: its share must
        // be the encapsulation key of that key, then an X25519 key.
        let seed = [7u8; 64];
        let decap = DecapsulationKey768::from_seed(Seed::from(seed));
        let x25519 = x25519().start().unwrap();
        let mut share = decap.encapsulation_key().to_bytes().to_vec();
        share.extend_from_slice(x25519.pub_key());

        let server = X25519MLKEM768.start_and_complete(&share).unwrap();
        assert_eq!(server.group, NamedGroup::X25519MLKEM768);
        assert_eq!(server.pub_key.len(), SERVER_SHARE_LEN);
        assert_eq!(SERVER_SHARE_LEN, 1120);
        let secret = server.secret.secret_bytes();
        assert_eq!(secret.len(), SECRET_LEN);
        let (ciphertext, server_x25519) = server.pub_key.split_at(MLKEM768_CT_LEN);
        let ciphertext: &ml_kem_768::Ciphertext = ciphertext.try_into().unwrap();
        assert_eq!(&decap.decapsulate(ciphertext)[..], &secret[..32]);
        let classical = x25519.complete(server_x25519).unwrap();
        assert_eq!(classical.secret_bytes(), &secret[32..]);

        // And the hybrid client completes to the same secret as the server.
        let server = X25519MLKEM768.start_and_complete(&client_share).unwrap();
        let ours = client.complete(&server.pub_key).unwrap();
        assert_eq!(ours.secret_bytes(), server.secret.secret_bytes());
    }

    #[test]
    fn the_x25519_half_alone_completes_against_plain_x25519() {
        let client = X25519MLKEM768.start().unwrap();
        let (_, x25519_pub) = client.hybrid_component().unwrap();
        let server = x25519().start_and_complete(x25519_pub).unwrap();
        let ours = client.complete_hybrid_component(&server.pub_key).unwrap();
        assert_eq!(ours.secret_bytes(), server.secret.secret_bytes());
    }

    #[test]
    fn a_client_share_of_the_wrong_length_is_refused() {
        for len in [0usize, 1, 32, 1183, 1184, 1215, 1217, 2304, 65535] {
            let share = vec![0x42u8; len];
            assert!(
                is_invalid_share(X25519MLKEM768.start_and_complete(&share)),
                "length {len}"
            );
        }
    }

    #[test]
    fn a_server_share_of_the_wrong_length_is_refused() {
        for len in [0usize, 32, 1088, 1119, 1121, 1216] {
            let client = X25519MLKEM768.start().unwrap();
            assert!(
                is_invalid_share(client.complete(&vec![0x42u8; len])),
                "length {len}"
            );
        }
    }

    /// FIPS 203 §7.2: every 12-bit coefficient of an encapsulation key is below q = 3329. All
    /// `0xff` gives 4095 everywhere.
    #[test]
    fn an_encapsulation_key_that_fails_the_modulus_check_is_refused() {
        let x25519 = x25519().start().unwrap();
        let mut share = vec![0xffu8; MLKEM768_EK_LEN];
        share.extend_from_slice(x25519.pub_key());
        assert!(is_invalid_share(X25519MLKEM768.start_and_complete(&share)));
        // One coefficient out of range is enough: the first 12 bits set to 3329.
        let mut good = DecapsulationKey768::from_seed(Seed::from([3u8; 64]))
            .encapsulation_key()
            .to_bytes()
            .to_vec();
        good[0] = (3329 & 0xff) as u8;
        good[1] = (good[1] & 0xf0) | (3329 >> 8) as u8;
        good.extend_from_slice(x25519.pub_key());
        assert!(is_invalid_share(X25519MLKEM768.start_and_complete(&good)));
    }

    /// RFC 10024 requires the all-zero X25519 check; ring's X25519 refuses a small-order point.
    #[test]
    fn a_small_order_x25519_half_is_refused() {
        let ek = DecapsulationKey768::from_seed(Seed::from([5u8; 64]))
            .encapsulation_key()
            .to_bytes();
        let mut share = ek.to_vec();
        share.extend_from_slice(&[0u8; X25519_LEN]);
        assert!(X25519MLKEM768.start_and_complete(&share).is_err());

        let server = X25519MLKEM768
            .start_and_complete(X25519MLKEM768.start().unwrap().pub_key())
            .unwrap();
        let mut reply = server.pub_key[..MLKEM768_CT_LEN].to_vec();
        reply.extend_from_slice(&[0u8; X25519_LEN]);
        assert!(X25519MLKEM768.start().unwrap().complete(&reply).is_err());
    }

    /// 10,000 seeded random shares through each path: no panic, and every share of the wrong
    /// length is refused. A share of the right length may complete (random ciphertexts are
    /// implicitly rejected, random X25519 keys are mostly valid), but must not panic either.
    #[test]
    fn a_seeded_sweep_of_hostile_shares_never_panics() {
        let mut stream = Stream(0x0074_7261_6e2d_3438);
        for _ in 0..10_000 {
            let len = match stream.next() % 4 {
                0 => CLIENT_SHARE_LEN,
                1 => (CLIENT_SHARE_LEN - 8) + (stream.next() % 16) as usize,
                _ => (stream.next() % 4096) as usize,
            };
            let share = stream.bytes(len);
            let result = X25519MLKEM768.start_and_complete(&share);
            if len != CLIENT_SHARE_LEN {
                assert!(is_invalid_share(result), "length {len}");
            }
        }
        // One client key serves every reply: `complete` consumes it, so clone the state the
        // way rustls cannot, by keeping one decapsulation key and X25519 half per reply.
        for _ in 0..10_000 {
            let len = match stream.next() % 4 {
                0 => SERVER_SHARE_LEN,
                1 => (SERVER_SHARE_LEN - 8) + (stream.next() % 16) as usize,
                _ => (stream.next() % 4096) as usize,
            };
            let reply = stream.bytes(len);
            let result = sweep_client().complete(&reply);
            if len != SERVER_SHARE_LEN {
                assert!(is_invalid_share(result), "length {len}");
            }
        }
    }

    /// A client for the sweep: a fixed ML-KEM key (keygen is the slow part in a debug build)
    /// and a fresh X25519 key, which ring cannot seed.
    fn sweep_client() -> Box<dyn ActiveKeyExchange> {
        thread_local! {
            static DECAP: DecapsulationKey768 = DecapsulationKey768::from_seed(Seed::from([9u8; 64]));
        }
        let classical = x25519().start().unwrap();
        let decap = DECAP.with(Clone::clone);
        let mut pub_key = decap.encapsulation_key().to_bytes().to_vec();
        pub_key.extend_from_slice(classical.pub_key());
        Box::new(Active {
            classical,
            decap,
            pub_key,
        })
    }
}
