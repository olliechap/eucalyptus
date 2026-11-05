//! ChaCha20-Poly1305 (RFC 8439) for the transport's per-packet encryption (TRAN-11;
//! reviews/tran11-expansion-review.md, R2), over ring, which this crate is the only one to use.
//! In place, with a detached 16-byte tag and a 12-byte nonce the caller builds, and no
//! allocation. The bytes are the same as any RFC 8439 implementation's: the transport's
//! `cross_implementation_aead_agrees` test holds it to RustCrypto's. The key schedule lives in
//! ring's `LessSafeKey`; ring does not zeroise it on drop.

use ring::aead::{Aad, LessSafeKey, Nonce, Tag, UnboundKey, CHACHA20_POLY1305};

/// Bytes of a [`PacketAead`] key.
pub const AEAD_KEY_BYTES: usize = 32;
/// Bytes of a nonce.
pub const AEAD_NONCE_BYTES: usize = 12;
/// Bytes of a tag.
pub const AEAD_TAG_BYTES: usize = 16;

/// One ChaCha20-Poly1305 key, set up once. The caller owns nonce uniqueness: it must never seal
/// two messages under one key with the same nonce. `Debug` never shows the key.
#[derive(Clone)]
pub struct PacketAead {
    key: LessSafeKey,
}

impl std::fmt::Debug for PacketAead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PacketAead(..)")
    }
}

impl PacketAead {
    pub fn new(key: &[u8; AEAD_KEY_BYTES]) -> Self {
        let unbound = UnboundKey::new(&CHACHA20_POLY1305, key).expect("a 32-byte key");
        Self {
            key: LessSafeKey::new(unbound),
        }
    }

    /// Encrypts `body` in place and returns the tag over `aad` and the ciphertext. `None` only
    /// for a body past the cipher's limit (256 GiB), which no datagram reaches.
    pub fn seal(
        &self,
        nonce: [u8; AEAD_NONCE_BYTES],
        aad: &[u8],
        body: &mut [u8],
    ) -> Option<[u8; AEAD_TAG_BYTES]> {
        let tag = self
            .key
            .seal_in_place_separate_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad), body)
            .ok()?;
        let mut out = [0u8; AEAD_TAG_BYTES];
        out.copy_from_slice(tag.as_ref());
        Some(out)
    }

    /// Decrypts `body` in place if `tag` authenticates it with `aad`. On `false` the contents
    /// of `body` are unspecified and must not be used.
    pub fn open(
        &self,
        nonce: [u8; AEAD_NONCE_BYTES],
        aad: &[u8],
        body: &mut [u8],
        tag: &[u8; AEAD_TAG_BYTES],
    ) -> bool {
        self.key
            .open_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(aad),
                Tag::from(*tag),
                body,
                0..,
            )
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8439 §2.8.2.
    #[test]
    fn rfc8439_vector() {
        let key: [u8; 32] = std::array::from_fn(|i| 0x80 + i as u8);
        let nonce = [
            0x07, 0, 0, 0, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47,
        ];
        let aad = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let plain = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let aead = PacketAead::new(&key);
        let mut body = plain.to_vec();
        let tag = aead.seal(nonce, &aad, &mut body).unwrap();
        assert_eq!(
            &body[..8],
            &[0xd3, 0x1a, 0x8d, 0x34, 0x64, 0x8e, 0x60, 0xdb]
        );
        assert_eq!(
            tag,
            [
                0x1a, 0xe1, 0x0b, 0x59, 0x4f, 0x09, 0xe2, 0x6a, 0x7e, 0x90, 0x2e, 0xcb, 0xd0, 0x60,
                0x06, 0x91
            ]
        );
        assert!(aead.open(nonce, &aad, &mut body, &tag));
        assert_eq!(body, plain);
        let mut bad = tag;
        bad[0] ^= 1;
        let mut again = body.clone();
        aead.seal(nonce, &aad, &mut again).unwrap();
        assert!(!aead.open(nonce, &aad, &mut again, &bad));
        assert_eq!(format!("{aead:?}"), "PacketAead(..)");
    }
}
