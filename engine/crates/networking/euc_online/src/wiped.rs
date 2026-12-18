//! Bytes that may hold a token, wiped through `zeroize` when they drop (ONLN-30).

/// A buffer that may hold an account or platform token: the client's stored account token and a
/// queued call's request. Wiped when it drops, through `zeroize` so the write is not optimised
/// away; `Debug` prints only its length. `site` names it for the test-only wipe hook (ONLN-20).
pub(crate) struct Wiped {
    #[cfg_attr(not(test), allow(dead_code))]
    site: &'static str,
    bytes: Vec<u8>,
}

impl Wiped {
    pub(crate) fn new(site: &'static str, bytes: Vec<u8>) -> Self {
        Self { site, bytes }
    }
}

impl Wiped {
    /// The bytes, handed on unwiped: the caller takes over wiping them (a reply the client
    /// decodes, ONLN-30).
    pub(crate) fn into_bytes(mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }
}

impl std::ops::Deref for Wiped {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl std::fmt::Debug for Wiped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Wiped({} bytes)", self.bytes.len())
    }
}

impl Drop for Wiped {
    fn drop(&mut self) {
        #[cfg(test)]
        crate::join::wipe_hook::wiping(self.site, &self.bytes);
        zeroize::Zeroize::zeroize(&mut self.bytes);
    }
}
