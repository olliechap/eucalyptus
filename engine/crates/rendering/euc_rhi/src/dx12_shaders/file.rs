//! The file Direct3D 12's compiled shaders are kept in (`.dxbc`, RHI-54).
//!
//! Layout, little-endian:
//!
//! | Offset | Field |
//! |---|---|
//! | 0 | magic `EDXS` |
//! | 4 | format version `u16`, reserved `u16` |
//! | 8 | context hash, 32 bytes: the compiler, its flags, `wgpu` and the device |
//! | 40 | shader count `u32`, pipeline count `u32` |
//! | 48 | shaders: key, 32 bytes; hash of the code, 32 bytes; length `u32`; the code |
//! | … | pipelines: hash, 32 bytes; stage count `u32` (1 or 2); each stage's shader key |
//! | end − 32 | BLAKE3 of everything before it |
//!
//! Anything that does not match drops the whole file, and the shaders compile again.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

const MAGIC: &[u8; 4] = b"EDXS";
/// Bumped whenever the layout above changes; an older file is dropped.
const FORMAT_VERSION: u16 = 1;
const HEADER_BYTES: usize = 48;
/// The most the file may hold: a larger one is not read, and [`Contents::trim`] keeps under it.
pub(crate) const MAX_BYTES: usize = 64 << 20;

/// A BLAKE3 hash.
pub(crate) type Hash = [u8; 32];

pub(crate) fn hash(bytes: &[u8]) -> Hash {
    *blake3::hash(bytes).as_bytes()
}

/// One shader's compiled code.
#[derive(Clone)]
pub(crate) struct Shader {
    pub code: Arc<[u8]>,
    /// Loaded or stored this run, so it goes last when the file is full.
    pub used: bool,
}

/// The shaders by key, and the pipelines `wgpu` accepted, each with its stages' shaders.
#[derive(Default)]
pub(crate) struct Contents {
    pub shaders: HashMap<Hash, Shader>,
    pub pipelines: HashMap<Hash, Vec<Hash>>,
}

/// Whether `code` is a compiled shader as far as its header says: `DXBC`, and the length it
/// gives is its own.
pub(crate) fn is_container(code: &[u8]) -> bool {
    code.len() >= 32 && &code[..4] == b"DXBC" && code[24..28] == (code.len() as u32).to_le_bytes()
}

impl Contents {
    fn bytes(&self) -> usize {
        let shaders: usize = self.shaders.values().map(|s| s.code.len() + 68).sum();
        HEADER_BYTES + 32 + shaders + self.pipelines.len() * 100
    }

    /// Drops what this run did not use, then everything, until the file is under `most` bytes.
    pub(crate) fn trim(&mut self, most: usize) {
        if self.bytes() <= most {
            return;
        }
        self.shaders.retain(|_, shader| shader.used);
        let shaders = &self.shaders;
        self.pipelines
            .retain(|_, stages| stages.iter().all(|key| shaders.contains_key(key)));
        if self.bytes() > most {
            *self = Self::default();
        }
    }

    pub(crate) fn encode(&self, context: &Hash) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.bytes());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&[0; 2]);
        out.extend_from_slice(context);
        out.extend_from_slice(&(self.shaders.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.pipelines.len() as u32).to_le_bytes());
        // Sorted, so the same contents are the same file.
        let mut shaders: Vec<_> = self.shaders.iter().collect();
        shaders.sort_by_key(|(key, _)| **key);
        for (key, shader) in shaders {
            out.extend_from_slice(key);
            out.extend_from_slice(&hash(&shader.code));
            out.extend_from_slice(&(shader.code.len() as u32).to_le_bytes());
            out.extend_from_slice(&shader.code);
        }
        let mut pipelines: Vec<_> = self.pipelines.iter().collect();
        pipelines.sort();
        for (key, stages) in pipelines {
            out.extend_from_slice(key);
            out.extend_from_slice(&(stages.len() as u32).to_le_bytes());
            for stage in stages {
                out.extend_from_slice(stage);
            }
        }
        let sum = hash(&out);
        out.extend_from_slice(&sum);
        out
    }

    /// Reads what [`Self::encode`] wrote for the same `context`; `None` for anything else.
    pub(crate) fn decode(bytes: &[u8], context: &Hash) -> Option<Self> {
        if bytes.len() > MAX_BYTES || bytes.len() < HEADER_BYTES + 32 {
            return None;
        }
        let (body, sum) = bytes.split_at(bytes.len() - 32);
        if hash(body) != *sum {
            return None;
        }
        let mut reader = Reader(body);
        if reader.take(4)? != MAGIC
            || reader.take(2)? != FORMAT_VERSION.to_le_bytes()
            || reader.take(2)? != [0; 2]
            || reader.hash()? != *context
        {
            return None;
        }
        let (shaders, pipelines) = (reader.u32()?, reader.u32()?);
        let mut contents = Self::default();
        for _ in 0..shaders {
            let key = reader.hash()?;
            let sum = reader.hash()?;
            let len = reader.u32()? as usize;
            let code = reader.take(len)?;
            if hash(code) != sum || !is_container(code) {
                return None;
            }
            let shader = Shader {
                code: code.into(),
                used: false,
            };
            contents.shaders.insert(key, shader);
        }
        for _ in 0..pipelines {
            let key = reader.hash()?;
            let count = reader.u32()?;
            if !(1..=2).contains(&count) {
                return None;
            }
            let stages: Vec<Hash> = (0..count).map(|_| reader.hash()).collect::<Option<_>>()?;
            if !stages.iter().all(|s| contents.shaders.contains_key(s)) {
                return None;
            }
            contents.pipelines.insert(key, stages);
        }
        reader.0.is_empty().then_some(contents)
    }
}

/// Takes bytes off the front, `None` when there are too few.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(head)
    }

    fn hash(&mut self) -> Option<Hash> {
        self.take(32)?.try_into().ok()
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// Reads the file at `path`: `Ok(None)` when there is none, `Err` when it is not to be used.
pub(crate) fn load(path: &Path, context: &Hash) -> Result<Option<Contents>, String> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_BYTES as u64 => return Err("it is too large".into()),
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.to_string()),
    }
    let bytes = std::fs::read(path).map_err(|err| err.to_string())?;
    Contents::decode(&bytes, context)
        .map(Some)
        .ok_or_else(|| "it is damaged, or another compiler or device wrote it".into())
}

/// The context the fuzz seeds and the tests' files carry.
#[cfg(any(test, feature = "fuzzing"))]
const FUZZ_CONTEXT: Hash = [7; 32];

/// The fuzz target's entry (`engine/fuzz`, `dx12_shaders_decode`): decodes `bytes` as given, then
/// with the checksum put right. Neither may panic, and what is accepted survives [`Contents::encode`].
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn fuzz_decode(bytes: &[u8]) {
    let _ = Contents::decode(bytes, &FUZZ_CONTEXT);
    let mut sealed = bytes.to_vec();
    if let Some(at) = sealed.len().checked_sub(32) {
        let sum = hash(&sealed[..at]);
        sealed[at..].copy_from_slice(&sum);
    }
    if let Some(contents) = Contents::decode(&sealed, &FUZZ_CONTEXT) {
        let encoded = contents.encode(&FUZZ_CONTEXT);
        let again = Contents::decode(&encoded, &FUZZ_CONTEXT).expect("what encode wrote");
        assert_eq!(again.encode(&FUZZ_CONTEXT), encoded);
    }
}

/// The seed files under `engine/fuzz/seeds/dx12_shaders_decode/`, by name.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) fn fuzz_seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut contents = Contents::default();
    let empty = contents.encode(&FUZZ_CONTEXT);
    let other = contents.encode(&[8; 32]);
    for n in 1..4u8 {
        let shader = Shader {
            code: sample_code(n).into(),
            used: true,
        };
        contents.shaders.insert([n; 32], shader);
    }
    let shaders = contents.encode(&FUZZ_CONTEXT);
    contents.pipelines.insert([10; 32], vec![[1; 32], [2; 32]]);
    contents.pipelines.insert([11; 32], vec![[3; 32]]);
    vec![
        ("empty.dxbc", empty),
        ("other_context.dxbc", other),
        ("shaders.dxbc", shaders),
        ("pipelines.dxbc", contents.encode(&FUZZ_CONTEXT)),
    ]
}

/// Bytes with a compiled shader's header.
#[cfg(any(test, feature = "fuzzing"))]
fn sample_code(n: u8) -> Vec<u8> {
    let mut code = vec![n; 40 + usize::from(n)];
    code[..4].copy_from_slice(b"DXBC");
    let len = (code.len() as u32).to_le_bytes();
    code[24..28].copy_from_slice(&len);
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Contents {
        let seeds = fuzz_seeds();
        Contents::decode(&seeds[3].1, &FUZZ_CONTEXT).expect("the seed decodes")
    }

    #[test]
    fn a_file_reads_back_and_the_same_contents_are_the_same_file() {
        let contents = sample();
        assert_eq!(contents.shaders.len(), 3);
        assert_eq!(contents.pipelines[&[10; 32]], vec![[1; 32], [2; 32]]);
        assert_eq!(&*contents.shaders[&[2; 32]].code, sample_code(2));
        assert_eq!(contents.encode(&FUZZ_CONTEXT), fuzz_seeds()[3].1);
    }

    #[test]
    fn fuzz_seeds_are_current() {
        crate::pso_disk::check_seeds("dx12_shaders_decode", &fuzz_seeds(), fuzz_decode);
    }

    /// Every byte of the file matters: a flipped bit or a cut anywhere drops it.
    #[test]
    fn a_damaged_cut_or_foreign_file_is_dropped() {
        let good = sample().encode(&FUZZ_CONTEXT);
        // Miri takes minutes for them all.
        let step = if cfg!(miri) { 37 } else { 1 };
        for at in (0..good.len()).step_by(step) {
            let mut bad = good.clone();
            bad[at] ^= 1;
            assert!(Contents::decode(&bad, &FUZZ_CONTEXT).is_none(), "byte {at}");
            fuzz_decode(&bad);
            assert!(Contents::decode(&good[..at], &FUZZ_CONTEXT).is_none());
        }
        assert!(
            Contents::decode(&good, &[8; 32]).is_none(),
            "another compiler"
        );
    }

    #[test]
    fn code_that_is_not_a_compiled_shader_is_refused() {
        let good = sample_code(1);
        assert!(is_container(&good));
        assert!(!is_container(&good[..good.len() - 1]), "cut");
        assert!(!is_container(&good[..20]), "short");
        assert!(!is_container(&[0; 64]));
    }

    #[test]
    fn a_full_file_loses_what_this_run_did_not_use() {
        let mut contents = sample();
        let whole = contents.bytes();
        contents.trim(whole);
        assert_eq!(contents.shaders.len(), 3, "it fits");
        contents.shaders.get_mut(&[3; 32]).expect("third").used = true;
        contents.trim(whole - 1);
        assert_eq!(contents.shaders.len(), 1);
        assert_eq!(contents.pipelines.len(), 1, "its pipeline stays");
        contents.trim(10);
        assert!(contents.shaders.is_empty() && contents.pipelines.is_empty());
    }
}
