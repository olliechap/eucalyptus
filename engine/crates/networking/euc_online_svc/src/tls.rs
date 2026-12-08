//! TLS for the gRPC listener (ONLN-18; reviews/onln18-plan-review.md, C5 to C7).
//!
//! The certificate and key come from file paths only (`--tls-cert`, `--tls-key`), never an
//! environment variable or a setting. The key is read by [`read_tls_key_file`], whose rules fit a
//! Kubernetes Secret volume that rotates in place; the connect-token and join keys keep
//! `euc_online::read_key_file`'s stricter rules. [`reload`] rereads both files every
//! [`TLS_RELOAD_EVERY`] and swaps the pair only when their contents changed and the new pair
//! checks out; otherwise the old pair keeps serving.
//!
//! Nothing here logs a file's contents or a key: logs name which file failed, and a loaded
//! certificate's SHA-256 fingerprint and notAfter.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use euc_tls::{AsyncTlsServer, CertInfo};

/// How often the services reread the certificate and key files.
pub const TLS_RELOAD_EVERY: Duration = Duration::from_secs(60);

/// The largest TLS key or certificate file read.
pub const MAX_TLS_FILE_BYTES: u64 = 64 * 1024;

/// A loaded certificate within this long of its notAfter is warned about at each load.
pub const EXPIRY_WARNING: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The protocols the listener offers: gRPC over HTTP/2, and gRPC-Web over HTTP/1.1.
pub const ALPN: &[&[u8]] = &[b"h2", b"http/1.1"];

/// Where the pair is read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TlsFiles {
    pub cert: PathBuf,
    pub key: PathBuf,
}

/// A TLS file that could not be used. It names the path and the rule, never the bytes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("tls file {0}")]
pub struct TlsFileError(pub String);

/// The process's effective user and group, from `/proc/self/status` (Linux; the services run
/// there). Elsewhere `None`, and the key is refused.
fn effective_ids() -> Option<(u32, u32)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let field = |name: &str| -> Option<u32> {
        let line = status.lines().find(|l| l.starts_with(name))?;
        line.split_whitespace().nth(2)?.parse().ok()
    };
    Some((field("Uid:")?, field("Gid:")?))
}

/// Reads the TLS private key at `path` under the rules for a Kubernetes Secret volume (C7):
/// - it resolves, through any symlinks, to a regular file inside the given path's own directory,
///   so no link leaves the mount;
/// - no "other" permission bit is set;
/// - a group bit is allowed only when the file's group is the process's effective group, and
///   group write never;
/// - its owner is root or the process's user;
/// - it is at most [`MAX_TLS_FILE_BYTES`].
pub fn read_tls_key_file(path: &Path) -> Result<Vec<u8>, TlsFileError> {
    read_tls_key_file_as(path, effective_ids())
}

fn read_tls_key_file_as(path: &Path, ids: Option<(u32, u32)>) -> Result<Vec<u8>, TlsFileError> {
    read_checked(path, true, |meta| check_key_permissions(meta, ids), |_| {})
}

/// Opens `real`, already canonical, once and without following a final symlink. Non-blocking,
/// so a FIFO at the path cannot stall start-up or a reload before the kind check refuses it
/// (#438 recheck); a regular file reads as usual.
#[cfg(unix)]
fn open_once(real: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(real)
}

#[cfg(not(unix))]
fn open_once(real: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(real)
}

/// Whether the opened file is still inside `dir`: on Linux, by what the kernel says the open
/// descriptor names; elsewhere the no-follow open of the canonical path stands for it.
fn opened_inside(file: &std::fs::File, dir: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let link = format!("/proc/self/fd/{}", file.as_raw_fd());
        std::fs::read_link(link).is_ok_and(|named| named.starts_with(dir))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (file, dir);
        true
    }
}

/// Reads `path` through one open handle (#438 review, F1): the path is canonicalized and, when
/// `contained`, must be inside its own directory; it is opened once without following a link;
/// the opened file must still be inside the directory; every rule is checked on that handle's
/// metadata; and at most [`MAX_TLS_FILE_BYTES`] are read from it, more being refused.
/// `after_open` is a test hook, run between the checks and the read.
fn read_checked(
    path: &Path,
    contained: bool,
    rules: impl Fn(&std::fs::Metadata) -> Result<(), &'static str>,
    after_open: impl Fn(&Path),
) -> Result<Vec<u8>, TlsFileError> {
    use std::io::Read as _;
    let fail = |what: &str| TlsFileError(format!("{}: {what}", path.display()));
    let real = std::fs::canonicalize(path).map_err(|e| fail(&e.to_string()))?;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = std::fs::canonicalize(dir).map_err(|e| fail(&e.to_string()))?;
    if contained && !real.starts_with(&dir) {
        return Err(fail("links outside its directory"));
    }
    let file = open_once(&real).map_err(|e| fail(&e.to_string()))?;
    if contained && !opened_inside(&file, &dir) {
        return Err(fail("links outside its directory"));
    }
    let meta = file.metadata().map_err(|e| fail(&e.to_string()))?;
    if !meta.is_file() {
        return Err(fail("is not a regular file"));
    }
    if meta.len() > MAX_TLS_FILE_BYTES {
        return Err(fail("is larger than 64 KiB"));
    }
    rules(&meta).map_err(fail)?;
    after_open(&real);
    // Sized for the most it reads, so the buffer never moves and a key leaves no copy in an
    // allocation that grew (ONLN-20).
    let mut bytes = Vec::with_capacity(MAX_TLS_FILE_BYTES as usize + 1);
    file.take(MAX_TLS_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| fail(&e.to_string()))?;
    if bytes.len() as u64 > MAX_TLS_FILE_BYTES {
        zeroize::Zeroize::zeroize(&mut bytes);
        return Err(fail("is larger than 64 KiB"));
    }
    Ok(bytes)
}

#[cfg(unix)]
fn check_key_permissions(
    meta: &std::fs::Metadata,
    ids: Option<(u32, u32)>,
) -> Result<(), &'static str> {
    use std::os::unix::fs::MetadataExt;
    let Some((uid, gid)) = ids else {
        return Err("cannot tell the process's user and group");
    };
    let mode = meta.mode();
    if mode & 0o007 != 0 {
        return Err("others can reach it; it must be mode 0400, 0440 or 0600");
    }
    if mode & 0o020 != 0 {
        return Err("its group can write it");
    }
    if mode & 0o070 != 0 && meta.gid() != gid {
        return Err("a group other than the process's can read it");
    }
    if meta.uid() != 0 && meta.uid() != uid {
        return Err("it belongs to another user");
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_key_permissions(
    _meta: &std::fs::Metadata,
    _ids: Option<(u32, u32)>,
) -> Result<(), &'static str> {
    Err("TLS keys are read only on Unix")
}

/// Reads the certificate chain: public, so only its kind and size are checked, on the one
/// handle it is read from.
pub fn read_tls_cert_file(path: &Path) -> Result<Vec<u8>, TlsFileError> {
    read_checked(path, false, |_| Ok(()), |_| {})
}

/// Both files' bytes and the hash of their contents together.
struct Read {
    cert: Vec<u8>,
    key: Vec<u8>,
    hash: blake3::Hash,
}

/// The key's PEM is wiped once the pair is parsed or refused (ONLN-20).
impl Drop for Read {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.key);
    }
}

fn read_pair(files: &TlsFiles) -> Result<Read, TlsFileError> {
    let cert = read_tls_cert_file(&files.cert)?;
    let key = read_tls_key_file(&files.key)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(&(cert.len() as u64).to_le_bytes());
    hasher.update(&cert);
    hasher.update(&key);
    Ok(Read {
        hash: hasher.finalize(),
        cert,
        key,
    })
}

/// The certificate's expiry is a wall-clock date, so its warning reads the wall clock (as
/// `SystemClock` does for tokens); nothing here is simulation.
fn wall_clock() -> SystemTime {
    #[allow(clippy::disallowed_methods)]
    SystemTime::now()
}

/// Why the TLS pair could not be loaded at start.
#[derive(Debug, thiserror::Error)]
pub enum TlsLoadError {
    #[error("{0}")]
    File(#[from] TlsFileError),
    #[error("tls: {0}")]
    Pair(#[from] euc_tls::TlsError),
}

/// The pair as served, and the hash of the files it came from.
pub struct LoadedTls {
    pub server: AsyncTlsServer,
    hash: blake3::Hash,
}

impl std::fmt::Debug for LoadedTls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedTls")
            .field("server", &self.server)
            .finish_non_exhaustive()
    }
}

/// Loads the pair at start. A bad pair stops the service.
pub fn load(files: &TlsFiles) -> Result<LoadedTls, TlsLoadError> {
    let read = read_pair(files)?;
    let server = AsyncTlsServer::from_pem(&read.cert, &read.key, ALPN)?;
    log_loaded(server.info(), wall_clock());
    Ok(LoadedTls {
        server,
        hash: read.hash,
    })
}

fn log_loaded(info: CertInfo, now: SystemTime) {
    let fingerprint = info.fingerprint_hex();
    tracing::info!(
        sha256 = %fingerprint,
        not_after_unix_s = info.not_after_unix_s,
        "tls certificate loaded"
    );
    if expires_soon(info, now) {
        tracing::warn!(
            sha256 = %fingerprint,
            not_after_unix_s = info.not_after_unix_s,
            "the tls certificate expires within 7 days"
        );
    }
}

/// Whether `info`'s notAfter is within [`EXPIRY_WARNING`] of `now`, or past.
pub fn expires_soon(info: CertInfo, now: SystemTime) -> bool {
    let now_s = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    info.not_after_unix_s - now_s < EXPIRY_WARNING.as_secs() as i64
}

/// What one reload check did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reloaded {
    /// The files' contents are what is served.
    Unchanged,
    /// A new pair is served.
    Swapped(CertInfo),
    /// The files changed but could not be read, or the pair did not check out; the old pair
    /// keeps serving and the next check retries.
    Kept,
}

impl LoadedTls {
    /// One check: rereads both files and, when their contents changed, replaces the pair.
    pub fn check(&mut self, files: &TlsFiles) -> Reloaded {
        let read = match read_pair(files) {
            Ok(read) => read,
            Err(err) => {
                tracing::warn!(%err, "the tls files could not be read; the old pair is kept");
                return Reloaded::Kept;
            }
        };
        if read.hash == self.hash {
            return Reloaded::Unchanged;
        }
        match self.server.replace(&read.cert, &read.key) {
            Ok(info) => {
                self.hash = read.hash;
                log_loaded(info, wall_clock());
                Reloaded::Swapped(info)
            }
            Err(err) => {
                tracing::warn!(%err, "the new tls pair was refused; the old pair is kept");
                Reloaded::Kept
            }
        }
    }
}

/// Rereads the pair every `every` for as long as it runs. Spawn it beside the listener.
pub async fn reload(mut loaded: LoadedTls, files: TlsFiles, every: Duration) {
    let mut ticks = tokio::time::interval(every);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticks.tick().await;
    loop {
        ticks.tick().await;
        let _ = loaded.check(&files);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn dir() -> tempdir::Dir {
        tempdir::Dir::new()
    }

    /// A temporary directory removed on drop (no crate for it).
    mod tempdir {
        use std::path::{Path, PathBuf};
        pub struct Dir(PathBuf);
        impl Dir {
            pub fn new() -> Self {
                let mut name = [0u8; 8];
                // A unique test directory name, not sim code.
                #[allow(clippy::disallowed_methods)]
                getrandom::fill(&mut name).unwrap();
                let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
                let path = std::env::temp_dir().join(format!("euc-onln18-{hex}"));
                std::fs::create_dir(&path).unwrap();
                Self(path)
            }
            pub fn path(&self) -> &Path {
                &self.0
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    fn write(path: &Path, bytes: &[u8], mode: u32) {
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn me() -> (u32, u32) {
        effective_ids().expect("Linux")
    }

    /// The layout kubelet's atomic writer makes: `tls.key -> ..data/tls.key`,
    /// `..data -> ..2026_11_15_x`, the file in the timestamped directory, mode 0440.
    #[test]
    fn a_secret_volume_layout_is_read() {
        let d = dir();
        let stamp = d.path().join("..2026_11_15_12_00_00.1");
        std::fs::create_dir(&stamp).unwrap();
        write(&stamp.join("tls.key"), b"key", 0o440);
        symlink("..2026_11_15_12_00_00.1", d.path().join("..data")).unwrap();
        symlink("..data/tls.key", d.path().join("tls.key")).unwrap();
        assert_eq!(
            read_tls_key_file(&d.path().join("tls.key")).unwrap(),
            b"key"
        );
        for mode in [0o400, 0o600, 0o440] {
            write(&stamp.join("tls.key"), b"key", mode);
            assert!(
                read_tls_key_file(&d.path().join("tls.key")).is_ok(),
                "{mode:o}"
            );
        }
    }

    #[test]
    fn each_rule_refuses() {
        let d = dir();
        let key = d.path().join("tls.key");
        let (uid, gid) = me();
        let read = |ids| read_tls_key_file_as(&key, Some(ids)).unwrap_err().0;

        write(&key, b"key", 0o444);
        assert!(read((uid, gid)).contains("others can reach it"));
        write(&key, b"key", 0o460);
        assert!(read((uid, gid)).contains("group can write"));
        write(&key, b"key", 0o440);
        assert!(read((uid, gid + 1)).contains("group other than the process's"));
        write(&key, b"key", 0o400);
        if uid == 0 {
            // Root (as in ci) owns its files; give this one to another user to test the rule.
            std::os::unix::fs::chown(&key, Some(4321), None).unwrap();
            assert!(read((0, gid)).contains("another user"));
            std::os::unix::fs::chown(&key, Some(0), None).unwrap();
        } else {
            assert!(read((uid + 1, gid)).contains("another user"));
        }
        assert!(read_tls_key_file_as(&key, None).is_err(), "no ids: refused");

        write(&key, &vec![b'k'; 64 * 1024 + 1], 0o400);
        assert!(read((uid, gid)).contains("larger than 64 KiB"));

        let sub = d.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(read_tls_key_file(&sub)
            .unwrap_err()
            .0
            .contains("not a regular file"));

        // A link that leaves the directory, even to a file that would pass.
        let outside = dir();
        write(&outside.path().join("tls.key"), b"key", 0o400);
        let link = sub.join("tls.key");
        symlink(outside.path().join("tls.key"), &link).unwrap();
        assert!(read_tls_key_file(&link)
            .unwrap_err()
            .0
            .contains("outside its directory"));
    }

    /// #438 review F1: the rules and the read are on one handle. A file that grows past the cap
    /// after it passed is refused, and a file swapped in at the path after the open is never
    /// read: the bytes are the file that passed. The certificate reader reads the same way.
    #[test]
    fn the_checks_and_the_read_are_one_open_file() {
        let d = dir();
        let key = d.path().join("tls.key");
        let ids = Some(me());
        let rules = |meta: &std::fs::Metadata| check_key_permissions(meta, ids);
        let grow = |real: &Path| {
            let mut f = std::fs::OpenOptions::new().append(true).open(real).unwrap();
            std::io::Write::write_all(&mut f, &vec![b'k'; 70 * 1024]).unwrap();
        };
        write(&key, b"key", 0o600);
        let err = read_checked(&key, true, rules, grow).unwrap_err().0;
        assert!(err.contains("larger than 64 KiB"), "{err}");

        write(&key, b"the key that passed", 0o600);
        let swap = |real: &Path| {
            let other = real.with_file_name("swapped");
            write(&other, b"another file", 0o644);
            std::fs::rename(&other, real).unwrap();
        };
        let read = read_checked(&key, true, rules, swap).unwrap();
        assert_eq!(read, b"the key that passed");
        assert_eq!(std::fs::read(&key).unwrap(), b"another file");

        let cert = d.path().join("tls.crt");
        write(&cert, b"cert", 0o644);
        let err = read_checked(&cert, false, |_| Ok(()), grow).unwrap_err().0;
        assert!(err.contains("larger than 64 KiB"), "{err}");
        assert!(read_tls_cert_file(&cert)
            .unwrap_err()
            .0
            .contains("larger than 64 KiB"));
    }

    /// A FIFO at the key or certificate path is refused at once, never waited on.
    #[test]
    fn a_fifo_is_refused_without_blocking() {
        let d = dir();
        let fifo = d.path().join("tls.key");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        std::fs::set_permissions(&fifo, std::fs::Permissions::from_mode(0o600)).unwrap();
        let (done, wait) = std::sync::mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let key = read_tls_key_file(&path).map(|_| ());
            let cert = read_tls_cert_file(&path).map(|_| ());
            let _ = done.send((key, cert));
        });
        let (key, cert) = wait
            .recv_timeout(Duration::from_secs(5))
            .expect("reading a FIFO blocked");
        assert!(key.unwrap_err().0.contains("not a regular file"));
        assert!(cert.unwrap_err().0.contains("not a regular file"));
    }

    /// F1's containment check on the open descriptor: a file opened from another directory is
    /// not inside this one, though its name is the same.
    #[test]
    fn an_opened_file_outside_the_directory_is_refused() {
        let (inside, outside) = (dir(), dir());
        write(&inside.path().join("tls.key"), b"key", 0o600);
        write(&outside.path().join("tls.key"), b"key", 0o600);
        let canonical = |p: &Path| std::fs::canonicalize(p).unwrap();
        let here = canonical(inside.path());
        let file = open_once(&canonical(&inside.path().join("tls.key"))).unwrap();
        assert!(opened_inside(&file, &here));
        let file = open_once(&canonical(&outside.path().join("tls.key"))).unwrap();
        assert!(!opened_inside(&file, &here));
    }

    #[test]
    fn a_file_owned_by_root_with_the_process_group_is_read() {
        // Kubelet's files are root's with group fsGroup: allowed when that is the process's group.
        let d = dir();
        let key = d.path().join("tls.key");
        write(&key, b"key", 0o440);
        let (uid, gid) = me();
        let meta = std::fs::metadata(&key).unwrap();
        // Pretend the process is another user whose group owns the file, as in the pod.
        assert!(check_key_permissions(&meta, Some((uid + 1, gid))).is_err() || uid == 0);
        use std::os::unix::fs::MetadataExt;
        if meta.uid() == 0 {
            assert!(check_key_permissions(&meta, Some((uid + 1, gid))).is_ok());
        }
    }

    #[test]
    fn expiry_is_warned_within_seven_days() {
        let info = |not_after| CertInfo {
            fingerprint: [0; 32],
            not_after_unix_s: not_after,
        };
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        assert!(!expires_soon(info(1_000_000_000 + 8 * 86_400), now));
        assert!(expires_soon(info(1_000_000_000 + 6 * 86_400), now));
        assert!(expires_soon(info(999_999_000), now), "already past");
    }

    fn pair_files(d: &Path, cert: &euc_tls::SelfSigned) -> TlsFiles {
        let files = TlsFiles {
            cert: d.join("tls.crt"),
            key: d.join("tls.key"),
        };
        write(&files.cert, cert.cert_pem.as_bytes(), 0o444);
        write(&files.key, cert.key_pem.as_bytes(), 0o400);
        files
    }

    /// C5: a change swaps the pair; the same contents do nothing; a half file, a key that is not
    /// the leaf's, and an unreadable key keep the old pair, and the next check retries.
    #[test]
    fn a_reload_swaps_only_a_changed_pair_that_checks_out() {
        let d = dir();
        let first = euc_tls::self_signed(&["localhost"]).unwrap();
        let second = euc_tls::self_signed(&["localhost"]).unwrap();
        let files = pair_files(d.path(), &first);
        let mut loaded = load(&files).unwrap();
        let before = loaded.server.info();
        assert_eq!(loaded.check(&files), Reloaded::Unchanged);

        // A rewrite with the same bytes and a later mtime is unchanged; mtime means nothing.
        write(&files.cert, first.cert_pem.as_bytes(), 0o444);
        let later = wall_clock() + Duration::from_secs(3600);
        std::fs::File::open(&files.cert)
            .and_then(|f| f.set_modified(later))
            .unwrap();
        assert_eq!(loaded.check(&files), Reloaded::Unchanged);

        let half = &second.cert_pem.as_bytes()[..second.cert_pem.len() / 2];
        write(&files.cert, half, 0o444);
        assert_eq!(loaded.check(&files), Reloaded::Kept);
        write(&files.cert, second.cert_pem.as_bytes(), 0o444);
        assert_eq!(
            loaded.check(&files),
            Reloaded::Kept,
            "the first key with the second cert"
        );
        write(&files.key, second.key_pem.as_bytes(), 0o444);
        assert_eq!(loaded.check(&files), Reloaded::Kept, "an unreadable key");
        assert_eq!(loaded.server.info(), before);

        write(&files.key, second.key_pem.as_bytes(), 0o400);
        let Reloaded::Swapped(info) = loaded.check(&files) else {
            panic!("the second pair is swapped in");
        };
        assert_ne!(info.fingerprint, before.fingerprint);
        assert_eq!(loaded.server.info(), info);
        assert_eq!(loaded.check(&files), Reloaded::Unchanged);
    }

    #[test]
    fn a_bad_pair_at_start_is_refused() {
        let d = dir();
        let first = euc_tls::self_signed(&["localhost"]).unwrap();
        let second = euc_tls::self_signed(&["localhost"]).unwrap();
        let files = pair_files(d.path(), &first);
        write(&files.key, second.key_pem.as_bytes(), 0o400);
        let err = load(&files).unwrap_err().to_string();
        assert!(err.contains("does not match"), "{err}");
        assert!(!err.contains("PRIVATE"), "{err}");
    }
}
