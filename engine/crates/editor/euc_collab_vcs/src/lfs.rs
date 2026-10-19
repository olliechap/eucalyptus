//! Git LFS: reading `git lfs lock`, `locks` and `locks --verify` replies, and a small cache of
//! what the remote last said, so the studio can show other people's locks without asking the
//! server on every frame.

use std::fs;
use std::path::{Path, PathBuf};

use euc_collab::locks::write_atomic;
use euc_collab::{LockInfo, LockKind};
use serde::{Deserialize, Serialize};

/// One lock as `git lfs ... --json` prints it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LfsLock {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub owner: Option<LfsOwner>,
    #[serde(default)]
    pub locked_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct LfsOwner {
    pub name: String,
}

impl LfsLock {
    pub fn owner_name(&self) -> String {
        self.owner
            .as_ref()
            .map_or_else(|| "someone".to_string(), |owner| owner.name.clone())
    }

    pub fn info(&self, mine: bool) -> LockInfo {
        LockInfo {
            path: PathBuf::from(&self.path),
            owner: self.owner_name(),
            since: self.locked_at.as_deref().and_then(rfc3339_seconds),
            kind: LockKind::Lfs,
            id: Some(self.id.clone()),
            mine,
        }
    }
}

#[derive(Deserialize)]
struct Verified {
    #[serde(default)]
    ours: Vec<LfsLock>,
    #[serde(default)]
    theirs: Vec<LfsLock>,
}

/// The lock `git lfs lock --json` made. Git LFS 3 prints a list, older versions one lock.
pub fn parse_lock(json: &[u8]) -> Option<LfsLock> {
    serde_json::from_slice::<LfsLock>(json)
        .ok()
        .or_else(|| parse_locks(json).into_iter().next())
}

/// `git lfs locks --json`: a list of locks.
pub fn parse_locks(json: &[u8]) -> Vec<LfsLock> {
    serde_json::from_slice(json).unwrap_or_default()
}

/// `git lfs locks --verify --json`: the caller's locks and everyone else's.
pub fn parse_verified(json: &[u8]) -> Option<(Vec<LfsLock>, Vec<LfsLock>)> {
    let verified: Verified = serde_json::from_slice(json).ok()?;
    Some((verified.ours, verified.theirs))
}

/// True when `git lfs` said the remote has no locking API, rather than that it could not be
/// reached.
pub fn says_unsupported(stderr: &str) -> bool {
    let lower = stderr.to_lowercase();
    [
        "not supported",
        "does not support",
        "locking api",
        "not implemented",
        "404",
        "501",
        "unsupported",
        "no lfs server",
    ]
    .iter()
    .any(|words| lower.contains(words))
}

/// True when `git lfs` said someone already holds the lock.
pub fn says_held(stderr: &str) -> bool {
    let lower = stderr.to_lowercase();
    lower.contains("already created lock")
        || lower.contains("lock exists")
        || lower.contains("409")
        || lower.contains("already locked")
}

/// `2016-05-17T15:49:06+00:00`, `...Z` or with fractions, in Unix seconds.
pub fn rfc3339_seconds(text: &str) -> Option<u64> {
    let text = text.trim();
    let (date, rest) = text.split_once(['T', 't', ' '])?;
    let mut ymd = date.split('-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (ymd.next()??, ymd.next()??, ymd.next()??);
    let time_end = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
    let (time, zone) = rest.split_at(time_end);
    let mut hms = time.split(':');
    let hour: i64 = hms.next()?.parse().ok()?;
    let minute: i64 = hms.next()?.parse().ok()?;
    let second: i64 = hms
        .next()
        .and_then(|s| s.split('.').next())
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let offset = match zone.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let mut parts = zone[1..].split(':');
            let hours: i64 = parts.next()?.parse().ok()?;
            let minutes: i64 = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0);
            let total = hours * 3600 + minutes * 60;
            if sign == '+' {
                total
            } else {
                -total
            }
        }
        _ => 0,
    };
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
    u64::try_from(seconds).ok()
}

/// What the remote last said about locks, kept in the shared git folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LfsCache {
    /// Remote URLs that said they have no locking API.
    #[serde(default)]
    pub unsupported: Vec<String>,
    /// Every lock on the remote at the last refresh.
    #[serde(default)]
    pub locks: Vec<CachedLock>,
    /// When that was, in Unix seconds.
    #[serde(default)]
    pub checked: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedLock {
    pub id: String,
    pub path: String,
    pub owner: String,
    pub since: Option<u64>,
    pub mine: bool,
}

impl CachedLock {
    pub fn info(&self) -> LockInfo {
        LockInfo {
            path: PathBuf::from(&self.path),
            owner: self.owner.clone(),
            since: self.since,
            kind: LockKind::Lfs,
            id: Some(self.id.clone()),
            mine: self.mine,
        }
    }

    pub fn of(info: &LockInfo) -> Self {
        Self {
            id: info.id.clone().unwrap_or_default(),
            path: info.path.to_string_lossy().replace('\\', "/"),
            owner: info.owner.clone(),
            since: info.since,
            mine: info.mine,
        }
    }
}

impl LfsCache {
    /// Inside the git common folder. Only a cache of the server's last answer, so the one an
    /// older studio left at `meridian/lfs-locks.ron` is not read.
    pub const FILE: &'static str = "eucalyptus/lfs-locks.ron";

    pub fn read(common_dir: &Path) -> Self {
        fs::read_to_string(common_dir.join(Self::FILE))
            .ok()
            .and_then(|text| euc_reflect::from_ron(&text).ok())
            .unwrap_or_default()
    }

    pub fn write(&self, common_dir: &Path) -> std::io::Result<()> {
        let path = common_dir.join(Self::FILE);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let text = euc_reflect::to_ron(self)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
        write_atomic(&path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_replies_read() {
        let lock = parse_lock(
            br#"{"id":"7","path":"art/rock.mtex","owner":{"name":"Sam"},"locked_at":"2016-05-17T15:49:06+00:00"}"#,
        )
        .unwrap();
        let info = lock.info(true);
        assert_eq!(
            parse_lock(br#"[{"id":"7","path":"art/rock.mtex","owner":{"name":"Sam"}}]"#),
            Some(LfsLock {
                id: "7".into(),
                path: "art/rock.mtex".into(),
                owner: Some(LfsOwner { name: "Sam".into() }),
                locked_at: None,
            })
        );
        assert_eq!(info.owner, "Sam");
        assert_eq!(info.since, Some(1_463_500_146));
        assert_eq!(info.kind, LockKind::Lfs);
        let locks = parse_locks(br#"[{"id":"1","path":"a.mtex","owner":{"name":"Ollie"}}]"#);
        assert_eq!(locks[0].owner_name(), "Ollie");
        assert!(parse_locks(b"not json").is_empty());
        let (ours, theirs) = parse_verified(
            br#"{"ours":[{"id":"1","path":"a.mtex"}],"theirs":[{"id":"2","path":"b.mtex","owner":{"name":"Ollie"}}],"next_cursor":""}"#,
        )
        .unwrap();
        assert_eq!((ours.len(), theirs.len()), (1, 1));
        assert_eq!(ours[0].owner_name(), "someone");
    }

    #[test]
    fn times_and_server_words_read() {
        assert_eq!(rfc3339_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            rfc3339_seconds("2016-05-17T15:49:06.123Z"),
            Some(1_463_500_146)
        );
        assert_eq!(
            rfc3339_seconds("2016-05-17T17:49:06+02:00"),
            Some(1_463_500_146)
        );
        assert_eq!(rfc3339_seconds("yesterday"), None);
        assert!(says_unsupported(
            "Remote \"origin\" does not support the Git LFS locking API."
        ));
        assert!(!says_unsupported("dial tcp: connection refused"));
        assert!(says_held("Lock exists"));
    }

    #[test]
    fn the_cache_round_trips() {
        let dir = std::env::temp_dir().join(format!("euc-collab-lfs-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(LfsCache::read(&dir), LfsCache::default());
        let cache = LfsCache {
            unsupported: vec!["/srv/repo.git".into()],
            locks: vec![CachedLock {
                id: "3".into(),
                path: "a.mtex".into(),
                owner: "Ollie".into(),
                since: Some(5),
                mine: false,
            }],
            checked: Some(9),
        };
        cache.write(&dir).unwrap();
        assert_eq!(LfsCache::read(&dir), cache);
        assert_eq!(CachedLock::of(&cache.locks[0].info()), cache.locks[0]);
        let _ = fs::remove_dir_all(&dir);
    }
}
