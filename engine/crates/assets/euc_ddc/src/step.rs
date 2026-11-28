//! Cook steps: a pure function of declared inputs, keyed, cached and double-cooked.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::cache::{DdcError, DerivedDataCache};
use crate::key::CacheKey;

/// How far a step's output bytes can be trusted to repeat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Determinism {
    /// The same bytes on every machine. The default, and what every step should be.
    #[default]
    Strict,
    /// The same bytes on one kind of host only (a third-party float encoder). The runner's host
    /// tag goes into the key, so one host never serves another's bytes.
    PerHost,
}

/// One cook or bake step: a named, versioned, pure function from its inputs to bytes.
///
/// Everything the output depends on goes through [`StepInputs`]: the runner keys the step on
/// its name, its version and every input, so a value read from anywhere else (a field of the
/// step, a file, the clock, the environment) is an input the cache does not know about. Bump
/// [`version`](Self::version) whenever the output for the same inputs changes.
pub trait CookStep: Send + Sync {
    /// A stable name, such as `euc.geometry.clusters`.
    fn name(&self) -> &'static str;
    fn version(&self) -> u32;
    fn determinism(&self) -> Determinism {
        Determinism::Strict
    }
    /// Cooks the inputs `ctx` holds. An `Err` is a content error with a reason for a person.
    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String>;
}

/// A step's declared inputs, by name. Each is hashed into the step's key.
#[derive(Clone, Debug, Default)]
pub struct StepInputs<'a> {
    inputs: BTreeMap<&'a str, &'a [u8]>,
}

impl<'a> StepInputs<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an input; a second input of the same name replaces the first.
    pub fn with(mut self, name: &'a str, bytes: &'a [u8]) -> Self {
        self.inputs.insert(name, bytes);
        self
    }

    pub fn get(&self, name: &str) -> Option<&'a [u8]> {
        self.inputs.get(name).copied()
    }

    pub fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.inputs.keys().copied()
    }
}

/// What a step can see while it runs: its inputs, seeds for random streams and a parallel map. There is no
/// clock, environment or file system here, and a step must not reach for them elsewhere.
pub struct CookCtx<'a> {
    step: &'static str,
    key: CacheKey,
    inputs: &'a StepInputs<'a>,
    workers: usize,
    warnings: Vec<String>,
}

impl<'a> CookCtx<'a> {
    /// The workers [`Self::par_map`] runs on at most: for a step's memory estimate.
    pub fn workers(&self) -> usize {
        self.workers.max(1)
    }

    /// The input called `name`. Asking for one that was not declared is a step error.
    pub fn input(&self, name: &str) -> Result<&'a [u8], String> {
        self.inputs
            .get(name)
            .ok_or_else(|| format!("{} read the undeclared input {name:?}", self.step))
    }

    /// The declared input names, sorted.
    pub fn input_names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.inputs.names()
    }

    /// The seed of random stream `stream`, from the step's key: the same inputs give the same
    /// seed on every machine and every run. Feed it to a seeded generator
    /// (`euc_math::Rng::stream(seed, ..)`); a step never uses an unseeded one.
    pub fn rng_seed(&self, stream: u64) -> u64 {
        // SplitMix64 over the key and the stream, so neighbouring streams are unrelated.
        let mut z = self
            .key
            .prefix_u64()
            .wrapping_add(stream.wrapping_mul(0x9E37_79B9_7F4A_7C15))
            .wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Maps `items` on the runner's workers and returns the results in input order, whatever
    /// the worker count. Fold the results in order afterwards; never share a float accumulator
    /// between items.
    pub fn par_map<T, R>(&self, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R>
    where
        T: Sync,
        R: Send,
    {
        let workers = self.workers.min(items.len());
        if workers <= 1 {
            return items.iter().map(f).collect();
        }
        let chunk = items.len().div_ceil(workers);
        let f = &f;
        std::thread::scope(|scope| {
            let handles: Vec<_> = items
                .chunks(chunk)
                .map(|part| scope.spawn(move || part.iter().map(f).collect::<Vec<R>>()))
                .collect();
            handles
                .into_iter()
                .flat_map(|handle| match handle.join() {
                    Ok(part) => part,
                    Err(panic) => std::panic::resume_unwind(panic),
                })
                .collect()
        })
    }

    /// Records a warning for the cook report. It is stored with the output, so a cache hit
    /// reports it again.
    pub fn warn(&mut self, message: impl Into<String>) {
        self.warnings.push(message.into());
    }
}

/// A step that could not produce its output.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StepError {
    #[error("{step}: {reason}")]
    Failed { step: &'static str, reason: String },
    /// Two cooks of the same key gave different bytes. Nothing was cached.
    #[error(
        "{step} is not deterministic: key {} cooked to {first:016x} and then to {second:016x} \
         ({against})",
        .key.to_hex()
    )]
    NonDeterministic {
        step: &'static str,
        key: CacheKey,
        /// The leading bytes of the first output's hash.
        first: u64,
        /// The leading bytes of the second output's hash.
        second: u64,
        /// What the second cook was: another worker count, or the cache's entry.
        against: &'static str,
    },
    #[error(transparent)]
    Ddc(#[from] DdcError),
}

/// What a step produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepOutput {
    pub key: CacheKey,
    pub bytes: Vec<u8>,
    pub cache_hit: bool,
    /// `Some(true)` when the double-cook sample picked this step and the second cook matched.
    /// A mismatch is [`StepError::NonDeterministic`], never `Some(false)`.
    pub verified: Option<bool>,
    pub warnings: Vec<String>,
}

/// A step cooked twice past the cache ([`StepRunner::double_cook`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoubleCook {
    pub key: CacheKey,
    /// The output hash with one worker.
    pub first: [u8; 32],
    /// The output hash with the runner's workers.
    pub second: [u8; 32],
}

impl DoubleCook {
    pub fn same(&self) -> bool {
        self.first == self.second
    }
}

/// Counters since the runner was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepStats {
    /// Steps answered from the cache.
    pub cached: u64,
    /// Steps cooked.
    pub cooked: u64,
    /// Steps the double-cook sample checked.
    pub verified: u64,
    /// Steps whose two cooks differed.
    pub mismatches: u64,
}

/// Whether a double-cook sample of `pct` percent picks `seed` (a key's or an id's leading
/// bytes). The same seed is picked on every machine and every run, so a sampled step that
/// fails keeps failing until it is fixed.
pub fn verify_picks(seed: u64, pct: u32) -> bool {
    // Mixed so keys that share leading bytes do not sample together.
    let mixed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    mixed % 100 < u64::from(pct.min(100))
}

const OUTPUT_MAGIC: &[u8; 4] = b"MSTP";

/// The cached form of a step's output: its warnings, then its bytes.
fn encode_output(warnings: &[String], bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + bytes.len());
    out.extend(OUTPUT_MAGIC);
    out.extend((warnings.len() as u32).to_le_bytes());
    for warning in warnings {
        out.extend((warning.len() as u32).to_le_bytes());
        out.extend(warning.as_bytes());
    }
    out.extend(bytes);
    out
}

fn decode_output(stored: &[u8]) -> Option<(Vec<String>, Vec<u8>)> {
    let u32_at = |at: usize| -> Option<usize> {
        Some(u32::from_le_bytes(stored.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    if stored.get(..4)? != OUTPUT_MAGIC {
        return None;
    }
    let count = u32_at(4)?;
    let mut at = 8;
    let mut warnings = Vec::new();
    for _ in 0..count {
        let len = u32_at(at)?;
        at += 4;
        let text = stored.get(at..at.checked_add(len)?)?;
        warnings.push(String::from_utf8(text.to_vec()).ok()?);
        at += len;
    }
    Some((warnings, stored.get(at..)?.to_vec()))
}

/// Runs [`CookStep`]s against a cache: keys them, answers from the cache, cooks misses, and
/// cooks a sample twice to check the output repeats.
pub struct StepRunner {
    ddc: Arc<DerivedDataCache>,
    verify_pct: u32,
    workers: usize,
    host_tag: Vec<u8>,
    stats: Mutex<StepStats>,
}

impl StepRunner {
    /// A runner over `ddc` with no double-cook sample and one worker, keying per-host steps on
    /// this host's [`crate::host_tag`].
    pub fn new(ddc: Arc<DerivedDataCache>) -> Self {
        Self {
            ddc,
            verify_pct: 0,
            workers: 1,
            host_tag: crate::host_tag().to_vec(),
            stats: Mutex::new(StepStats::default()),
        }
    }

    /// The share of steps cooked twice (`cook.verify_sample_pct`).
    pub fn with_verify_pct(mut self, pct: u32) -> Self {
        self.verify_pct = pct.min(100);
        self
    }

    /// Worker threads for [`CookCtx::par_map`]. Output never depends on it; the double-cook
    /// checks that by cooking once with one worker and once with these.
    pub fn with_workers(mut self, workers: usize) -> Self {
        self.workers = workers.max(1);
        self
    }

    /// What tells this kind of host from another, for [`Determinism::PerHost`] steps. The
    /// default is [`crate::host_tag`], the full target triple and a fingerprint of the host's
    /// maths; a test that stands in for another host passes its own.
    pub fn with_host_tag(mut self, tag: &[u8]) -> Self {
        self.host_tag = tag.to_vec();
        self
    }

    pub fn ddc(&self) -> &Arc<DerivedDataCache> {
        &self.ddc
    }

    pub fn stats(&self) -> StepStats {
        *self.stats.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn count(&self, f: impl FnOnce(&mut StepStats)) {
        f(&mut self.stats.lock().unwrap_or_else(|e| e.into_inner()));
    }

    /// The key `step` gets for `inputs`: its name and version, every input by name, and the
    /// host tag for a per-host step.
    pub fn key(&self, step: &dyn CookStep, inputs: &StepInputs<'_>) -> CacheKey {
        let mut key = CacheKey::builder(step.name(), step.version());
        for name in inputs.names() {
            let bytes = inputs.get(name).unwrap_or_default();
            // Hashed first so a large input costs one pass and a fixed-size field.
            key = key.hash(name, *blake3::hash(bytes).as_bytes());
        }
        if step.determinism() == Determinism::PerHost {
            key = key.input("euc.host", &self.host_tag);
        }
        key.finish()
    }

    fn cook(
        &self,
        step: &dyn CookStep,
        inputs: &StepInputs<'_>,
        key: CacheKey,
        workers: usize,
    ) -> Result<(Vec<u8>, Vec<String>), StepError> {
        let mut ctx = CookCtx {
            step: step.name(),
            key,
            inputs,
            workers,
            warnings: Vec::new(),
        };
        let bytes = step.run(&mut ctx).map_err(|reason| StepError::Failed {
            step: step.name(),
            reason,
        })?;
        Ok((bytes, ctx.warnings))
    }

    /// A different worker count from the first cook's, so a step that depends on scheduling
    /// shows it.
    fn other_workers(&self) -> usize {
        if self.workers > 1 {
            1
        } else {
            4
        }
    }

    fn mismatch(
        &self,
        step: &dyn CookStep,
        key: CacheKey,
        first: &[u8],
        second: &[u8],
        against: &'static str,
    ) -> StepError {
        let prefix = |bytes: &[u8]| CacheKey(*blake3::hash(bytes).as_bytes()).prefix_u64();
        self.count(|s| s.mismatches += 1);
        StepError::NonDeterministic {
            step: step.name(),
            key,
            first: prefix(first),
            second: prefix(second),
            against,
        }
    }

    /// Runs `step` on `inputs`: the cached output when there is one, a cook otherwise.
    ///
    /// A step the double-cook sample picks is cooked a second time with a different worker
    /// count and compared: against the first cook on a miss, against the cache's entry on a
    /// hit, which is how a machine catches an entry another machine cooked differently and put
    /// in the shared cache. Any difference is [`StepError::NonDeterministic`] and stores
    /// nothing.
    pub fn run(
        &self,
        step: &dyn CookStep,
        inputs: &StepInputs<'_>,
    ) -> Result<StepOutput, StepError> {
        let key = self.key(step, inputs);
        let picked = verify_picks(key.prefix_u64(), self.verify_pct);
        if let Some((warnings, bytes)) = self.ddc.get(&key).and_then(|b| decode_output(&b)) {
            self.count(|s| s.cached += 1);
            if picked {
                let (again, again_warnings) = self.cook(step, inputs, key, self.other_workers())?;
                self.count(|s| s.verified += 1);
                if again != bytes || again_warnings != warnings {
                    return Err(self.mismatch(
                        step,
                        key,
                        &bytes,
                        &again,
                        "the cached entry against a fresh cook",
                    ));
                }
            }
            return Ok(StepOutput {
                key,
                bytes,
                cache_hit: true,
                verified: picked.then_some(true),
                warnings,
            });
        }
        let (bytes, warnings) = self.cook(step, inputs, key, self.workers)?;
        self.count(|s| s.cooked += 1);
        if picked {
            let (again, again_warnings) = self.cook(step, inputs, key, self.other_workers())?;
            self.count(|s| s.verified += 1);
            if again != bytes || again_warnings != warnings {
                return Err(self.mismatch(
                    step,
                    key,
                    &bytes,
                    &again,
                    "two cooks with different worker counts",
                ));
            }
        }
        let stored = encode_output(&warnings, &bytes);
        self.ddc.put(&key, &stored)?;
        Ok(StepOutput {
            key,
            bytes,
            cache_hit: false,
            verified: picked.then_some(true),
            warnings,
        })
    }

    /// Cooks `step` twice past the cache, with one worker and then with the runner's workers
    /// (four when it has one), and reports both output hashes. It reads and writes no cache
    /// entry: this is the determinism job, for every step and not a sample.
    pub fn double_cook(
        &self,
        step: &dyn CookStep,
        inputs: &StepInputs<'_>,
    ) -> Result<DoubleCook, StepError> {
        let key = self.key(step, inputs);
        let many = if self.workers > 1 { self.workers } else { 4 };
        let (first, first_warnings) = self.cook(step, inputs, key, 1)?;
        let (second, second_warnings) = self.cook(step, inputs, key, many)?;
        self.count(|s| s.verified += 1);
        let result = DoubleCook {
            key,
            first: *blake3::hash(&encode_output(&first_warnings, &first)).as_bytes(),
            second: *blake3::hash(&encode_output(&second_warnings, &second)).as_bytes(),
        };
        if !result.same() {
            self.count(|s| s.mismatches += 1);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::shared::FolderShare;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-ddc-step-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn runner(name: &str) -> (StepRunner, PathBuf) {
        let dir = scratch(name);
        let ddc = Arc::new(DerivedDataCache::open(&dir, 1 << 20).unwrap());
        (StepRunner::new(ddc), dir)
    }

    /// Sums squares of its input bytes in parallel and draws from the seeded RNG.
    struct Squares {
        runs: AtomicU64,
    }

    impl Squares {
        fn new() -> Self {
            Self {
                runs: AtomicU64::new(0),
            }
        }
    }

    impl CookStep for Squares {
        fn name(&self) -> &'static str {
            "test.squares"
        }
        fn version(&self) -> u32 {
            1
        }
        fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
            self.runs.fetch_add(1, Ordering::Relaxed);
            let data = ctx.input("data")?;
            let squares = ctx.par_map(data, |b| u32::from(*b) * u32::from(*b));
            let mut out: Vec<u8> = squares.iter().flat_map(|s| s.to_le_bytes()).collect();
            out.extend(ctx.rng_seed(1).to_le_bytes());
            assert_ne!(ctx.rng_seed(1), ctx.rng_seed(2));
            if data.is_empty() {
                ctx.warn("no data");
            }
            Ok(out)
        }
    }

    /// Gives different bytes every time it runs: the step the harness must catch.
    struct Drifts(AtomicU64);

    impl CookStep for Drifts {
        fn name(&self) -> &'static str {
            "test.drifts"
        }
        fn version(&self) -> u32 {
            1
        }
        fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
            let mut out = ctx.input("data")?.to_vec();
            out.extend(self.0.fetch_add(1, Ordering::Relaxed).to_le_bytes());
            Ok(out)
        }
    }

    #[test]
    fn a_step_cooks_once_and_then_hits() {
        let (runner, dir) = runner("once");
        let step = Squares::new();
        let data: Vec<u8> = (0..=255).collect();
        let inputs = StepInputs::new().with("data", &data);
        let first = runner.run(&step, &inputs).unwrap();
        assert!(!first.cache_hit && first.verified.is_none());
        let second = runner.run(&step, &inputs).unwrap();
        assert!(second.cache_hit);
        assert_eq!(first.bytes, second.bytes);
        assert_eq!(step.runs.load(Ordering::Relaxed), 1);
        assert_eq!(
            runner.stats(),
            StepStats {
                cached: 1,
                cooked: 1,
                ..StepStats::default()
            }
        );
        // A changed input, a new input name and a new version each miss.
        let other: Vec<u8> = (1..=255).collect();
        assert!(
            !runner
                .run(&step, &StepInputs::new().with("data", &other))
                .unwrap()
                .cache_hit
        );
        assert_ne!(
            runner.key(&step, &inputs),
            runner.key(&step, &inputs.clone().with("extra", b""))
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn warnings_come_back_on_a_hit() {
        let (runner, dir) = runner("warn");
        let step = Squares::new();
        let inputs = StepInputs::new().with("data", b"");
        for hit in [false, true] {
            let out = runner.run(&step, &inputs).unwrap();
            assert_eq!(out.cache_hit, hit);
            assert_eq!(out.warnings, vec!["no data".to_string()]);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_undeclared_input_is_an_error() {
        let (runner, dir) = runner("undeclared");
        let err = runner
            .run(&Squares::new(), &StepInputs::new().with("other", b"x"))
            .unwrap_err();
        assert!(
            matches!(&err, StepError::Failed { reason, .. } if reason.contains("undeclared")),
            "{err}"
        );
        assert_eq!(runner.ddc().stats().puts, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn par_map_keeps_input_order_for_any_worker_count() {
        let (base, dir) = runner("par");
        let ddc = Arc::clone(base.ddc());
        let data: Vec<u8> = (0..=255).cycle().take(10_001).collect();
        let inputs = StepInputs::new().with("data", &data);
        let step = Squares::new();
        let expect = base
            .cook(&step, &inputs, base.key(&step, &inputs), 1)
            .unwrap();
        for workers in [2, 3, 7, 64, 20_000] {
            let runner = StepRunner::new(Arc::clone(&ddc)).with_workers(workers);
            let got = runner
                .cook(&step, &inputs, runner.key(&step, &inputs), workers)
                .unwrap();
            assert_eq!(got, expect, "{workers} workers");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rng_streams_come_from_the_key() {
        let (runner, dir) = runner("rng");
        let step = Squares::new();
        let tail = |data: &[u8]| {
            let out = runner
                .double_cook(&step, &StepInputs::new().with("data", data))
                .unwrap();
            assert!(out.same());
            out.first
        };
        assert_eq!(tail(b"abc"), tail(b"abc"));
        assert_ne!(tail(b"abc"), tail(b"abd"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_nondeterministic_step_is_caught_by_the_sample() {
        let dir = scratch("drift");
        let ddc = Arc::new(DerivedDataCache::open(&dir, 1 << 20).unwrap());
        let runner = StepRunner::new(Arc::clone(&ddc)).with_verify_pct(100);
        let step = Drifts(AtomicU64::new(0));
        let inputs = StepInputs::new().with("data", b"abc");
        let err = runner.run(&step, &inputs).unwrap_err();
        assert!(
            matches!(
                err,
                StepError::NonDeterministic {
                    step: "test.drifts",
                    ..
                }
            ),
            "{err}"
        );
        // Nothing reached the cache, so the step cannot be served from it.
        assert_eq!(ddc.stats().puts, 0);
        assert_eq!(runner.stats().mismatches, 1);
        // The honest step passes the same sample.
        let out = runner.run(&Squares::new(), &inputs).unwrap();
        assert_eq!(out.verified, Some(true));
        // And a hit is re-checked against a fresh cook.
        assert_eq!(
            runner.run(&Squares::new(), &inputs).unwrap().verified,
            Some(true)
        );

        // With no sample the drifting step is cached; turning the sample on catches the entry.
        let unchecked = StepRunner::new(Arc::clone(&ddc));
        unchecked.run(&step, &inputs).unwrap();
        let err = runner.run(&step, &inputs).unwrap_err();
        assert!(
            matches!(err, StepError::NonDeterministic { against, .. } if against.contains("cached")),
            "{err}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn double_cook_reports_every_mismatch() {
        let (runner, dir) = runner("double");
        let inputs = StepInputs::new().with("data", b"abc");
        assert!(runner.double_cook(&Squares::new(), &inputs).unwrap().same());
        let drift = runner
            .double_cook(&Drifts(AtomicU64::new(0)), &inputs)
            .unwrap();
        assert!(!drift.same());
        assert_eq!(
            runner.stats(),
            StepStats {
                verified: 2,
                mismatches: 1,
                ..StepStats::default()
            }
        );
        assert_eq!(runner.ddc().stats().puts, 0, "the job writes no entries");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_sample_is_stable_and_proportional() {
        assert!(!(0..1000).any(|n| verify_picks(n, 0)));
        assert!((0..1000).all(|n| verify_picks(n, 100)));
        let seeds: Vec<u64> = (0..10_000u64)
            .map(|n| {
                CacheKey::builder("s", 1)
                    .input("n", &n.to_le_bytes())
                    .finish()
                    .prefix_u64()
            })
            .collect();
        let picked = seeds.iter().filter(|s| verify_picks(**s, 10)).count();
        assert!((800..1200).contains(&picked), "{picked}");
        assert!(seeds
            .iter()
            .all(|s| verify_picks(*s, 10) == verify_picks(*s, 10)));
        // A larger share keeps every step a smaller one picked.
        assert!(seeds
            .iter()
            .all(|s| !verify_picks(*s, 10) || verify_picks(*s, 50)));
    }

    #[test]
    fn a_per_host_step_is_keyed_by_the_host_tag() {
        struct PerHost;
        impl CookStep for PerHost {
            fn name(&self) -> &'static str {
                "test.per_host"
            }
            fn version(&self) -> u32 {
                1
            }
            fn determinism(&self) -> Determinism {
                Determinism::PerHost
            }
            fn run(&self, _: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
                Ok(vec![1])
            }
        }
        let (base, dir) = runner("host");
        let ddc = Arc::clone(base.ddc());
        let a = StepRunner::new(Arc::clone(&ddc)).with_host_tag(b"x86_64 aa");
        let b = StepRunner::new(Arc::clone(&ddc)).with_host_tag(b"aarch64 bb");
        let inputs = StepInputs::new();
        assert_ne!(a.key(&PerHost, &inputs), b.key(&PerHost, &inputs));
        // A strict step's key does not move with the host.
        assert_eq!(
            a.key(&Squares::new(), &inputs),
            b.key(&Squares::new(), &inputs)
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_per_host_key_follows_the_triple_and_the_maths_fingerprint() {
        struct PerHost;
        impl CookStep for PerHost {
            fn name(&self) -> &'static str {
                "test.per_host"
            }
            fn version(&self) -> u32 {
                1
            }
            fn determinism(&self) -> Determinism {
                Determinism::PerHost
            }
            fn run(&self, _: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
                Ok(vec![1])
            }
        }
        let (base, dir) = runner("host-default");
        let ddc = Arc::clone(base.ddc());
        let inputs = StepInputs::new().with("mesh", b"abc");
        // A runner keys per-host steps on this host's tag unless told otherwise, and the same
        // host gives the same key every time.
        let here = StepRunner::new(Arc::clone(&ddc));
        let explicit = StepRunner::new(Arc::clone(&ddc)).with_host_tag(crate::host_tag());
        assert_eq!(here.key(&PerHost, &inputs), base.key(&PerHost, &inputs));
        assert_eq!(here.key(&PerHost, &inputs), explicit.key(&PerHost, &inputs));
        // Another C runtime, or other maths on the same triple, is another key.
        let triple = crate::host_triple();
        let math = crate::host_math_hex();
        let tagged = |tag: String| StepRunner::new(Arc::clone(&ddc)).with_host_tag(tag.as_bytes());
        let other_runtime = triple.rsplit_once('-').unwrap().0.to_string() + "-otherlibc";
        let keys = [
            tagged(format!("{triple}; math {math}")).key(&PerHost, &inputs),
            tagged(format!("{other_runtime}; math {math}")).key(&PerHost, &inputs),
            tagged(format!("{triple}; math {}", "0".repeat(64))).key(&PerHost, &inputs),
        ];
        assert_eq!(keys[0], here.key(&PerHost, &inputs));
        assert_ne!(keys[0], keys[1]);
        assert_ne!(keys[0], keys[2]);
        assert_ne!(keys[1], keys[2]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_second_machine_catches_an_entry_another_machine_cooked_differently() {
        let share = scratch("shared-mismatch-share");
        std::fs::create_dir_all(&share).unwrap();
        let machine = |name: &str, pct: u32| {
            let dir = scratch(name);
            let ddc = DerivedDataCache::open(&dir, 1 << 20)
                .unwrap()
                .with_shared(Arc::new(FolderShare::open(&share, true).unwrap()), true);
            (StepRunner::new(Arc::new(ddc)).with_verify_pct(pct), dir)
        };
        let (a, a_dir) = machine("shared-mismatch-a", 0);
        let (b, b_dir) = machine("shared-mismatch-b", 100);
        let inputs = StepInputs::new().with("data", b"abc");
        // Machine A cooks a drifting step unchecked and uploads it. Machine B reads the entry
        // through the share, re-cooks it for its sample and sees other bytes.
        let step = Drifts(AtomicU64::new(0));
        a.run(&step, &inputs).unwrap();
        let err = b.run(&step, &inputs).unwrap_err();
        assert!(matches!(err, StepError::NonDeterministic { .. }), "{err}");
        assert_eq!(b.ddc().stats().shared_hits, 1);
        // The honest step agrees on both machines.
        let honest = Squares::new();
        assert!(!a.run(&honest, &inputs).unwrap().cache_hit);
        let out = b.run(&honest, &inputs).unwrap();
        assert_eq!((out.cache_hit, out.verified), (true, Some(true)));
        for dir in [share, a_dir, b_dir] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn stored_outputs_round_trip() {
        let stored = encode_output(&["a".into(), "bc".into()], b"payload");
        assert_eq!(
            decode_output(&stored),
            Some((vec!["a".to_string(), "bc".to_string()], b"payload".to_vec()))
        );
        assert_eq!(decode_output(b"MST"), None);
        assert_eq!(decode_output(&stored[..9]), None);
        let mut huge = stored.clone();
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(decode_output(&huge), None);
    }
}
