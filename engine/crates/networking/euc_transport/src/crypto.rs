//! Packet encryption, the replay window and keyed hashes.
//!
//! Every packet after the header is sealed with ChaCha20-Poly1305 (RFC 8439). The nonce is the
//! packet's 64-bit sequence plus its type and direction, so a nonce is never reused under one
//! key: each connection's sequence only grows, and connect tokens (which carry the keys) are
//! single use. Packets go through `euc_tls`'s ring ChaCha20-Poly1305 (TRAN-11: RustCrypto's
//! autodetected Poly1305 cost about 1.2 µs a message); the bytes are RFC 8439's either way,
//! which `cross_implementation_aead_agrees` holds. Connect tokens and challenge cookies are
//! sealed with RustCrypto's XChaCha20-Poly1305 under server-held keys, once per handshake (ring
//! has no XChaCha). The crypto types stay inside this module.

use chacha20poly1305::aead::inout::InOutBuf;
use chacha20poly1305::{AeadInOut, KeyInit, XChaCha20Poly1305};
use euc_tls::PacketAead;

/// Bytes of a Poly1305 tag.
pub const TAG_BYTES: usize = 16;
/// Bytes of a symmetric key.
pub const KEY_BYTES: usize = 32;

/// A 256-bit key. Debug output never shows the bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key(pub [u8; KEY_BYTES]);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    /// A key from the operating system's random source.
    pub fn random() -> Result<Self, getrandom::Error> {
        let mut k = [0u8; KEY_BYTES];
        getrandom::fill(&mut k)?;
        Ok(Self(k))
    }

    /// A key derived from `seed` and `context`, for tests and deterministic simulations only.
    pub fn derive(context: &str, seed: &[u8]) -> Self {
        Self(blake3::derive_key(context, seed))
    }
}

/// Which way a packet travels; part of every nonce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    ClientToServer = 0,
    ServerToClient = 1,
}

/// Seals and opens packets for one direction of one connection.
#[derive(Clone)]
pub struct PacketKey {
    cipher: PacketAead,
}

impl std::fmt::Debug for PacketKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PacketKey(..)")
    }
}

/// The nonce: the packet's sequence, type and direction, and nothing from any buffer, so a
/// sequence sealed once under a key is never sealed again with other bytes.
fn nonce(seq: u64, kind: u8, dir: Direction) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..8].copy_from_slice(&seq.to_le_bytes());
    n[8] = kind;
    n[9] = dir as u8;
    n
}

impl PacketKey {
    pub fn new(key: &Key) -> Self {
        Self {
            cipher: PacketAead::new(&key.0),
        }
    }

    /// Encrypts `body` in place and returns the tag. `aad` is authenticated, not encrypted.
    pub fn seal(
        &self,
        seq: u64,
        kind: u8,
        dir: Direction,
        aad: &[u8],
        body: &mut [u8],
    ) -> Option<[u8; TAG_BYTES]> {
        self.cipher.seal(nonce(seq, kind, dir), aad, body)
    }

    /// Decrypts `body` in place if `tag` authenticates it with `aad`; returns false (and leaves
    /// `body` unusable) otherwise.
    pub fn open(
        &self,
        seq: u64,
        kind: u8,
        dir: Direction,
        aad: &[u8],
        body: &mut [u8],
        tag: &[u8; TAG_BYTES],
    ) -> bool {
        self.cipher.open(nonce(seq, kind, dir), aad, body, tag)
    }
}

/// XChaCha20-Poly1305 with a 24-byte nonce, for connect tokens and challenge cookies.
pub(crate) fn xseal(
    key: &Key,
    nonce: &[u8; 24],
    aad: &[u8],
    body: &mut [u8],
) -> Option<[u8; TAG_BYTES]> {
    let cipher = XChaCha20Poly1305::new(&chacha20poly1305::Key::from(key.0));
    let tag = cipher
        .encrypt_inout_detached(
            &chacha20poly1305::XNonce::from(*nonce),
            aad,
            InOutBuf::from(body),
        )
        .ok()?;
    let mut out = [0u8; TAG_BYTES];
    out.copy_from_slice(&tag);
    Some(out)
}

pub(crate) fn xopen(
    key: &Key,
    nonce: &[u8; 24],
    aad: &[u8],
    body: &mut [u8],
    tag: &[u8; TAG_BYTES],
) -> bool {
    let cipher = XChaCha20Poly1305::new(&chacha20poly1305::Key::from(key.0));
    cipher
        .decrypt_inout_detached(
            &chacha20poly1305::XNonce::from(*nonce),
            aad,
            InOutBuf::from(body),
            &chacha20poly1305::Tag::from(*tag),
        )
        .is_ok()
}

/// Bits in the replay window.
pub const REPLAY_WINDOW: u64 = 1024;

/// Rejects duplicate and too-old packet sequences. Check before decrypting, mark after.
#[derive(Clone, Debug)]
pub struct ReplayWindow {
    highest: Option<u64>,
    bits: [u64; (REPLAY_WINDOW / 64) as usize],
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self {
            highest: None,
            bits: [0; (REPLAY_WINDOW / 64) as usize],
        }
    }
}

impl ReplayWindow {
    fn slot(seq: u64) -> (usize, u64) {
        let i = seq % REPLAY_WINDOW;
        ((i / 64) as usize, 1u64 << (i % 64))
    }

    /// True if `seq` is new and inside the window.
    pub fn check(&self, seq: u64) -> bool {
        match self.highest {
            None => true,
            Some(h) if seq > h => true,
            Some(h) if h - seq >= REPLAY_WINDOW => false,
            Some(_) => {
                let (w, b) = Self::slot(seq);
                self.bits[w] & b == 0
            }
        }
    }

    /// Records `seq` as received. Call only after [`ReplayWindow::check`] passed and the packet
    /// authenticated.
    pub fn mark(&mut self, seq: u64) {
        match self.highest {
            Some(h) if seq <= h => {}
            Some(h) => {
                let gap = seq - h;
                if gap >= REPLAY_WINDOW {
                    self.bits = [0; (REPLAY_WINDOW / 64) as usize];
                } else {
                    for s in h + 1..seq {
                        let (w, b) = Self::slot(s);
                        self.bits[w] &= !b;
                    }
                }
                self.highest = Some(seq);
            }
            None => self.highest = Some(seq),
        }
        let (w, b) = Self::slot(seq);
        self.bits[w] |= b;
    }

    pub fn highest(&self) -> Option<u64> {
        self.highest
    }
}

/// A keyed 64-bit hash, for token ids and rate-limit buckets.
pub(crate) fn keyed_hash64(key: &Key, parts: &[&[u8]]) -> u64 {
    let mut h = blake3::Hasher::new_keyed(&key.0);
    for p in parts {
        h.update(p);
    }
    let out = h.finalize();
    let mut b = [0u8; 8];
    b.copy_from_slice(&out.as_bytes()[..8]);
    u64::from_le_bytes(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_seal_open_and_reject_tampering() {
        let key = PacketKey::new(&Key::derive("euc test", b"k"));
        let mut body = *b"hello, deck";
        let tag = key
            .seal(7, 5, Direction::ClientToServer, b"hdr", &mut body)
            .unwrap();
        assert_ne!(&body, b"hello, deck");
        let sealed = body;
        assert!(key.open(7, 5, Direction::ClientToServer, b"hdr", &mut body, &tag));
        assert_eq!(&body, b"hello, deck");
        for (seq, kind, dir, aad) in [
            (8, 5, Direction::ClientToServer, &b"hdr"[..]),
            (7, 6, Direction::ClientToServer, b"hdr"),
            (7, 5, Direction::ServerToClient, b"hdr"),
            (7, 5, Direction::ClientToServer, b"hdX"),
        ] {
            let mut b = sealed;
            assert!(!key.open(seq, kind, dir, aad, &mut b, &tag));
        }
        let other = PacketKey::new(&Key::derive("euc test", b"other"));
        let mut b = sealed;
        assert!(!other.open(7, 5, Direction::ClientToServer, b"hdr", &mut b, &tag));
        assert_eq!(format!("{:?}", Key([1; 32])), "Key(..)");
    }

    /// TRAN-11 (review R6): ring's ChaCha20-Poly1305 and RustCrypto's give the same bytes for
    /// the packet path's nonce and associated data, each opens the other's, and one flipped bit
    /// fails both. RustCrypto stays the reference here; the crate already links it for XChaCha.
    #[test]
    fn cross_implementation_aead_agrees() {
        use chacha20poly1305::ChaCha20Poly1305;
        use euc_math::{Rng, StreamId};
        let mut rng = Rng::stream(11, StreamId::from_name("cross_implementation_aead_agrees"));
        for case in 0..10_000u32 {
            let mut raw = [0u8; 32];
            raw.iter_mut().for_each(|b| *b = rng.next_u32() as u8);
            let key = Key(raw);
            let ours = PacketKey::new(&key);
            let theirs = ChaCha20Poly1305::new(&chacha20poly1305::Key::from(raw));
            let seq = rng.next_u64();
            let kind = rng.range_u32(0..8) as u8;
            let dir = if case % 2 == 0 {
                Direction::ClientToServer
            } else {
                Direction::ServerToClient
            };
            // The real associated data: an 8-byte header and the protocol binding.
            let mut header = [0u8; crate::wire::HEADER_BYTES];
            header.iter_mut().for_each(|b| *b = rng.next_u32() as u8);
            let mut aad = header.to_vec();
            aad.extend_from_slice(&crate::wire::binding(
                rng.next_u64(),
                crate::wire::WIRE_REVISION,
            ));
            let len = rng.range_u32(0..1453) as usize;
            let plain: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
            let n = chacha20poly1305::Nonce::from(nonce(seq, kind, dir));

            let mut a = plain.clone();
            let tag_a = ours.seal(seq, kind, dir, &aad, &mut a).unwrap();
            let mut b = plain.clone();
            let tag_b = theirs
                .encrypt_inout_detached(&n, &aad, InOutBuf::from(&mut b[..]))
                .unwrap();
            assert_eq!(a, b, "case {case}: ciphertext");
            assert_eq!(&tag_a[..], &tag_b[..], "case {case}: tag");

            let mut x = a.clone();
            assert!(theirs
                .decrypt_inout_detached(&n, &aad, InOutBuf::from(&mut x[..]), &tag_b)
                .is_ok());
            assert_eq!(x, plain);
            let mut y = b.clone();
            assert!(ours.open(seq, kind, dir, &aad, &mut y, &tag_a));
            assert_eq!(y, plain);

            // One flipped bit, in the body, the tag or the associated data, fails both.
            let bit = rng.range_u32(0..((len + 16 + aad.len()) * 8) as u32) as usize;
            let (mut body, mut tag, mut ad) = (a.clone(), tag_a, aad.clone());
            if bit < len * 8 {
                body[bit / 8] ^= 1 << (bit % 8);
            } else if bit < (len + 16) * 8 {
                tag[bit / 8 - len] ^= 1 << (bit % 8);
            } else {
                ad[bit / 8 - len - 16] ^= 1 << (bit % 8);
            }
            let mut x = body.clone();
            assert!(!ours.open(seq, kind, dir, &ad, &mut x, &tag), "case {case}");
            let mut y = body.clone();
            assert!(theirs
                .decrypt_inout_detached(
                    &n,
                    &ad,
                    InOutBuf::from(&mut y[..]),
                    &chacha20poly1305::Tag::from(tag)
                )
                .is_err());
        }
    }

    #[test]
    fn the_replay_window_rejects_duplicates_and_old_packets() {
        let mut w = ReplayWindow::default();
        assert!(w.check(5));
        w.mark(5);
        assert!(!w.check(5));
        assert!(w.check(3));
        w.mark(3);
        assert!(!w.check(3));
        w.mark(2000);
        assert!(!w.check(5));
        assert!(!w.check(2000 - REPLAY_WINDOW));
        assert!(w.check(2000 - REPLAY_WINDOW + 1));
        assert!(w.check(1999));
        w.mark(1999);
        assert!(!w.check(1999));
        w.mark(2003);
        assert!(w.check(2001));
        assert!(!w.check(2003));
    }
}
