//! Content-defined chunking (FastCDC v2020) into a content-addressed store keyed by blake3.
//!
//! Chunks are the patch unit, not whole files. Boundaries depend only on the bytes, the pinned
//! algorithm and the sizes in [`ChunkParams`], so an edit inside a file reshapes only the chunks
//! around it. The store layout is the spec's: `chunks/aa/bb/<hex hash>`.

use std::io::Write;
use std::path::{Path, PathBuf};

use fastcdc::v2020::{Normalization, StreamCDC};

use crate::manifest::CDC_ALGORITHM;
use crate::{ChunkParams, ChunkRef, Digest, PackageError};

/// A content-addressed chunk folder.
#[derive(Clone, Debug)]
pub struct ChunkStore {
    root: PathBuf,
    params: ChunkParams,
}

impl ChunkStore {
    /// Opens (and creates) a store under `root`.
    pub fn open(root: &Path, params: ChunkParams) -> Result<Self, PackageError> {
        check_params(&params)?;
        let chunks = root.join("chunks");
        std::fs::create_dir_all(&chunks).map_err(|err| PackageError::io(&chunks, err))?;
        Ok(Self {
            root: root.to_path_buf(),
            params,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn params(&self) -> &ChunkParams {
        &self.params
    }

    /// Where a chunk lives: `chunks/aa/bb/<hex>`.
    pub fn chunk_path(&self, hash: &Digest) -> PathBuf {
        let hex = hash.to_hex();
        self.root
            .join("chunks")
            .join(&hex[..2])
            .join(&hex[2..4])
            .join(hex)
    }

    pub fn has(&self, hash: &Digest) -> bool {
        self.chunk_path(hash).is_file()
    }

    /// Chunks a file and stores every chunk the store does not have yet.
    pub fn ingest_file(&self, path: &Path) -> Result<Vec<ChunkRef>, PackageError> {
        let mut refs = Vec::new();
        for_each_chunk(&self.params, path, |chunk, data| {
            let target = self.chunk_path(&chunk.hash);
            if !target.is_file() {
                crate::write_atomic(&target, data)?;
            }
            refs.push(chunk);
            Ok(())
        })?;
        Ok(refs)
    }

    /// Stores a chunk fetched from elsewhere, after checking it is the chunk asked for.
    pub fn put(&self, chunk: &ChunkRef, bytes: &[u8]) -> Result<(), PackageError> {
        if bytes.len() != chunk.size as usize || Digest::of(bytes) != chunk.hash {
            return Err(PackageError::Chunk(chunk.hash.to_hex()));
        }
        crate::write_atomic(&self.chunk_path(&chunk.hash), bytes)
    }

    /// Whether the store holds the chunk with the right bytes. A damaged copy is removed, so
    /// the next fetch replaces it.
    pub fn has_valid(&self, chunk: &ChunkRef) -> bool {
        match self.read(&chunk.hash) {
            Ok(bytes) if bytes.len() == chunk.size as usize => true,
            _ => {
                let _ = std::fs::remove_file(self.chunk_path(&chunk.hash));
                false
            }
        }
    }

    /// A chunk's bytes, checked against its hash.
    pub fn read(&self, hash: &Digest) -> Result<Vec<u8>, PackageError> {
        let bytes =
            std::fs::read(self.chunk_path(hash)).map_err(|_| PackageError::Chunk(hash.to_hex()))?;
        if Digest::of(&bytes) != *hash {
            return Err(PackageError::Chunk(hash.to_hex()));
        }
        Ok(bytes)
    }

    /// Rebuilds a file from its chunks into `dest`, then checks the whole file's hash and
    /// size. Nothing is left at `dest` when a check fails.
    pub fn restore_file(
        &self,
        chunks: &[ChunkRef],
        expected: Digest,
        size: u64,
        dest: &Path,
    ) -> Result<(), PackageError> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|err| PackageError::io(parent, err))?;
        }
        let tmp = crate::sibling(dest, ".part");
        let result = (|| {
            let mut file =
                std::fs::File::create(&tmp).map_err(|err| PackageError::io(&tmp, err))?;
            let mut hasher = blake3::Hasher::new();
            let mut written = 0u64;
            for chunk in chunks {
                let bytes = self.read(&chunk.hash)?;
                if bytes.len() != chunk.size as usize {
                    return Err(PackageError::Chunk(chunk.hash.to_hex()));
                }
                hasher.update(&bytes);
                file.write_all(&bytes)
                    .map_err(|err| PackageError::io(&tmp, err))?;
                written += bytes.len() as u64;
            }
            file.sync_all().map_err(|err| PackageError::io(&tmp, err))?;
            if written != size || Digest(*hasher.finalize().as_bytes()) != expected {
                return Err(PackageError::FileMismatch(dest.display().to_string()));
            }
            std::fs::rename(&tmp, dest).map_err(|err| PackageError::io(dest, err))
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }
}

/// Chunks a file without storing anything: the chunk list a manifest records.
pub fn chunk_file(params: &ChunkParams, path: &Path) -> Result<Vec<ChunkRef>, PackageError> {
    Ok(scan_file(params, path)?.0)
}

/// One pass over a file: its chunks, its blake3 hash and its length.
pub fn scan_file(
    params: &ChunkParams,
    path: &Path,
) -> Result<(Vec<ChunkRef>, Digest, u64), PackageError> {
    let mut refs = Vec::new();
    let mut hasher = blake3::Hasher::new();
    let mut size = 0u64;
    for_each_chunk(params, path, |chunk, data| {
        hasher.update(data);
        size += data.len() as u64;
        refs.push(chunk);
        Ok(())
    })?;
    Ok((refs, Digest(*hasher.finalize().as_bytes()), size))
}

/// Chunks bytes in memory. Same boundaries as [`chunk_file`] on a file with these bytes.
pub fn chunk_bytes(params: &ChunkParams, data: &[u8]) -> Result<Vec<ChunkRef>, PackageError> {
    check_params(params)?;
    let mut refs = Vec::new();
    for chunk in cdc(params, data) {
        let chunk = chunk.map_err(|err| PackageError::Invalid(err.to_string()))?;
        refs.push(ChunkRef {
            hash: Digest::of(&chunk.data),
            size: chunk.length as u32,
        });
    }
    Ok(refs)
}

fn for_each_chunk(
    params: &ChunkParams,
    path: &Path,
    mut each: impl FnMut(ChunkRef, &[u8]) -> Result<(), PackageError>,
) -> Result<(), PackageError> {
    check_params(params)?;
    let file = std::fs::File::open(path).map_err(|err| PackageError::io(path, err))?;
    for chunk in cdc(params, std::io::BufReader::with_capacity(1 << 20, file)) {
        let chunk = chunk.map_err(|err| PackageError::Io {
            path: path.display().to_string(),
            message: err.to_string(),
        })?;
        let chunk_ref = ChunkRef {
            hash: Digest::of(&chunk.data),
            size: chunk.length as u32,
        };
        each(chunk_ref, &chunk.data)?;
    }
    Ok(())
}

/// The one place the chunker is configured. Normalization level 1 is part of the pin.
fn cdc<R: std::io::Read>(params: &ChunkParams, source: R) -> StreamCDC<R> {
    StreamCDC::with_level(
        source,
        params.min as usize,
        params.avg as usize,
        params.max as usize,
        Normalization::Level1,
    )
}

fn check_params(params: &ChunkParams) -> Result<(), PackageError> {
    if params.algorithm != CDC_ALGORITHM {
        return Err(PackageError::Invalid(format!(
            "chunking algorithm {:?} is not the pinned {CDC_ALGORITHM}",
            params.algorithm
        )));
    }
    let even = [params.min, params.avg, params.max]
        .iter()
        .all(|size| size.is_multiple_of(2));
    let ordered = 64 <= params.min && params.min <= params.avg && params.avg <= params.max;
    if !even || !ordered || params.max > 16 * 1024 * 1024 || params.avg < 256 {
        return Err(PackageError::Invalid(format!(
            "chunk sizes {}/{}/{} are outside what FastCDC v2020 accepts",
            params.min, params.avg, params.max
        )));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Deterministic pseudo-random bytes (xorshift64*), the same on every machine.
    pub(crate) fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed | 1;
        (0..len)
            .map(|_| {
                state ^= state >> 12;
                state ^= state << 25;
                state ^= state >> 27;
                (state.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8
            })
            .collect()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("euc-package-chunk-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn boundaries_are_pinned_for_the_default_parameters() {
        // Golden: if a fastcdc upgrade or a parameter change moves these cuts, every shipped
        // chunk would change. That needs a person's review, not a silent update.
        let data = noise(2 * 1024 * 1024, 0x5eed);
        let refs = chunk_bytes(&ChunkParams::default(), &data).unwrap();
        let sizes: Vec<u32> = refs.iter().map(|chunk| chunk.size).collect();
        assert_eq!(
            sizes.iter().map(|size| u64::from(*size)).sum::<u64>(),
            data.len() as u64
        );
        assert_eq!(sizes, GOLDEN_SIZES);
        let list = Digest::of_parts(refs.iter().map(|chunk| chunk.hash.0.as_slice()));
        assert_eq!(list.to_hex(), GOLDEN_LIST);
        for chunk in &refs[..refs.len() - 1] {
            assert!((32 * 1024..=512 * 1024).contains(&chunk.size));
        }
    }

    const GOLDEN_SIZES: [u32; 12] = [
        138164, 262014, 158411, 141835, 165132, 179281, 245230, 169846, 272056, 108558, 242655,
        13970,
    ];
    const GOLDEN_LIST: &str = "1790830898b1c47febd3f1f57fab7de906c2f68cc634879e30e12732b272387d";

    #[test]
    fn file_and_memory_chunking_agree_and_the_store_dedups() {
        let dir = temp_dir("store");
        let data = noise(900_000, 7);
        let path = dir.join("a.bin");
        std::fs::write(&path, &data).unwrap();
        let params = ChunkParams::from_avg_kib(32).unwrap();
        let in_memory = chunk_bytes(&params, &data).unwrap();
        assert_eq!(chunk_file(&params, &path).unwrap(), in_memory);
        let (_, hash, size) = scan_file(&params, &path).unwrap();
        assert_eq!((hash, size), (Digest::of(&data), data.len() as u64));
        let store = ChunkStore::open(&dir.join("store"), params).unwrap();
        let first = store.ingest_file(&path).unwrap();
        assert_eq!(first, in_memory);
        assert_eq!(store.ingest_file(&path).unwrap(), first);
        let hex = first[0].hash.to_hex();
        let expected = dir
            .join("store/chunks")
            .join(&hex[..2])
            .join(&hex[2..4])
            .join(&hex);
        assert!(expected.is_file());
        let restored = dir.join("out/a.bin");
        store
            .restore_file(&first, Digest::of(&data), data.len() as u64, &restored)
            .unwrap();
        assert_eq!(std::fs::read(&restored).unwrap(), data);

        std::fs::write(store.chunk_path(&first[1].hash), b"corrupt").unwrap();
        assert!(matches!(
            store.read(&first[1].hash),
            Err(PackageError::Chunk(_))
        ));
        let again = dir.join("out/b.bin");
        assert!(store
            .restore_file(&first, Digest::of(&data), data.len() as u64, &again)
            .is_err());
        assert!(!again.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edit_reshapes_only_nearby_chunks() {
        let params = ChunkParams::default();
        let data = noise(10 * 1024 * 1024, 99);
        let mut edited = data.clone();
        edited[5 * 1024 * 1024] ^= 0xff;
        let before = chunk_bytes(&params, &data).unwrap();
        let after = chunk_bytes(&params, &edited).unwrap();
        let known: std::collections::HashSet<Digest> =
            before.iter().map(|chunk| chunk.hash).collect();
        let new_bytes: u64 = after
            .iter()
            .filter(|chunk| !known.contains(&chunk.hash))
            .map(|chunk| u64::from(chunk.size))
            .sum();
        assert!(new_bytes > 0);
        assert!(
            new_bytes <= 2 * u64::from(params.max),
            "{new_bytes} new bytes"
        );
        assert!(chunk_bytes(
            &ChunkParams {
                algorithm: "other".into(),
                ..params
            },
            &data
        )
        .is_err());
    }
}
