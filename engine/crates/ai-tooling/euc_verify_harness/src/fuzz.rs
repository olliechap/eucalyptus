//! Fuzzing on stable Rust (VER-07): a coverage-free, structure-aware mutator over seed corpora,
//! deterministic from a seed, with a check per input for panics, oversized allocations and hangs.
//!
//! A crate fuzzes its decoders from one test in `tests/fuzz.rs`, so its binary measures one input
//! at a time through the binary's own counting allocator:
//!
//! ```ignore
//! use euc_memory::CountingAllocator;
//! use euc_verify_harness::fuzz::{AllocProbe, Fuzzer, Target};
//!
//! #[global_allocator]
//! static GLOBAL: CountingAllocator = CountingAllocator::new();
//! const PROBE: AllocProbe = AllocProbe {
//!     reset: || GLOBAL.reset_largest(),
//!     largest: || GLOBAL.largest_allocation(),
//! };
//!
//! #[test]
//! fn fuzz_decoders() {
//!     Fuzzer::new(Some(PROBE))
//!         .target(Target::new("mted", seeds(), |bytes| {
//!             euc_verify_harness::fuzz::round_trip(bytes, decode_edits, |e| encode_edits(e))
//!         }))
//!         .run_or_panic();
//! }
//! ```
//!
//! Input `i` of a target depends only on the seed, the target's name and `i`: the first inputs are
//! the seeds unchanged, the rest are seeds with one to eight mutations. So a failure reproduces
//! from the seed and its case number, and the reproducer file it leaves (in a kept
//! [`scratch_dir`](crate::scratch_dir) named `fuzz-<target>`) reproduces with no seed at all:
//! `EUC_FUZZ_TARGET=<target> EUC_FUZZ_REPLAY=<file> cargo test -p <crate> --test fuzz`.
//!
//! `cargo test` runs [`SMOKE_CASES`] inputs a target. The nightly gate (`xtask fuzz`) runs each
//! target for a time with a new seed each night, in release with overflow checks on. There is no
//! coverage feedback: `cargo fuzz` on a nightly (`engine/fuzz/`) remains the deeper tool, and
//! these targets are the floor every decoder gets on the pinned stable toolchain.
//!
//! On the gate host, a target also runs its hidden variants (VER-38): the `fuzz.<target>`
//! family of the store [`hidden::Setup::from_env`](crate::hidden::Setup::from_env) opens, after
//! its public inputs. A hidden input is never traced or kept, and its failure names the target
//! and the variant's index only ([`FailureKind::Hidden`]); with no store, or no signed policy,
//! the report's `hidden` line says they were skipped.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::fmt::{self, Debug};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::hidden::{Family, Guard, Setup, VariantId};

/// The seed, a `u64` in decimal or `0x` hex. Without it every run uses [`DEFAULT_SEED`].
pub const SEED_ENV: &str = "EUC_FUZZ_SEED";
/// Inputs per target, the seeds included.
pub const CASES_ENV: &str = "EUC_FUZZ_CASES";
/// Wall-clock seconds per target. Set, it replaces the count (unless the count is set too, and
/// then whichever comes first ends the target).
pub const SECONDS_ENV: &str = "EUC_FUZZ_SECONDS";
/// Run only the targets whose name contains this text.
pub const TARGET_ENV: &str = "EUC_FUZZ_TARGET";
/// A reproducer file: run only it, once, on each target the filter keeps.
pub const REPLAY_ENV: &str = "EUC_FUZZ_REPLAY";
/// Seconds one input may take before it counts as a hang (`verify.fuzz_hang_s`).
pub const HANG_ENV: &str = "EUC_FUZZ_HANG_S";
/// A folder: each input is written to `<folder>/<target>.bin` before it runs, so an input that
/// aborts the process (an allocation the machine refuses) is on disk afterwards.
pub const TRACE_ENV: &str = "EUC_FUZZ_TRACE";
/// Run only hidden variant `n` of each target that has one (on the gate host).
pub const HIDDEN_ENV: &str = "EUC_FUZZ_HIDDEN";

/// Inputs a target runs in `cargo test`.
pub const SMOKE_CASES: u64 = 200;
/// The default of `verify.fuzz_hang_s`.
pub const HANG_SECONDS: u64 = 10;
/// The seed when [`SEED_ENV`] is not set.
pub const DEFAULT_SEED: u64 = 0x5eed_f022_0007;
/// The longest input the mutator makes, unless a target says otherwise.
pub const DEFAULT_MAX_LEN: usize = 1 << 20;

/// Reads the largest single allocation the test binary's counting allocator saw since the last
/// reset (`euc_memory::CountingAllocator`), through two functions so this crate needs no
/// dependency on the allocator's crate.
#[derive(Clone, Copy)]
pub struct AllocProbe {
    pub reset: fn(),
    pub largest: fn() -> u64,
}

impl Debug for AllocProbe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AllocProbe")
    }
}

/// The largest single allocation one input may cause: `floor` bytes, or `per_byte` times the
/// input's length when that is more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocBound {
    pub floor: u64,
    pub per_byte: u64,
}

impl AllocBound {
    /// 1 MiB, or 16 times the input. A decoder whose output is larger than its input by design
    /// (a decompressor, a block-compressed texture) says so with its own bound.
    pub const DEFAULT: Self = Self {
        floor: 1 << 20,
        per_byte: 16,
    };

    /// The bound for an input of `len` bytes.
    pub fn limit(&self, len: usize) -> u64 {
        self.floor.max(self.per_byte.saturating_mul(len as u64))
    }
}

impl Default for AllocBound {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// splitmix64: the same numbers on every machine for a seed.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `0..n`, or 0 when `n` is 0.
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    /// True one time in `n`.
    pub fn one_in(&mut self, n: u32) -> bool {
        self.below(n.max(1) as usize) == 0
    }
}

/// FNV-1a of a target's name, so two targets with one seed get different inputs.
fn name_hash(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The random stream for input `case` of `target` under `seed`.
pub fn case_rng(seed: u64, target: &str, case: u64) -> Rng {
    let mut mix = Rng::new(seed ^ name_hash(target));
    let base = mix.next_u64();
    let mut rng = Rng::new(base ^ case.wrapping_mul(0xd6e8_feb8_6659_fd93));
    rng.next_u64();
    rng
}

/// A mutated copy of one of `seeds`, at most `max_len` bytes long.
pub fn mutate(rng: &mut Rng, seeds: &[Vec<u8>], max_len: usize) -> Vec<u8> {
    let mut bytes = if seeds.is_empty() {
        Vec::new()
    } else {
        seeds[rng.below(seeds.len())].clone()
    };
    // Mostly one or two changes, sometimes up to eight: a decoder's checks are layered, and an
    // input that breaks many at once stops at the first.
    let most = 1 + rng.below(8);
    let changes = 1 + rng.below(most);
    for _ in 0..changes {
        mutate_once(rng, &mut bytes, seeds);
    }
    bytes.truncate(max_len);
    bytes
}

/// Values decoders treat specially as counts, lengths, offsets and tags.
fn interesting(rng: &mut Rng, width: usize, len: usize) -> u64 {
    let max = if width >= 8 {
        u64::MAX
    } else {
        (1u64 << (width * 8)) - 1
    };
    let half = max >> 1;
    match rng.below(12) {
        0 => 0,
        1 => 1,
        2 => max,
        3 => half,
        4 => half + 1,
        5 => max - 1,
        6 => len as u64,
        7 => (len as u64).wrapping_add(1),
        8 => rng.below(17) as u64,
        9 => 1 << rng.below(width * 8),
        10 => u64::from(u32::MAX) & max,
        _ => rng.next_u64() & max,
    }
}

fn mutate_once(rng: &mut Rng, bytes: &mut Vec<u8>, seeds: &[Vec<u8>]) {
    let len = bytes.len();
    match rng.below(10) {
        // Flip a bit.
        0 if len > 0 => {
            let at = rng.below(len);
            bytes[at] ^= 1 << rng.below(8);
        }
        // Overwrite a byte.
        1 if len > 0 => {
            let at = rng.below(len);
            bytes[at] = rng.next_u64() as u8;
        }
        // An interesting integer, little-endian, over 1, 2, 4 or 8 bytes.
        2 | 3 if len > 0 => {
            let width = [1usize, 2, 4, 8][rng.below(4)].min(len);
            let at = rng.below(len - width + 1);
            let value = interesting(rng, width, len);
            bytes[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
        }
        // Add or take a little from an integer: lengths one past or short of their data.
        4 if len > 0 => {
            let width = [1usize, 2, 4, 8][rng.below(4)].min(len);
            let at = rng.below(len - width + 1);
            let mut word = [0u8; 8];
            word[..width].copy_from_slice(&bytes[at..at + width]);
            let delta = 1 + rng.below(16) as u64;
            let value = if rng.one_in(2) {
                u64::from_le_bytes(word).wrapping_add(delta)
            } else {
                u64::from_le_bytes(word).wrapping_sub(delta)
            };
            bytes[at..at + width].copy_from_slice(&value.to_le_bytes()[..width]);
        }
        // Cut the tail.
        5 if len > 0 => {
            let at = rng.below(len);
            bytes.truncate(at);
        }
        // Insert random bytes, or a run of one byte.
        6 => {
            let at = rng.below(len + 1);
            let longest = if rng.one_in(4) { 256 } else { 16 };
            let count = 1 + rng.below(longest);
            let run = rng.one_in(2);
            let fill = rng.next_u64() as u8;
            let insert: Vec<u8> = (0..count)
                .map(|_| if run { fill } else { rng.next_u64() as u8 })
                .collect();
            bytes.splice(at..at, insert);
        }
        // Delete a range.
        7 if len > 0 => {
            let at = rng.below(len);
            let count = 1 + rng.below((len - at).min(64));
            bytes.drain(at..at + count);
        }
        // Copy a range of the input over or into another place in it.
        8 if len > 1 => {
            let from = rng.below(len);
            let count = 1 + rng.below((len - from).min(256));
            let chunk = bytes[from..from + count].to_vec();
            let to = rng.below(len);
            if rng.one_in(2) {
                bytes.splice(to..to, chunk);
            } else {
                let end = (to + count).min(len);
                bytes[to..end].copy_from_slice(&chunk[..end - to]);
            }
        }
        // Splice: this input's head and another seed's tail.
        9 if !seeds.is_empty() => {
            let other = &seeds[rng.below(seeds.len())];
            let at = rng.below(len + 1);
            let from = rng.below(other.len() + 1);
            bytes.truncate(at);
            bytes.extend_from_slice(&other[from..]);
        }
        // An empty input with nothing to change: grow it.
        _ => {
            let count = 1 + rng.below(16);
            bytes.extend((0..count).map(|_| rng.next_u64() as u8));
        }
    }
}

/// Decodes `bytes`; if they decode, writes the value, decodes what was written and writes that
/// again, and panics unless both writes are the same bytes and the first decodes. Comparing the
/// written bytes rather than the values needs no `PartialEq` and is not fooled by a NaN.
pub fn round_trip<T, E: Debug>(
    bytes: &[u8],
    decode: impl Fn(&[u8]) -> Result<T, E>,
    encode: impl Fn(&T) -> Vec<u8>,
) {
    let Ok(value) = decode(bytes) else {
        return;
    };
    let first = encode(&value);
    let again = match decode(&first) {
        Ok(again) => again,
        Err(err) => panic!(
            "round trip: the {} bytes written from a decoded value do not decode: {err:?}",
            first.len()
        ),
    };
    let second = encode(&again);
    if first != second {
        let at = first
            .iter()
            .zip(&second)
            .position(|(a, b)| a != b)
            .unwrap_or(first.len().min(second.len()));
        panic!(
            "round trip: writing a decoded value twice gave different bytes ({} then {} bytes, \
             first difference at byte {at})",
            first.len(),
            second.len()
        );
    }
}

type RunFn = Box<dyn Fn(&[u8])>;
type FixupFn = Box<dyn Fn(&mut Vec<u8>)>;

/// One decoder under test: its name, its seeds and what one input runs.
pub struct Target {
    name: String,
    seeds: Vec<Vec<u8>>,
    run: RunFn,
    fixup: Option<FixupFn>,
    bound: AllocBound,
    max_len: usize,
}

impl Target {
    /// `run` decodes one input; it fails the target by panicking (an `assert!` of a property, or a
    /// bug). Returning normally, whatever the decoder answered, is a pass.
    pub fn new(
        name: &str,
        seeds: impl IntoIterator<Item = Vec<u8>>,
        run: impl Fn(&[u8]) + 'static,
    ) -> Self {
        Self {
            name: name.to_string(),
            seeds: seeds.into_iter().collect(),
            run: Box::new(run),
            fixup: None,
            bound: AllocBound::DEFAULT,
            max_len: DEFAULT_MAX_LEN,
        }
    }

    /// Re-seals what a mutation breaks before the code worth reaching (a checksum, a hash, a
    /// length header). It runs on every input, the seeds included, before the input runs.
    pub fn fixup(mut self, fixup: impl Fn(&mut Vec<u8>) + 'static) -> Self {
        self.fixup = Some(Box::new(fixup));
        self
    }

    pub fn alloc_bound(mut self, bound: AllocBound) -> Self {
        self.bound = bound;
        self
    }

    pub fn max_len(mut self, bytes: usize) -> Self {
        self.max_len = bytes;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Input `case` under `seed`, after the fixup: what the run of that case decodes.
    pub fn input(&self, seed: u64, case: u64) -> Vec<u8> {
        let mut bytes = match usize::try_from(case).ok().and_then(|c| self.seeds.get(c)) {
            Some(seed_bytes) => seed_bytes.clone(),
            None => mutate(
                &mut case_rng(seed, &self.name, case),
                &self.seeds,
                self.max_len,
            ),
        };
        if let Some(fixup) = &self.fixup {
            fixup(&mut bytes);
        }
        bytes
    }
}

/// How a run goes, read from the environment by [`Config::from_env`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub seed: u64,
    /// Inputs per target, the seeds included. `None` with `seconds` set runs until the time.
    pub cases: Option<u64>,
    pub seconds: Option<u64>,
    pub filter: Option<String>,
    pub replay: Option<PathBuf>,
    pub hang_s: u64,
    pub trace: Option<PathBuf>,
    /// Only this hidden variant of each target, and no public input.
    pub hidden: Option<u32>,
}

impl Default for Config {
    /// The `cargo test` smoke: [`SMOKE_CASES`] inputs a target from [`DEFAULT_SEED`].
    fn default() -> Self {
        Self {
            seed: DEFAULT_SEED,
            cases: Some(SMOKE_CASES),
            seconds: None,
            filter: None,
            replay: None,
            hang_s: HANG_SECONDS,
            trace: None,
            hidden: None,
        }
    }
}

fn parse_u64(text: &str) -> Option<u64> {
    let text = text.trim();
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

impl Config {
    /// The smoke, changed by whatever of the `EUC_FUZZ_*` variables are set. A variable that does
    /// not parse panics, so a typo in a nightly command does not quietly run the smoke.
    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let number = |key: &str| {
            lookup(key).filter(|v| !v.is_empty()).map(|v| {
                parse_u64(&v).unwrap_or_else(|| panic!("{key}={v:?} is not a whole number"))
            })
        };
        let mut config = Self::default();
        if let Some(seed) = number(SEED_ENV) {
            config.seed = seed;
        }
        let cases = number(CASES_ENV);
        let seconds = number(SECONDS_ENV);
        config.cases = match (cases, seconds) {
            (None, Some(_)) => None,
            (Some(cases), _) => Some(cases),
            (None, None) => Some(SMOKE_CASES),
        };
        config.seconds = seconds;
        config.filter = lookup(TARGET_ENV).filter(|v| !v.is_empty());
        config.replay = lookup(REPLAY_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        if let Some(hang) = number(HANG_ENV) {
            config.hang_s = hang.max(1);
        }
        config.trace = lookup(TRACE_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        config.hidden = number(HIDDEN_ENV).map(|n| {
            u32::try_from(n).unwrap_or_else(|_| panic!("{HIDDEN_ENV}={n} is past the last index"))
        });
        config
    }

    fn keeps(&self, name: &str) -> bool {
        self.filter.as_deref().is_none_or(|f| name.contains(f))
    }
}

/// What went wrong with one input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The panic's message and where it was raised.
    Panic(String),
    /// The largest single allocation and the bound it passed.
    Alloc { bytes: u64, bound: u64 },
    /// The input ran past `verify.fuzz_hang_s`. Reported by the watchdog, which then ends the
    /// process, so a [`Report`] never holds one; it is here for the printed line.
    Hang,
    /// A hidden variant failed: the kind (`panic`, `alloc`, `hang`, `store`, `withheld`) and,
    /// for a panic, its place in the engine's code. The panic's message and the allocation's
    /// size are withheld: both are computed from the variant.
    Hidden {
        kind: &'static str,
        place: Option<String>,
    },
}

impl FailureKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Panic(_) => "panic",
            Self::Alloc { .. } => "alloc",
            Self::Hang => "hang",
            Self::Hidden { kind, .. } => kind,
        }
    }
}

impl fmt::Display for FailureKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Panic(message) => write!(f, "panicked: {message}"),
            Self::Alloc { bytes, bound } => {
                write!(
                    f,
                    "asked for {bytes} bytes in one allocation, over its bound of {bound}"
                )
            }
            Self::Hang => f.write_str("ran past its time"),
            Self::Hidden { kind, place } => {
                write!(f, "a hidden variant failed: {kind}")?;
                if let Some(place) = place {
                    write!(f, " at {place}")?;
                }
                f.write_str(" (its message, sizes and bytes are withheld)")
            }
        }
    }
}

/// One failing input, with the file that replays it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub target: String,
    pub seed: u64,
    /// The input's number under the seed, or `None` for a replayed file.
    pub case: Option<u64>,
    pub kind: FailureKind,
    pub input_len: usize,
    pub reproducer: Option<PathBuf>,
    /// The hidden variant that failed. Such a failure has no reproducer, and its `input_len`
    /// and `seed` are 0.
    pub variant: Option<VariantId>,
}

impl Failure {
    fn hidden(target: &str, variant: VariantId, kind: FailureKind) -> Self {
        Self {
            target: target.to_string(),
            seed: 0,
            case: None,
            kind,
            input_len: 0,
            reproducer: None,
            variant: Some(variant),
        }
    }
}

impl fmt::Display for Failure {
    /// One line `xtask fuzz` reads, then the detail and the replay command.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(variant) = &self.variant {
            let krate = std::env::var("CARGO_PKG_NAME").unwrap_or_else(|_| "<crate>".to_string());
            writeln!(
                f,
                "fuzz failure: target={} variant={variant} kind={}",
                self.target,
                self.kind.label()
            )?;
            writeln!(f, "  {}", self.kind)?;
            return write!(
                f,
                "  replay on the gate host: {TARGET_ENV}={} {HIDDEN_ENV}={} cargo test -p {krate} \
                 --test fuzz",
                self.target, variant.index
            );
        }
        let case = self
            .case
            .map_or_else(|| "replay".to_string(), |c| c.to_string());
        let file = self
            .reproducer
            .as_deref()
            .map_or_else(|| "none".to_string(), |p| p.display().to_string());
        writeln!(
            f,
            "fuzz failure: target={} seed={:#x} case={case} kind={} len={} reproducer={file}",
            self.target,
            self.seed,
            self.kind.label(),
            self.input_len
        )?;
        writeln!(f, "  {}", self.kind)?;
        write!(
            f,
            "  replay: {}",
            replay_command(&self.target, self.reproducer.as_deref())
        )
    }
}

fn replay_command(target: &str, file: Option<&Path>) -> String {
    let krate = std::env::var("CARGO_PKG_NAME").unwrap_or_else(|_| "<crate>".to_string());
    match file {
        Some(file) => format!(
            "{TARGET_ENV}={target} {REPLAY_ENV}={} cargo test -p {krate} --test fuzz",
            file.display()
        ),
        None => format!("{TARGET_ENV}={target} cargo test -p {krate} --test fuzz"),
    }
}

/// What one target ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetRun {
    pub target: String,
    pub cases: u64,
    pub millis: u64,
    pub failed: bool,
}

/// What a run did: each target's count and every failure, reproducers written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub runs: Vec<TargetRun>,
    pub failures: Vec<Failure>,
    /// What happened to hidden variants: how many ran from what kind of store, or why none did.
    pub hidden: String,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.hidden.is_empty() {
            writeln!(f, "fuzz {}", self.hidden)?;
        }
        for run in &self.runs {
            writeln!(
                f,
                "fuzz target {}: {} inputs in {} ms{}",
                run.target,
                run.cases,
                run.millis,
                if run.failed { ", FAILED" } else { "" }
            )?;
        }
        for failure in &self.failures {
            writeln!(f, "{failure}")?;
        }
        Ok(())
    }
}

thread_local! {
    /// Whether this thread is running a fuzz input: its panics are recorded, not printed.
    static FUZZING: Cell<bool> = const { Cell::new(false) };
    /// The message and place of this thread's last panic while fuzzing.
    static LAST_PANIC: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
}

/// Installs, once, a panic hook that keeps quiet about panics on a fuzzing thread and records
/// them, and hands every other panic to the hook it replaced.
fn install_quiet_hook() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            // mutants: equivalent the default is only taken while this thread's locals are torn down, when no input runs
            if FUZZING.try_with(Cell::get).unwrap_or(false) {
                let place = info
                    .location()
                    .map(|l| format!("{}:{}", l.file(), l.line()))
                    .unwrap_or_default();
                let message = payload_text(info.payload());
                let _ = LAST_PANIC.try_with(|p| *p.borrow_mut() = Some((message, place)));
            } else {
                previous(info);
            }
        }));
    });
}

fn payload_text(payload: &dyn Any) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with a non-text payload".to_string()
    }
}

/// The case the watchdog is timing.
struct Running {
    target: String,
    seed: u64,
    case: Option<u64>,
    /// Empty for a hidden variant, which the watchdog never writes out.
    input: Vec<u8>,
    hidden: Option<(VariantId, String)>,
    since: Instant,
}

#[derive(Default)]
struct WatchState {
    running: Option<Running>,
    done: bool,
}

/// A thread that ends the process when one input runs past the hang time, after writing the
/// input to a reproducer and printing the failure.
struct Watchdog {
    shared: Arc<(Mutex<WatchState>, Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watchdog {
    fn start(hang: Duration) -> Self {
        let shared = Arc::new((Mutex::new(WatchState::default()), Condvar::new()));
        let theirs = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("fuzz-watchdog".into())
            .spawn(move || watch(&theirs, hang))
            .expect("start the fuzz watchdog");
        Self {
            shared,
            thread: Some(thread),
        }
    }

    /// `hidden` is the variant and its failure line, already guarded, printed on a hang.
    fn begin(
        &self,
        target: &str,
        seed: u64,
        case: Option<u64>,
        input: &[u8],
        hidden: Option<(VariantId, String)>,
    ) {
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.running = Some(Running {
            target: target.to_string(),
            seed,
            case,
            input: if hidden.is_some() {
                Vec::new()
            } else {
                input.to_vec()
            },
            hidden,
            since: Instant::now(),
        });
        // mutants: equivalent the watchdog never sleeps past the hang time, so it sees the input in time unwoken
        wake.notify_one();
    }

    fn end(&self) {
        let (lock, _) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).running = None;
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        lock.lock().unwrap_or_else(|e| e.into_inner()).done = true;
        wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watch(shared: &(Mutex<WatchState>, Condvar), hang: Duration) {
    let (lock, wake) = shared;
    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if state.done {
            return;
        }
        let wait = match &state.running {
            None => hang,
            Some(running) => {
                let spent = running.since.elapsed();
                if spent >= hang {
                    let running = state.running.take().expect("checked above");
                    // mutants: equivalent the process exits below; holding the lock longer only blocks an input that is ending with it
                    drop(state);
                    if let Some((_, line)) = running.hidden {
                        eprintln!("{line}");
                        std::process::exit(101);
                    }
                    let failure = Failure {
                        reproducer: keep_reproducer(
                            &running.target,
                            running.seed,
                            running.case,
                            &running.input,
                        ),
                        target: running.target,
                        seed: running.seed,
                        case: running.case,
                        kind: FailureKind::Hang,
                        input_len: running.input.len(),
                        variant: None,
                    };
                    eprintln!("{failure}");
                    std::process::exit(101);
                }
                // mutants: equivalent a begin wakes the watchdog with nothing spent, so `+` waits the same; only a spurious wake tells them apart
                hang - spent
            }
        };
        state = wake
            .wait_timeout(state, wait)
            .unwrap_or_else(|e| e.into_inner())
            .0;
    }
}

/// Writes a failing input into a kept scratch folder and returns its path.
fn keep_reproducer(target: &str, seed: u64, case: Option<u64>, input: &[u8]) -> Option<PathBuf> {
    let dir = crate::scratch_dir(&format!("fuzz-{target}")).keep();
    let name = match case {
        Some(case) => format!("seed-{seed:x}-case-{case}.bin"),
        None => "replay.bin".to_string(),
    };
    let path = dir.join(name);
    std::fs::write(&path, input).ok().map(|()| path)
}

/// A set of targets and the probe that measures their allocations.
pub struct Fuzzer {
    probe: Option<AllocProbe>,
    targets: Vec<Target>,
    hidden: Option<Setup>,
}

impl Fuzzer {
    /// `probe` is the binary's counting allocator; with `None` nothing bounds allocations.
    pub fn new(probe: Option<AllocProbe>) -> Self {
        Self {
            probe,
            targets: Vec::new(),
            hidden: None,
        }
    }

    /// Hidden variants from `setup` rather than from the environment ([`Setup::from_env`]).
    pub fn with_hidden(mut self, setup: Setup) -> Self {
        self.hidden = Some(setup);
        self
    }

    pub fn target(mut self, target: Target) -> Self {
        assert!(
            self.targets.iter().all(|t| t.name != target.name),
            "two fuzz targets named {}",
            target.name
        );
        self.targets.push(target);
        self
    }

    /// Runs as the `EUC_FUZZ_*` variables say ([`Config::from_env`]).
    pub fn run(self) -> Report {
        self.run_with(&Config::from_env())
    }

    /// Runs, then panics with every failure and its replay command if any target failed. Prints
    /// the per-target counts (visible with `--nocapture`, which `xtask fuzz` passes).
    pub fn run_or_panic(self) {
        let report = self.run();
        println!("{report}");
        assert!(report.failures.is_empty(), "\n{report}");
    }

    pub fn run_with(self, config: &Config) -> Report {
        install_quiet_hook();
        let watchdog = Watchdog::start(Duration::from_secs(config.hang_s.max(1)));
        let mut report = Report::default();
        let replay = config.replay.as_ref().map(|path| {
            std::fs::read(path)
                .unwrap_or_else(|err| panic!("{REPLAY_ENV}={}: {err}", path.display()))
        });
        let hidden = match (&replay, &self.hidden) {
            // A replay runs its file and nothing else.
            (Some(_), _) => None,
            (None, Some(setup)) => Some(Hidden::new(setup)),
            (None, None) => Some(Hidden::from(HiddenSetup::Owned(Setup::from_env()))),
        };
        for target in self.targets.iter().filter(|t| config.keeps(&t.name)) {
            let started = Instant::now();
            let mut run = TargetRun {
                target: target.name.clone(),
                cases: 0,
                millis: 0,
                failed: false,
            };
            if let Some(bytes) = &replay {
                run.cases = 1;
                if let Some(fail) = self.check(target, config, &watchdog, None, bytes, None) {
                    run.failed = true;
                    report.failures.push(Failure {
                        target: target.name.clone(),
                        seed: config.seed,
                        case: None,
                        kind: fail.public(),
                        input_len: bytes.len(),
                        reproducer: Some(config.replay.clone().expect("replaying")),
                        variant: None,
                    });
                }
            } else if config.hidden.is_none() {
                let deadline = config.seconds.map(|s| started + Duration::from_secs(s));
                let cases = config.cases.map(|c| c.max(target.seeds.len() as u64));
                let mut case = 0u64;
                loop {
                    if cases.is_some_and(|c| case >= c)
                        || deadline.is_some_and(|d| Instant::now() >= d)
                        || (cases.is_none() && deadline.is_none())
                    {
                        break;
                    }
                    let input = target.input(config.seed, case);
                    let outcome = self.check(target, config, &watchdog, Some(case), &input, None);
                    case += 1;
                    if let Some(fail) = outcome {
                        run.failed = true;
                        report.failures.push(Failure {
                            target: target.name.clone(),
                            seed: config.seed,
                            case: Some(case - 1),
                            kind: fail.public(),
                            input_len: input.len(),
                            reproducer: keep_reproducer(
                                &target.name,
                                config.seed,
                                Some(case - 1),
                                &input,
                            ),
                            variant: None,
                        });
                        break;
                    }
                }
                run.cases = case;
            }
            if let Some(hidden) = &hidden {
                let (cases, failures) = self.run_hidden(target, config, &watchdog, hidden);
                run.cases += cases;
                run.failed |= !failures.is_empty();
                report.failures.extend(failures);
            }
            run.millis = started.elapsed().as_millis() as u64;
            report.runs.push(run);
        }
        // mutants: equivalent the watchdog is dropped at the end of the function anyway; this only stops it sooner
        drop(watchdog);
        if let Some(hidden) = hidden {
            report.hidden = hidden.summary();
        }
        report
    }

    /// Runs `target`'s hidden family; returns how many variants ran and the failures, each
    /// already through the guard.
    fn run_hidden(
        &self,
        target: &Target,
        config: &Config,
        watchdog: &Watchdog,
        hidden: &Hidden,
    ) -> (u64, Vec<Failure>) {
        let Some(store) = hidden.setup.store() else {
            return (0, Vec::new());
        };
        // A target whose name is not a plain family name has no hidden variants.
        let Ok(family) = Family::fuzz(&target.name) else {
            return (0, Vec::new());
        };
        let store_failure = |err: crate::hidden::HiddenError| {
            let id = VariantId {
                family: family.clone(),
                index: 0,
            };
            let failure = Failure::hidden(
                &target.name,
                id,
                FailureKind::Hidden {
                    kind: "store",
                    place: Some(err.to_string()),
                },
            );
            (0, vec![hidden.guarded(failure)])
        };
        let count = match store.count(&family) {
            Ok(count) => count,
            Err(err) => return store_failure(err),
        };
        let indices: Vec<u32> = match config.hidden {
            Some(n) if n < count => vec![n],
            Some(_) => Vec::new(),
            None => (0..count).collect(),
        };
        let mut ran = 0;
        for index in indices {
            let id = VariantId {
                family: family.clone(),
                index,
            };
            let variant = match store.fetch(&id) {
                Ok(variant) => variant,
                Err(err) => return store_failure(err),
            };
            let mut input = variant.bytes().to_vec();
            if let Some(fixup) = &target.fixup {
                fixup(&mut input);
            }
            // mutants: equivalent defence in depth: no failure text holds variant bytes today; the guard it feeds is tested apart
            hidden.add(&variant);
            let hang_line = hidden
                .guarded(Failure::hidden(
                    &target.name,
                    id.clone(),
                    FailureKind::Hidden {
                        kind: "hang",
                        place: None,
                    },
                ))
                .to_string();
            let outcome = self.check(
                target,
                config,
                watchdog,
                None,
                &input,
                Some((id.clone(), hang_line)),
            );
            ran += 1;
            if let Some(fail) = outcome {
                hidden.count(ran);
                let failure = Failure::hidden(&target.name, id, fail.hidden());
                return (ran, vec![hidden.guarded(failure)]);
            }
        }
        hidden.count(ran);
        (ran, Vec::new())
    }

    /// Runs one input: `None` when it passes. A hidden input (`hidden` is its id and the line
    /// a hang prints) is never written to the trace folder.
    fn check(
        &self,
        target: &Target,
        config: &Config,
        watchdog: &Watchdog,
        case: Option<u64>,
        input: &[u8],
        hidden: Option<(VariantId, String)>,
    ) -> Option<Fail> {
        if let (Some(dir), None) = (&config.trace, &hidden) {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(dir.join(format!("{}.bin", target.name)), input);
        }
        watchdog.begin(&target.name, config.seed, case, input, hidden);
        if let Some(probe) = self.probe {
            (probe.reset)();
        }
        FUZZING.with(|f| f.set(true));
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| (target.run)(input)));
        FUZZING.with(|f| f.set(false));
        let largest = self.probe.map(|probe| (probe.largest)());
        watchdog.end();
        if let Err(payload) = outcome {
            let (message, place) = LAST_PANIC
                .with(|p| p.borrow_mut().take())
                .unwrap_or_else(|| (payload_text(payload.as_ref()), String::new()));
            return Some(Fail::Panic { message, place });
        }
        let bound = target.bound.limit(input.len());
        match largest {
            Some(bytes) if bytes > bound => Some(Fail::Alloc { bytes, bound }),
            _ => None,
        }
    }
}

/// How one input failed, before it is reported as public or hidden.
enum Fail {
    Panic { message: String, place: String },
    Alloc { bytes: u64, bound: u64 },
}

impl Fail {
    fn public(self) -> FailureKind {
        match self {
            Self::Panic { message, place } if place.is_empty() => FailureKind::Panic(message),
            Self::Panic { message, place } => FailureKind::Panic(format!("{message} at {place}")),
            Self::Alloc { bytes, bound } => FailureKind::Alloc { bytes, bound },
        }
    }

    /// The kind and the place only.
    fn hidden(self) -> FailureKind {
        match self {
            Self::Panic { place, .. } => FailureKind::Hidden {
                kind: "panic",
                place: (!place.is_empty()).then_some(place),
            },
            Self::Alloc { .. } => FailureKind::Hidden {
                kind: "alloc",
                place: None,
            },
        }
    }
}

/// A run's hidden variants: the store's setup, the guard over every variant fetched, and the
/// count for the report's line.
struct Hidden<'a> {
    setup: HiddenSetup<'a>,
    guard: RefCell<Guard>,
    ran: Cell<u64>,
    targets: Cell<u64>,
}

/// The setup, borrowed from the fuzzer or owned when read from the environment.
enum HiddenSetup<'a> {
    Borrowed(&'a Setup),
    Owned(Setup),
}

impl HiddenSetup<'_> {
    fn get(&self) -> &Setup {
        match self {
            Self::Borrowed(setup) => setup,
            Self::Owned(setup) => setup,
        }
    }

    fn store(&self) -> Option<&dyn crate::hidden::VariantStore> {
        self.get().store()
    }
}

impl<'a> Hidden<'a> {
    fn new(setup: &'a Setup) -> Self {
        Self::from(HiddenSetup::Borrowed(setup))
    }

    fn from(setup: HiddenSetup<'a>) -> Self {
        let guard = match setup.store() {
            Some(store) => Guard::for_store(store),
            None => Guard::new(),
        };
        Self {
            setup,
            guard: RefCell::new(guard),
            ran: Cell::new(0),
            targets: Cell::new(0),
        }
    }

    fn add(&self, variant: &crate::hidden::Variant) {
        self.guard.borrow_mut().with_variant(variant);
    }

    fn count(&self, ran: u64) {
        if ran > 0 {
            self.ran.set(self.ran.get() + ran);
            self.targets.set(self.targets.get() + 1);
        }
    }

    /// `failure`, or a failure that says its output was withheld when the guard finds any of
    /// a variant or the store in what it would print.
    fn guarded(&self, failure: Failure) -> Failure {
        let text = format!("{failure}\n{failure:?}");
        match self.guard.borrow().check(&text) {
            Ok(()) => failure,
            Err(_) => Failure {
                kind: FailureKind::Hidden {
                    kind: "withheld",
                    place: None,
                },
                ..failure
            },
        }
    }

    fn summary(&self) -> String {
        let setup = self.setup.get();
        match setup {
            Setup::Ready { .. } => format!(
                "{}; {} variants run over {} targets",
                setup.line(),
                self.ran.get(),
                self.targets.get()
            ),
            _ => setup.line(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutations_stay_under_the_length_and_change_the_input() {
        let seeds = vec![(0u8..200).collect::<Vec<u8>>()];
        let mut changed = 0;
        for case in 0..2000 {
            let mut rng = case_rng(7, "t", case);
            let out = mutate(&mut rng, &seeds, 150);
            assert!(out.len() <= 150);
            if out != seeds[0] {
                changed += 1;
            }
        }
        // Truncation to 150 alone changes every input here; the check is that nothing panics
        // and the length holds. Without the cap most inputs still differ.
        assert_eq!(changed, 2000);
        let mut differ = 0;
        for case in 0..2000 {
            let mut rng = case_rng(7, "t", case);
            if mutate(&mut rng, &seeds, usize::MAX) != seeds[0] {
                differ += 1;
            }
        }
        assert!(differ > 1900, "{differ} of 2000 changed");
    }

    #[test]
    fn empty_seeds_and_empty_inputs_are_handled() {
        for case in 0..500 {
            let mut rng = case_rng(1, "empty", case);
            let _ = mutate(&mut rng, &[], 64);
            let _ = mutate(&mut rng, &[Vec::new()], 64);
        }
    }

    #[test]
    fn the_environment_sets_the_run() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert_eq!(Config::from_lookup(env(&[])), Config::default());
        let nightly = Config::from_lookup(env(&[(SEED_ENV, "0x10"), (SECONDS_ENV, "30")]));
        assert_eq!(nightly.seed, 16);
        assert_eq!(nightly.cases, None);
        assert_eq!(nightly.seconds, Some(30));
        let both = Config::from_lookup(env(&[(CASES_ENV, "5"), (SECONDS_ENV, "30")]));
        assert_eq!(both.cases, Some(5));
        let filtered = Config::from_lookup(env(&[(TARGET_ENV, "mted"), (HANG_ENV, "0")]));
        assert_eq!(filtered.filter.as_deref(), Some("mted"));
        assert_eq!(filtered.hang_s, 1);
        let everything = Config::from_lookup(env(&[
            (SEED_ENV, " 42 "),
            (CASES_ENV, "9"),
            (TARGET_ENV, "png"),
            (REPLAY_ENV, "/r/case.bin"),
            (HANG_ENV, "3"),
            (TRACE_ENV, "/t"),
            (HIDDEN_ENV, "0x2"),
        ]));
        assert_eq!(
            everything,
            Config {
                seed: 42,
                cases: Some(9),
                seconds: None,
                filter: Some("png".into()),
                replay: Some(PathBuf::from("/r/case.bin")),
                hang_s: 3,
                trace: Some(PathBuf::from("/t")),
                hidden: Some(2),
            }
        );
        // Set but empty is not set.
        let empty = Config::from_lookup(env(&[
            (SEED_ENV, ""),
            (TARGET_ENV, ""),
            (REPLAY_ENV, ""),
            (TRACE_ENV, ""),
            (HIDDEN_ENV, ""),
        ]));
        assert_eq!(empty, Config::default());
        assert_eq!(parse_u64("0xff"), Some(255));
        assert_eq!(parse_u64("ff"), None);
        let typo = std::panic::catch_unwind(|| Config::from_lookup(env(&[(CASES_ENV, "ten")])));
        assert!(typo.is_err(), "a value that does not parse panics");
        let past =
            std::panic::catch_unwind(|| Config::from_lookup(env(&[(HIDDEN_ENV, "4294967296")])));
        assert!(past.is_err(), "an index past u32 panics");
        assert!(Config::from_lookup(env(&[(HIDDEN_ENV, "4294967295")])).hidden == Some(u32::MAX));
    }

    #[test]
    fn a_config_keeps_the_targets_its_filter_names() {
        let all = Config::default();
        assert!(all.keeps("anything"));
        let some = Config {
            filter: Some("mesh".into()),
            ..Config::default()
        };
        assert!(some.keeps("skinned_mesh_v2"));
        assert!(!some.keeps("texture"));
    }

    #[test]
    fn failures_print_the_line_xtask_fuzz_reads() {
        assert_eq!(
            FailureKind::Panic("boom at a.rs:3".into()).to_string(),
            "panicked: boom at a.rs:3"
        );
        assert_eq!(
            FailureKind::Alloc {
                bytes: 9000,
                bound: 100
            }
            .to_string(),
            "asked for 9000 bytes in one allocation, over its bound of 100"
        );
        assert_eq!(FailureKind::Hang.to_string(), "ran past its time");
        assert_eq!(FailureKind::Hang.label(), "hang");
        let hidden = FailureKind::Hidden {
            kind: "panic",
            place: Some("src/a.rs:9".into()),
        };
        assert_eq!(hidden.label(), "panic");
        assert_eq!(
            hidden.to_string(),
            "a hidden variant failed: panic at src/a.rs:9 (its message, sizes and bytes are withheld)"
        );
        assert_eq!(
            FailureKind::Hidden {
                kind: "alloc",
                place: None
            }
            .to_string(),
            "a hidden variant failed: alloc (its message, sizes and bytes are withheld)"
        );
        let krate = std::env::var("CARGO_PKG_NAME").unwrap();
        let public = Failure {
            target: "png".into(),
            seed: 0x2a,
            case: Some(7),
            kind: FailureKind::Alloc {
                bytes: 9000,
                bound: 100,
            },
            input_len: 12,
            reproducer: Some(PathBuf::from("/k/r.bin")),
            variant: None,
        };
        assert_eq!(
            public.to_string(),
            format!(
                "fuzz failure: target=png seed=0x2a case=7 kind=alloc len=12 reproducer=/k/r.bin\n  \
                 asked for 9000 bytes in one allocation, over its bound of 100\n  replay: \
                 EUC_FUZZ_TARGET=png EUC_FUZZ_REPLAY=/k/r.bin cargo test -p {krate} --test fuzz"
            )
        );
        let replayed = Failure {
            case: None,
            reproducer: None,
            kind: FailureKind::Hang,
            ..public.clone()
        };
        assert_eq!(
            replayed.to_string(),
            format!(
                "fuzz failure: target=png seed=0x2a case=replay kind=hang len=12 reproducer=none\n  \
                 ran past its time\n  replay: EUC_FUZZ_TARGET=png cargo test -p {krate} --test fuzz"
            )
        );
        let id = VariantId {
            family: Family::fuzz("png").unwrap(),
            index: 3,
        };
        let secret = Failure::hidden(
            "png",
            id,
            FailureKind::Hidden {
                kind: "hang",
                place: None,
            },
        );
        assert_eq!(
            (
                secret.seed,
                secret.case,
                secret.input_len,
                &secret.reproducer
            ),
            (0, None, 0, &None)
        );
        assert_eq!(
            secret.to_string(),
            format!(
                "fuzz failure: target=png variant=fuzz.png#3 kind=hang\n  a hidden variant failed: \
                 hang (its message, sizes and bytes are withheld)\n  replay on the gate host: \
                 EUC_FUZZ_TARGET=png EUC_FUZZ_HIDDEN=3 cargo test -p {krate} --test fuzz"
            )
        );
        let report = Report {
            runs: vec![
                TargetRun {
                    target: "png".into(),
                    cases: 200,
                    millis: 31,
                    failed: true,
                },
                TargetRun {
                    target: "wav".into(),
                    cases: 5,
                    millis: 0,
                    failed: false,
                },
            ],
            failures: vec![replayed.clone()],
            hidden: "hidden variants: skipped".into(),
        };
        assert_eq!(
            report.to_string(),
            format!(
                "fuzz hidden variants: skipped\nfuzz target png: 200 inputs in 31 ms, FAILED\n\
                 fuzz target wav: 5 inputs in 0 ms\n{replayed}\n"
            )
        );
        assert_eq!(Report::default().to_string(), "");
    }

    #[test]
    fn a_hidden_failure_that_would_show_a_fetched_variant_is_withheld() {
        let setup = Setup::NotConfigured;
        let hidden = Hidden::new(&setup);
        let id = VariantId {
            family: Family::fuzz("t").unwrap(),
            index: 0,
        };
        let bytes = b"VARIANT-BYTES-0123456789";
        let failure = |place: &str| {
            Failure::hidden(
                "t",
                id.clone(),
                FailureKind::Hidden {
                    kind: "panic",
                    place: Some(place.into()),
                },
            )
        };
        let leaking = format!("src/{}.rs:1", String::from_utf8_lossy(bytes));
        // Before the variant is added the guard knows nothing of it.
        assert_eq!(hidden.guarded(failure(&leaking)).kind.label(), "panic");
        hidden.add(&crate::hidden::Variant::new(id.clone(), bytes.to_vec()));
        let withheld = hidden.guarded(failure(&leaking));
        assert_eq!(
            withheld.kind,
            FailureKind::Hidden {
                kind: "withheld",
                place: None
            }
        );
        assert_eq!(withheld.variant, Some(id.clone()));
        assert_eq!(hidden.guarded(failure("src/a.rs:1")).kind.label(), "panic");
        assert_eq!(hidden.summary(), setup.line());
    }

    #[test]
    fn the_probe_and_bound_defaults() {
        let probe = AllocProbe {
            reset: || {},
            largest: || 0,
        };
        assert_eq!(format!("{probe:?}"), "AllocProbe");
        assert_eq!(AllocBound::default(), AllocBound::DEFAULT);
        assert_eq!(AllocBound::DEFAULT.limit(0), 1 << 20);
        assert_eq!(AllocBound::DEFAULT.limit(1 << 20), 16 << 20);
    }

    /// FNV-1a over a stream of byte strings, each followed by its length.
    fn digest<'a>(inputs: impl IntoIterator<Item = &'a [u8]>) -> u64 {
        let mut all = Vec::new();
        for input in inputs {
            all.extend_from_slice(input);
            all.extend_from_slice(&(input.len() as u64).to_le_bytes());
        }
        name_hash_bytes(&all)
    }

    fn name_hash_bytes(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn the_random_stream_is_splitmix64() {
        // The reference splitmix64 outputs for seed 0.
        let mut rng = Rng::new(0);
        assert_eq!(rng.next_u64(), 0xe220_a839_7b1d_cdaf);
        assert_eq!(rng.next_u64(), 0x6e78_9e6a_a1b9_65f4);
        assert_eq!(rng.next_u64(), 0x06c4_5d18_8009_454f);
        let mut rng = Rng::new(0);
        assert_eq!(rng.below(0), 0);
        assert_eq!(rng.below(1000), (0xe220_a839_7b1d_cdafu64 % 1000) as usize);
        assert_eq!(rng.below(7), (0x6e78_9e6a_a1b9_65f4u64 % 7) as usize);
        assert!((0..200).all(|_| rng.one_in(1) && rng.one_in(0)));
        let hits = (0..4000).filter(|_| rng.one_in(4)).count();
        assert!((800..1200).contains(&hits), "{hits} of 4000");
    }

    #[test]
    fn inputs_follow_the_seed_the_name_and_the_case() {
        assert_eq!(name_hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(name_hash("a"), 0xaf63_dc4c_8601_ec8c);
        let first = |seed, name, case| case_rng(seed, name, case).next_u64();
        assert_eq!(first(7, "t", 3), first(7, "t", 3));
        assert_ne!(first(7, "t", 3), first(7, "t", 4));
        assert_ne!(first(7, "t", 3), first(8, "t", 3));
        assert_ne!(first(7, "t", 3), first(7, "u", 3));
        assert_eq!(
            [
                first(0, "", 0),
                first(7, "mted", 1),
                first(u64::MAX, "t", 99)
            ],
            [
                13_580_814_506_428_387_636,
                1_638_218_436_525_756_785,
                12_919_978_538_212_436_144
            ]
        );
    }

    #[test]
    fn the_mutator_is_pinned() {
        // Reproducers name a seed and a case: the inputs they stand for must not move. A
        // change here changes every reproducer and needs a reason.
        let seeds = vec![
            (0u8..64).collect::<Vec<u8>>(),
            b"RIFF\x10\0\0\0WAVEfmt ".to_vec(),
            vec![0xff; 9],
            Vec::new(),
        ];
        let inputs: Vec<Vec<u8>> = (0..3000)
            .map(|case| mutate(&mut case_rng(11, "pinned", case), &seeds, 300))
            .collect();
        assert_eq!(
            digest(inputs.iter().map(Vec::as_slice)),
            17_417_411_927_180_529_365
        );
        // One seed of one byte, then no seed at all, reach the short paths.
        let tiny: Vec<Vec<u8>> = (0..3000)
            .map(|case| mutate(&mut case_rng(5, "tiny", case), &[vec![7]], 64))
            .collect();
        assert_eq!(
            digest(tiny.iter().map(Vec::as_slice)),
            14_614_459_966_284_648_339
        );
        let none: Vec<Vec<u8>> = (0..500)
            .map(|case| mutate(&mut case_rng(5, "none", case), &[], 64))
            .collect();
        assert_eq!(
            digest(none.iter().map(Vec::as_slice)),
            11_905_433_649_174_662_100
        );
        assert!(none.iter().all(|input| input.len() <= 64));
        assert!(none.iter().filter(|input| !input.is_empty()).count() > 400);
        let mut values = Vec::new();
        for width in [1, 2, 4, 8] {
            let mut rng = case_rng(3, "interesting", width as u64);
            values.extend((0..200).map(|_| interesting(&mut rng, width, 40)));
        }
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(name_hash_bytes(&bytes), 14_266_225_017_634_109_419);
    }

    #[test]
    fn interesting_values_are_the_edges_of_each_width() {
        let mut seen = std::collections::BTreeSet::new();
        let mut rng = Rng::new(9);
        for _ in 0..5000 {
            let v = interesting(&mut rng, 2, 40);
            assert!(v <= 0xffff, "{v:#x}");
            seen.insert(v);
        }
        for edge in [0, 1, 0xffff, 0x7fff, 0x8000, 0xfffe, 40, 41] {
            assert!(seen.contains(&edge), "{edge:#x} never came up");
        }
        let mut rng = Rng::new(9);
        let wide: std::collections::BTreeSet<u64> =
            (0..5000).map(|_| interesting(&mut rng, 8, 3)).collect();
        for edge in [
            u64::MAX,
            u64::MAX >> 1,
            (u64::MAX >> 1) + 1,
            u64::MAX - 1,
            0xffff_ffff,
        ] {
            assert!(wide.contains(&edge), "{edge:#x} never came up");
        }
    }

    #[test]
    fn bounds_scale_with_the_input() {
        let bound = AllocBound {
            floor: 100,
            per_byte: 4,
        };
        assert_eq!(bound.limit(10), 100);
        assert_eq!(bound.limit(1000), 4000);
        assert_eq!(bound.limit(usize::MAX), u64::MAX);
    }
}
