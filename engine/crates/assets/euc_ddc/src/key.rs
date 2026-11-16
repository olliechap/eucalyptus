//! Cache keys: a blake3 hash over named, length-prefixed inputs.

/// A cache key. Paths, timestamps, user names and machine names never go in; two machines with
/// the same inputs get the same key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CacheKey(pub [u8; 32]);

impl CacheKey {
    /// Starts a key for one processor at one version.
    pub fn builder(processor: &str, version: u32) -> CacheKeyBuilder {
        let mut builder = CacheKeyBuilder(blake3::Hasher::new());
        builder.field(b"euc.ddc key v1");
        builder.field(processor.as_bytes());
        builder.field(&version.to_le_bytes());
        builder
    }

    /// 64 lower-case hex digits.
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    /// Reads 64 hex digits.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() != 64 || !text.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (index, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
        }
        Some(Self(out))
    }

    /// The first eight bytes as a number: the seed of a step's RNG streams and of the
    /// double-cook sample.
    pub fn prefix_u64(&self) -> u64 {
        u64::from_le_bytes([
            self.0[0], self.0[1], self.0[2], self.0[3], self.0[4], self.0[5], self.0[6], self.0[7],
        ])
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Adds inputs to a [`CacheKey`]. Each input is a named, length-prefixed field, so
/// `("ab", "c")` and `("a", "bc")` give different keys.
pub struct CacheKeyBuilder(blake3::Hasher);

impl CacheKeyBuilder {
    fn field(&mut self, bytes: &[u8]) {
        self.0.update(&(bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
    }

    pub fn input(mut self, name: &str, bytes: &[u8]) -> Self {
        self.field(name.as_bytes());
        self.field(bytes);
        self
    }

    /// Adds an input by its content hash.
    pub fn hash(self, name: &str, hash: [u8; 32]) -> Self {
        self.input(name, &hash)
    }

    pub fn finish(self) -> CacheKey {
        CacheKey(*self.0.finalize().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_cover_every_input() {
        let source = *blake3::hash(b"a").as_bytes();
        let base = || CacheKey::builder("mesh", 1).hash("source", source);
        let key = base().input("target", b"pc").finish();
        assert_eq!(key, base().input("target", b"pc").finish());
        assert_ne!(key, base().input("target", b"pc2").finish());
        assert_ne!(
            key,
            CacheKey::builder("mesh", 2)
                .hash("source", source)
                .input("target", b"pc")
                .finish()
        );
        assert_ne!(
            CacheKey::builder("m", 1).input("ab", b"c").finish(),
            CacheKey::builder("m", 1).input("a", b"bc").finish()
        );
        assert_eq!(CacheKey::parse(&key.to_hex()), Some(key));
        assert_eq!(CacheKey::parse("zz"), None);
    }

    /// The key bytes are a format: a change here empties every cache, local and shared.
    #[test]
    fn key_bytes_are_pinned() {
        let key = CacheKey::builder("cook", 7).input("n", b"1").finish();
        let mut h = blake3::Hasher::new();
        for field in [
            b"euc.ddc key v1".as_slice(),
            b"cook",
            &7u32.to_le_bytes(),
            b"n",
            b"1",
        ] {
            h.update(&(field.len() as u64).to_le_bytes());
            h.update(field);
        }
        assert_eq!(key.0, *h.finalize().as_bytes());
    }
}
