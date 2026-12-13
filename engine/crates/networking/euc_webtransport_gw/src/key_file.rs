//! The deployment key's PEM, read into a buffer that never moves and is wiped on drop (TRAN-44).
//!
//! As `euc_online_svc::tls` reads its key (ONLN-20): the file's size is checked first, the read
//! is bounded to one byte past the cap into a buffer sized for that, so it never grows and leaves
//! no copy in an allocation it outgrew, and the bytes are wiped through `zeroize` when the value
//! drops, whether the pair parsed or not. `euc_tls` wipes the key's DER it parses (ONLN-27).

use std::io::Read as _;
use std::path::Path;

use crate::GatewayError;

/// The largest key file read: a PEM private key is a few KiB at most.
pub const MAX_KEY_FILE_BYTES: u64 = 64 * 1024;

/// A key file's bytes, wiped on drop.
pub struct KeyFile {
    bytes: Vec<u8>,
}

impl std::fmt::Debug for KeyFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyFile")
            .field("len", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

impl KeyFile {
    /// Reads `path`: a regular file of at most [`MAX_KEY_FILE_BYTES`], or an error naming it.
    pub fn read(path: &Path) -> Result<Self, GatewayError> {
        let fail = |what: &str| GatewayError::Config(format!("{}: {what}", path.display()));
        let file = std::fs::File::open(path).map_err(|e| fail(&e.to_string()))?;
        let meta = file.metadata().map_err(|e| fail(&e.to_string()))?;
        if !meta.is_file() {
            return Err(fail("is not a regular file"));
        }
        if meta.len() > MAX_KEY_FILE_BYTES {
            return Err(fail("is larger than 64 KiB"));
        }
        // Sized for the most it reads, so the buffer never moves (the file may grow between the
        // size check and the read; the bounded read catches that).
        let mut key = KeyFile {
            bytes: Vec::with_capacity(MAX_KEY_FILE_BYTES as usize + 1),
        };
        file.take(MAX_KEY_FILE_BYTES + 1)
            .read_to_end(&mut key.bytes)
            .map_err(|e| fail(&e.to_string()))?;
        if key.bytes.len() as u64 > MAX_KEY_FILE_BYTES {
            return Err(fail("is larger than 64 KiB"));
        }
        #[cfg(test)]
        hook::read(&key.bytes);
        Ok(key)
    }

    /// The PEM bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        // In place first, at its full length, so the test hook sees the buffer read, wiped.
        zeroize::Zeroize::zeroize(self.bytes.as_mut_slice());
        #[cfg(test)]
        hook::wiped(&self.bytes);
        zeroize::Zeroize::zeroize(&mut self.bytes);
    }
}

/// The test-only hook: the address and bytes of each key buffer on this thread, when read and
/// when wiped, so a test can check the buffer wiped is the buffer read (as `euc_tls`'s).
#[cfg(test)]
mod hook {
    use std::cell::RefCell;

    /// (address, length, every byte zero)
    pub(super) type Seen = (usize, usize, bool);

    thread_local! {
        static READ: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
        static WIPED: RefCell<Vec<Seen>> = const { RefCell::new(Vec::new()) };
    }

    fn seen(bytes: &[u8]) -> Seen {
        (
            bytes.as_ptr() as usize,
            bytes.len(),
            bytes.iter().all(|b| *b == 0),
        )
    }

    pub(super) fn read(bytes: &[u8]) {
        READ.with(|r| r.borrow_mut().push(seen(bytes)));
    }

    pub(super) fn wiped(bytes: &[u8]) {
        WIPED.with(|w| w.borrow_mut().push(seen(bytes)));
    }

    /// What was read and what was wiped since the last call.
    pub(super) fn take() -> (Vec<Seen>, Vec<Seen>) {
        (
            READ.with(|r| std::mem::take(&mut *r.borrow_mut())),
            WIPED.with(|w| std::mem::take(&mut *w.borrow_mut())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of `bytes` in its own folder under the system's temp folder.
    fn file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "euc-webtransport-gw-key-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("key.pem");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn the_key_file_buffer_is_wiped_on_drop() {
        let dev = euc_tls::webtransport_dev_certificate(&["localhost"]).unwrap();
        let path = file("wiped", dev.key_pem.as_bytes());
        hook::take();
        let key = KeyFile::read(&path).unwrap();
        assert_eq!(key.bytes(), dev.key_pem.as_bytes());
        let tls = euc_tls::QuicServerTls::from_pem(dev.cert_pem.as_bytes(), key.bytes(), &[b"h3"]);
        assert!(tls.is_ok(), "the pair parses from the read buffer");
        drop(key);
        let (read, wiped) = hook::take();
        assert_eq!(read.len(), 1);
        let (addr, len, zero) = read[0];
        assert!(len > 0 && !zero, "the buffer held the key");
        assert_eq!(wiped, [(addr, len, true)], "the same buffer, wiped in full");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn an_oversized_key_file_is_refused_after_a_bounded_read() {
        let path = file("big", &vec![b'k'; MAX_KEY_FILE_BYTES as usize + 1]);
        hook::take();
        let err = KeyFile::read(&path).unwrap_err();
        assert!(err.to_string().contains("larger than 64 KiB"), "{err}");
        let (read, _) = hook::take();
        assert!(read.is_empty(), "nothing is handed out");
        // At the cap it is read.
        std::fs::write(&path, vec![b'k'; MAX_KEY_FILE_BYTES as usize]).unwrap();
        assert_eq!(
            KeyFile::read(&path).unwrap().bytes().len() as u64,
            MAX_KEY_FILE_BYTES
        );
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_folder_is_not_a_key_file() {
        let path = file("folder", b"x");
        let err = KeyFile::read(path.parent().unwrap()).unwrap_err();
        assert!(err.to_string().contains("regular file"), "{err}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
