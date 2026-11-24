//! The environment module's cook side (environment spec, Crate(s)): today the cloud noise set
//! (ENV-21); ocean spectra and river flow maps come with their features.
//!
//! The clouds' three noises (shape 128³, detail 32³, coverage 256²) are made by one cook step,
//! [`CloudNoiseStep`] (`euc.env.cloud_noise`), keyed by its one input, the [`CloudNoiseRecipe`]:
//! the procedural noise's version and the sizes. Its output is the set in the `MCNS` format
//! ([`euc_env_render::CloudNoiseSet::encode`]); the feature uploads it in place of its GPU
//! bake ([`euc_env_render::EnvironmentHandle::set_cloud_noise`]), and the CPU twin reads the
//! same texels.
//!
//! The step is [`euc_ddc::Determinism::Strict`]: the noise uses only `f32` add, subtract,
//! multiply, divide, floor and square root, and integer hashing, each correctly rounded on
//! every machine, and the slices are made through [`CookCtx::par_map`] and joined in order, so
//! the bytes never depend on the worker count. A project cook runs it on
//! `euc_asset_pipeline::Cooker::step_runner`, so the set is made once and then read from the
//! derived-data cache, local or shared.

#![forbid(unsafe_code)]

use euc_ddc::{CacheKey, CookCtx, CookStep, StepError, StepInputs, StepRunner};
use euc_env_render::clouds::{COVER_NOISE_SIZE, DETAIL_NOISE_SIZE, SHAPE_NOISE_SIZE};
use euc_env_render::{CloudNoiseError, CloudNoiseSet, CLOUD_NOISE_GENERATOR_VERSION};

/// The name of the cloud noise step in cache keys and cook reports.
pub const CLOUD_NOISE_STEP: &str = "euc.env.cloud_noise";
/// The step's own version: the recipe's encoding and how the set is put together. The
/// noise's own version is in the recipe ([`CLOUD_NOISE_GENERATOR_VERSION`]).
pub const CLOUD_NOISE_STEP_VERSION: u32 = 1;

const RECIPE_MAGIC: [u8; 4] = *b"MCNR";
const RECIPE_VERSION: u16 = 1;

/// What the cloud noise step makes: the procedural noise's version and the three sizes. Its
/// encoding is the step's one input, `recipe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudNoiseRecipe {
    /// [`CLOUD_NOISE_GENERATOR_VERSION`] when the set was asked for.
    pub generator: u32,
    pub shape: u32,
    pub detail: u32,
    pub cover: u32,
}

impl CloudNoiseRecipe {
    /// The set the engine's clouds read: this build's noise at the sizes the shaders sample.
    pub fn engine() -> Self {
        Self {
            generator: CLOUD_NOISE_GENERATOR_VERSION,
            shape: SHAPE_NOISE_SIZE,
            detail: DETAIL_NOISE_SIZE,
            cover: COVER_NOISE_SIZE,
        }
    }

    /// `magic "MCNR", version u16, generator u32, shape u16, detail u16, cover u16`,
    /// little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16);
        out.extend_from_slice(&RECIPE_MAGIC);
        out.extend_from_slice(&RECIPE_VERSION.to_le_bytes());
        out.extend_from_slice(&self.generator.to_le_bytes());
        for size in [self.shape, self.detail, self.cover] {
            out.extend_from_slice(&(size.min(u32::from(u16::MAX)) as u16).to_le_bytes());
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let bad = || "not a cloud noise recipe of this version".to_string();
        if bytes.len() != 16 || bytes[..4] != RECIPE_MAGIC {
            return Err(bad());
        }
        let u16_at = |at: usize| u32::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
        if u16_at(4) != u32::from(RECIPE_VERSION) {
            return Err(bad());
        }
        Ok(Self {
            generator: u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]),
            shape: u16_at(10),
            detail: u16_at(12),
            cover: u16_at(14),
        })
    }

    /// Why this build cannot make the set, if it cannot: another noise version or other sizes.
    pub fn check(&self) -> Result<(), String> {
        let engine = Self::engine();
        if self.generator != engine.generator {
            return Err(format!(
                "the recipe asks for cloud noise version {}; this build makes version {}",
                self.generator, engine.generator
            ));
        }
        if (self.shape, self.detail, self.cover) != (engine.shape, engine.detail, engine.cover) {
            return Err(format!(
                "the recipe asks for noise of {}³, {}³ and {}²; the clouds read {}³, {}³ and {}²",
                self.shape, self.detail, self.cover, engine.shape, engine.detail, engine.cover
            ));
        }
        Ok(())
    }
}

/// The cloud noise cook step: the recipe in, the encoded set out.
#[derive(Clone, Copy, Debug, Default)]
pub struct CloudNoiseStep;

impl CookStep for CloudNoiseStep {
    fn name(&self) -> &'static str {
        CLOUD_NOISE_STEP
    }

    fn version(&self) -> u32 {
        CLOUD_NOISE_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let recipe = CloudNoiseRecipe::decode(ctx.input("recipe")?)?;
        recipe.check()?;
        Ok(make_set(ctx)?.encode())
    }
}

/// The procedural set, its z slices on the step's workers.
fn make_set(ctx: &CookCtx<'_>) -> Result<CloudNoiseSet, String> {
    let shape_slices: Vec<u32> = (0..SHAPE_NOISE_SIZE).collect();
    let detail_slices: Vec<u32> = (0..DETAIL_NOISE_SIZE).collect();
    let shape = ctx
        .par_map(&shape_slices, |z| CloudNoiseSet::procedural_shape_slice(*z))
        .into_iter()
        .flatten()
        .collect();
    let detail = ctx
        .par_map(&detail_slices, |z| {
            CloudNoiseSet::procedural_detail_slice(*z)
        })
        .into_iter()
        .flatten()
        .collect();
    CloudNoiseSet::new(shape, detail, CloudNoiseSet::procedural_cover()).map_err(|e| e.to_string())
}

/// Why a cloud noise set was not cooked.
#[derive(Debug, thiserror::Error)]
pub enum CloudNoiseCookError {
    #[error(transparent)]
    Step(#[from] StepError),
    /// The cache answered with bytes that are not a set.
    #[error("the cached cloud noise set does not decode: {0}")]
    Decode(#[from] CloudNoiseError),
}

/// A cooked set.
#[derive(Clone, Debug)]
pub struct CloudNoiseCook {
    pub set: CloudNoiseSet,
    /// The set in the `MCNS` format, as the cache holds it.
    pub bytes: Vec<u8>,
    pub key: CacheKey,
    pub cache_hit: bool,
    /// `Some(true)` when the double-cook sample cooked the step again and found the same bytes.
    pub verified: Option<bool>,
}

/// Cooks cloud noise sets through the derived-data cache.
#[derive(Clone, Copy)]
pub struct CloudNoiseCooker<'a> {
    /// The cook's step runner (`Cooker::step_runner`): its cache, local and shared, its
    /// workers and its double-cook sample.
    pub runner: &'a StepRunner,
}

impl CloudNoiseCooker<'_> {
    /// The set `recipe` names: from the cache when it holds it, cooked otherwise.
    pub fn cook(&self, recipe: &CloudNoiseRecipe) -> Result<CloudNoiseCook, CloudNoiseCookError> {
        let encoded = recipe.encode();
        let inputs = StepInputs::new().with("recipe", &encoded);
        let out = self.runner.run(&CloudNoiseStep, &inputs)?;
        let set = CloudNoiseSet::decode(&out.bytes)?;
        Ok(CloudNoiseCook {
            set,
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            verified: out.verified,
        })
    }

    /// The key the set `recipe` names is cached under.
    pub fn key(&self, recipe: &CloudNoiseRecipe) -> CacheKey {
        let encoded = recipe.encode();
        self.runner
            .key(&CloudNoiseStep, &StepInputs::new().with("recipe", &encoded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipe_round_trips_and_only_the_engines_is_made() {
        let recipe = CloudNoiseRecipe::engine();
        assert_eq!(CloudNoiseRecipe::decode(&recipe.encode()).unwrap(), recipe);
        assert!(recipe.check().is_ok());
        assert!(CloudNoiseRecipe::decode(&recipe.encode()[..15]).is_err());
        let mut foreign = recipe.encode();
        foreign[0] = b'X';
        assert!(CloudNoiseRecipe::decode(&foreign).is_err());
        let older = CloudNoiseRecipe {
            generator: recipe.generator + 1,
            ..recipe
        };
        assert!(older.check().unwrap_err().contains("version"));
        let small = CloudNoiseRecipe {
            shape: 64,
            ..recipe
        };
        assert!(small.check().unwrap_err().contains("64³"));
    }
}
