//! A snapshot's files on disk (BUILD-10): a few pack files of zstd frames and an index.
//!
//! Each file is cut into frames of at most [`FRAME`] bytes, the largest window `euc_compress`
//! decodes, and compressed through it. Packs are written and read by several threads at once.
//! Every file's XXH64 checksum is in the index and checked on restore, so a damaged pack fails
//! the restore instead of handing Cargo a damaged file. XXH64 rather than blake3: this guards
//! against damage, not tampering (the cache folder is the user's own), and xtask runs in the dev
//! profile, where blake3's portable code hashes at about 20 MB/s.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

/// The most bytes of a file in one zstd frame.
pub const FRAME: usize = 128 * 1024;

/// The zstd level: fast, and target folders still shrink about threefold.
pub const LEVEL: u8 = 3;

/// One stored file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The path under the target folder, `/`-separated.
    pub path: String,
    pub exec: bool,
    /// Modification time, seconds and nanoseconds after the Unix epoch.
    pub secs: u64,
    pub nanos: u32,
    pub size: u64,
    pub hash: String,
    pub pack: u32,
    pub offset: u64,
    /// The compressed length of each frame, in order.
    pub frames: Vec<u32>,
    /// Whether the file belongs to a workspace (path) unit: kept only when the checkout matches.
    pub workspace: bool,
}

impl Entry {
    pub fn modified(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::new(self.secs, self.nanos)
    }

    fn packed_len(&self) -> u64 {
        self.frames.iter().map(|f| u64::from(*f)).sum()
    }
}

/// A file to store: its path under the target folder and whether it is a workspace unit's.
#[derive(Clone, Debug)]
pub struct Source {
    pub path: String,
    pub workspace: bool,
    pub size: u64,
}

fn pack_path(dir: &Path, pack: u32) -> PathBuf {
    dir.join(format!("pack-{pack}.bin"))
}

/// Writes `sources`, read from under `from`, into packs in `dir`, with `threads` writers.
/// Returns the entries in `sources`' order.
pub fn write(
    from: &Path,
    sources: &[Source],
    dir: &Path,
    threads: usize,
) -> Result<Vec<Entry>, String> {
    let threads = threads.clamp(1, 64);
    // Largest first, each to the least-loaded pack.
    let mut order: Vec<usize> = (0..sources.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(sources[*i].size));
    let mut loads = vec![0u64; threads];
    let mut assigned: Vec<Vec<usize>> = vec![Vec::new(); threads];
    for i in order {
        let pack = (0..threads).min_by_key(|p| loads[*p]).unwrap_or(0);
        loads[pack] += sources[i].size;
        assigned[pack].push(i);
    }
    let results: Vec<Result<Vec<(usize, Entry)>, String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = assigned
            .iter()
            .enumerate()
            .map(|(pack, items)| {
                scope.spawn(move || write_pack(from, sources, items, dir, pack as u32))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("a pack writer panicked".into()))
            })
            .collect()
    });
    let mut entries: Vec<Option<Entry>> = vec![None; sources.len()];
    for result in results {
        for (i, entry) in result? {
            entries[i] = Some(entry);
        }
    }
    Ok(entries.into_iter().flatten().collect())
}

fn write_pack(
    from: &Path,
    sources: &[Source],
    items: &[usize],
    dir: &Path,
    pack: u32,
) -> Result<Vec<(usize, Entry)>, String> {
    let path = pack_path(dir, pack);
    let file = File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = BufWriter::new(file);
    let mut offset = 0u64;
    let mut frame = Vec::new();
    let mut entries = Vec::with_capacity(items.len());
    for &i in items {
        let source = &sources[i];
        let full = from.join(&source.path);
        let meta = std::fs::metadata(&full).map_err(|e| format!("{}: {e}", full.display()))?;
        let bytes = std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))?;
        let since = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .unwrap_or_default();
        let mut frames = Vec::new();
        let start = offset;
        for chunk in bytes.chunks(FRAME) {
            frame.clear();
            euc_compress::compress_zstd(chunk, LEVEL, None, &mut frame)
                .map_err(|e| format!("{}: {e}", full.display()))?;
            out.write_all(&frame)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            offset += frame.len() as u64;
            frames.push(frame.len() as u32);
        }
        entries.push((
            i,
            Entry {
                path: source.path.clone(),
                exec: super::key::is_executable(&meta),
                secs: since.as_secs(),
                nanos: since.subsec_nanos(),
                size: bytes.len() as u64,
                hash: format!("{:016x}", xxh64(&bytes)),
                pack,
                offset: start,
                frames,
                workspace: source.workspace,
            },
        ));
    }
    out.flush()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    out.into_inner()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .sync_all()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(entries)
}

/// Restores `entries` from the packs in `dir` under `to`, each with the time `time_of` gives,
/// with `threads` readers. Every file's hash is checked.
pub fn read(
    dir: &Path,
    entries: &[&Entry],
    to: &Path,
    time_of: &(dyn Fn(&Entry) -> SystemTime + Sync),
    threads: usize,
) -> Result<(), String> {
    let threads = threads.clamp(1, 64);
    let mut shares: Vec<Vec<&Entry>> = vec![Vec::new(); threads];
    let mut loads = vec![0u64; threads];
    let mut order: Vec<&&Entry> = entries.iter().collect();
    order.sort_by_key(|e| std::cmp::Reverse(e.size));
    for entry in order {
        let t = (0..threads).min_by_key(|t| loads[*t]).unwrap_or(0);
        loads[t] += entry.size;
        shares[t].push(entry);
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = shares
            .iter()
            .map(|share| scope.spawn(move || read_share(dir, share, to, time_of)))
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("a pack reader panicked".into()))
            })
            .collect::<Result<Vec<()>, String>>()
    })
    .map(|_| ())
}

fn read_share(
    dir: &Path,
    share: &[&Entry],
    to: &Path,
    time_of: &(dyn Fn(&Entry) -> SystemTime + Sync),
) -> Result<(), String> {
    let mut packs: std::collections::BTreeMap<u32, File> = std::collections::BTreeMap::new();
    let mut decoder = euc_compress::BlockDecoder::new().map_err(|e| e.to_string())?;
    let mut packed = Vec::new();
    for entry in share {
        let pack = match packs.entry(entry.pack) {
            std::collections::btree_map::Entry::Occupied(o) => o.into_mut(),
            std::collections::btree_map::Entry::Vacant(v) => {
                let path = pack_path(dir, entry.pack);
                v.insert(File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?)
            }
        };
        let bad = |why: String| format!("snapshot file {}: {why}", entry.path);
        packed.resize(entry.packed_len() as usize, 0);
        pack.seek(SeekFrom::Start(entry.offset))
            .and_then(|_| pack.read_exact(&mut packed))
            .map_err(|e| bad(e.to_string()))?;
        let mut bytes = vec![0u8; entry.size as usize];
        let mut at = 0usize;
        for (n, len) in entry.frames.iter().enumerate() {
            let len = *len as usize;
            let start = n * FRAME;
            let end = (start + FRAME).min(bytes.len());
            if at + len > packed.len() || start >= end {
                return Err(bad("frames do not match its size".into()));
            }
            decoder
                .decompress_zstd(&packed[at..at + len], &mut bytes[start..end], None)
                .map_err(|e| bad(e.to_string()))?;
            at += len;
        }
        if entry.frames.len() != bytes.len().div_ceil(FRAME) {
            return Err(bad("frames do not match its size".into()));
        }
        if format!("{:016x}", xxh64(&bytes)) != entry.hash {
            return Err(bad("hash does not match: the snapshot is damaged".into()));
        }
        let path = to.join(&entry.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut file = File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        file.write_all(&bytes)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        set_exec(&file, entry.exec).map_err(|e| format!("{}: {e}", path.display()))?;
        file.set_modified(time_of(entry))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

const P1: u64 = 0x9E37_79B1_85EB_CA87;
const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const P3: u64 = 0x1656_67B1_9E37_79F9;
const P4: u64 = 0x85EB_CA77_C2B2_AE63;
const P5: u64 = 0x27D4_EB2F_1656_67C5;

fn xxh_round(acc: u64, input: u64) -> u64 {
    acc.wrapping_add(input.wrapping_mul(P2))
        .rotate_left(31)
        .wrapping_mul(P1)
}

fn xxh_merge(acc: u64, val: u64) -> u64 {
    (acc ^ xxh_round(0, val)).wrapping_mul(P1).wrapping_add(P4)
}

fn read_u64(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// XXH64 with seed 0.
pub fn xxh64(data: &[u8]) -> u64 {
    let mut stripes = data.chunks_exact(32);
    let mut h = if data.len() >= 32 {
        let mut v = [P1.wrapping_add(P2), P2, 0, 0u64.wrapping_sub(P1)];
        for stripe in &mut stripes {
            v[0] = xxh_round(v[0], read_u64(&stripe[0..8]));
            v[1] = xxh_round(v[1], read_u64(&stripe[8..16]));
            v[2] = xxh_round(v[2], read_u64(&stripe[16..24]));
            v[3] = xxh_round(v[3], read_u64(&stripe[24..32]));
        }
        let mut h = v[0]
            .rotate_left(1)
            .wrapping_add(v[1].rotate_left(7))
            .wrapping_add(v[2].rotate_left(12))
            .wrapping_add(v[3].rotate_left(18));
        for lane in v {
            h = xxh_merge(h, lane);
        }
        h
    } else {
        P5
    };
    h = h.wrapping_add(data.len() as u64);
    let mut rest = stripes.remainder();
    while rest.len() >= 8 {
        h ^= xxh_round(0, read_u64(rest));
        h = h.rotate_left(27).wrapping_mul(P1).wrapping_add(P4);
        rest = &rest[8..];
    }
    if rest.len() >= 4 {
        let k = u64::from(u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]));
        h ^= k.wrapping_mul(P1);
        h = h.rotate_left(23).wrapping_mul(P2).wrapping_add(P3);
        rest = &rest[4..];
    }
    for byte in rest {
        h ^= u64::from(*byte).wrapping_mul(P5);
        h = h.rotate_left(11).wrapping_mul(P1);
    }
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^ (h >> 32)
}

#[cfg(unix)]
fn set_exec(file: &File, exec: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if exec {
        file.set_permissions(std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_exec(_file: &File, _exec: bool) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_is_xxh64() {
        // Reference values of XXH64 with seed 0.
        assert_eq!(xxh64(b""), 0xEF46_DB37_51D8_E999);
        assert_eq!(xxh64(b"abc"), 0x44BC_2CF5_AD77_0999);
        // Every tail length past a stripe gives a distinct value.
        let data: Vec<u8> = (0..80u8).collect();
        let all: std::collections::BTreeSet<u64> = (0..=80).map(|n| xxh64(&data[..n])).collect();
        assert_eq!(all.len(), 81);
    }

    #[test]
    fn files_round_trip_with_modes_and_times_and_damage_is_refused() {
        let scratch = euc_verify_harness::scratch_dir("cache_archive_round_trip");
        let (from, packs, to) = (
            scratch.path().join("from"),
            scratch.path().join("packs"),
            scratch.path().join("to"),
        );
        for dir in [&from, &packs, &to] {
            std::fs::create_dir_all(dir).unwrap();
        }
        // Empty, small, exactly one frame, and several frames of mixed content.
        let big: Vec<u8> = (0..(FRAME * 3 + 17))
            .map(|i| (i * 7 % 251) as u8 ^ (i / 4096) as u8)
            .collect();
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("empty", Vec::new()),
            ("a/small.txt", b"hello".to_vec()),
            ("a/b/one", vec![9u8; FRAME]),
            ("big.bin", big),
        ];
        let old = SystemTime::UNIX_EPOCH + Duration::new(1_600_000_000, 123_456_789);
        let mut sources = Vec::new();
        for (path, bytes) in &files {
            let full = from.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(&full, bytes).unwrap();
            let file = File::options().write(true).open(&full).unwrap();
            file.set_modified(old).unwrap();
            if *path == "a/small.txt" {
                set_exec(&file, true).unwrap();
            }
            sources.push(Source {
                path: path.to_string(),
                workspace: *path == "big.bin",
                size: bytes.len() as u64,
            });
        }
        let entries = write(&from, &sources, &packs, 3).unwrap();
        assert_eq!(entries.len(), files.len());
        assert_eq!(entries[3].frames.len(), 4);
        assert!(entries[3].workspace && !entries[0].workspace);
        let refs: Vec<&Entry> = entries.iter().collect();
        read(&packs, &refs, &to, &|e| e.modified(), 2).unwrap();
        for (path, bytes) in &files {
            let full = to.join(path);
            assert_eq!(&std::fs::read(&full).unwrap(), bytes, "{path}");
            assert_eq!(std::fs::metadata(&full).unwrap().modified().unwrap(), old);
        }
        #[cfg(unix)]
        {
            let meta = std::fs::metadata(to.join("a/small.txt")).unwrap();
            assert!(super::super::key::is_executable(&meta));
        }

        // One flipped byte in the big file's last frame is refused, naming the file.
        let entry = &entries[3];
        let pack = pack_path(&packs, entry.pack);
        let mut data = std::fs::read(&pack).unwrap();
        let at = (entry.offset + entry.packed_len() - 3) as usize;
        data[at] ^= 0x55;
        std::fs::write(&pack, data).unwrap();
        let again = scratch.path().join("again");
        let err = read(&packs, &[entry], &again, &|e| e.modified(), 1).unwrap_err();
        assert!(err.contains("big.bin"), "{err}");
    }
}
