//! The import as a cook step: keyed on the map's bytes, its other files, the level and the
//! options, cached in the derived-data cache and checked by the double cook.

use std::collections::BTreeMap;

use euc_ddc::{CookCtx, CookStep, StepInputs, StepRunner};

use euc_tilemap::{write_chunked, ChunkOptions, TileMapAsset};

use crate::world::world_files;
use crate::{assemble_world, dependencies, ImportError, ImportOptions, MapFormat};

/// The step's name in the cache.
pub const IMPORT_STEP: &str = "euc.tilemap.import";
/// Bump when the same inputs cook to different bytes.
pub const IMPORT_STEP_VERSION: u32 = 1;

/// The chunked cook's name in the cache (TILE-05): the import, then `write_chunked`.
pub const CHUNKS_STEP: &str = "euc.tilemap.chunks";
/// Bump when the same inputs cook to different chunked bytes.
pub const CHUNKS_STEP_VERSION: u32 = 1;

/// The world cook's name in the cache (TILE-18): every map imported and joined into one file.
pub const WORLD_STEP: &str = "euc.tilemap.world";
/// Bump when the same inputs cook to a different world.
pub const WORLD_STEP_VERSION: u32 = 1;

/// A cooked map: `TileMapAsset` RON (or, from the chunked cook, a `.tilechunks` file), and
/// what the import left out or changed.
#[derive(Clone, Debug, PartialEq)]
pub struct CookedMap {
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
    pub cache_hit: bool,
}

/// Cooks maps through a [`StepRunner`].
pub struct MapCooker<'a> {
    runner: &'a StepRunner,
}

struct ImportStep;

/// The import, then the map cut into chunks (TILE-05).
struct ChunksStep;

/// Every map of a world joined into one chunked map (TILE-18).
struct WorldStep;

/// Inputs other than the map's other files.
const SOURCE: &str = "source";
const PATH: &str = "path";
/// The LDtk level, or the LDtk world for the world cook; empty for none.
const LEVEL: &str = "level";
const OPTIONS: &str = "options";
/// The chunked cook's [`ChunkOptions`], as RON.
const CHUNKS: &str = "chunks";
/// The prefix of each other file's input name; the rest is its content path.
const FILE: &str = "file:";

impl CookStep for ImportStep {
    fn name(&self) -> &'static str {
        IMPORT_STEP
    }

    fn version(&self) -> u32 {
        IMPORT_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        Ok(import(ctx)?.to_ron().into_bytes())
    }
}

impl CookStep for ChunksStep {
    fn name(&self) -> &'static str {
        CHUNKS_STEP
    }

    fn version(&self) -> u32 {
        CHUNKS_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let chunks = chunk_options(ctx)?;
        let asset = import(ctx)?;
        write_chunked(&asset, &chunks).map_err(|e| e.to_string())
    }
}

impl CookStep for WorldStep {
    fn name(&self) -> &'static str {
        WORLD_STEP
    }

    fn version(&self) -> u32 {
        WORLD_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let chunks = chunk_options(ctx)?;
        let (path, world) = (text(ctx, PATH)?, text(ctx, LEVEL)?);
        let world = Some(world.as_str()).filter(|w| !w.is_empty());
        let (options, files) = (import_options(ctx)?, files(ctx)?);
        let out = assemble_world(&path, ctx.input(SOURCE)?, world, &files, &options, &chunks)
            .map_err(|e| e.to_string())?;
        for warning in out.warnings {
            ctx.warn(warning);
        }
        Ok(out.bytes)
    }
}

fn text(ctx: &CookCtx<'_>, name: &str) -> Result<String, String> {
    String::from_utf8(ctx.input(name)?.to_vec()).map_err(|_| format!("{name} is not UTF-8"))
}

fn chunk_options(ctx: &CookCtx<'_>) -> Result<ChunkOptions, String> {
    ron::from_str(&text(ctx, CHUNKS)?).map_err(|e| format!("chunk options: {e}"))
}

fn import_options(ctx: &CookCtx<'_>) -> Result<ImportOptions, String> {
    ron::from_str(&text(ctx, OPTIONS)?).map_err(|e| format!("import options: {e}"))
}

/// The map's other files, by content path.
fn files(ctx: &CookCtx<'_>) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut files = BTreeMap::new();
    for name in ctx.input_names().filter(|n| n.starts_with(FILE)) {
        files.insert(name[FILE.len()..].to_string(), ctx.input(name)?.to_vec());
    }
    Ok(files)
}

/// The import the map steps run, its warnings handed to the cache.
fn import(ctx: &mut CookCtx<'_>) -> Result<TileMapAsset, String> {
    let (path, level) = (text(ctx, PATH)?, text(ctx, LEVEL)?);
    let (options, files) = (import_options(ctx)?, files(ctx)?);
    let source = ctx.input(SOURCE)?;
    let imported = match MapFormat::from_path(&path) {
        Some(MapFormat::Ldtk) => crate::import_ldtk(&path, source, &level, &files, &options),
        _ => crate::import_tiled(&path, source, &files, &options),
    }
    .map_err(|e| e.to_string())?;
    for warning in imported.warnings {
        ctx.warn(warning);
    }
    Ok(imported.asset)
}

impl<'a> MapCooker<'a> {
    pub fn new(runner: &'a StepRunner) -> Self {
        Self { runner }
    }

    /// Cooks the map at content path `path` (one `level` of an LDtk project), reading it and
    /// its other files through `read`.
    pub fn cook(
        &self,
        path: &str,
        level: Option<&str>,
        options: &ImportOptions,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<CookedMap, ImportError> {
        let inputs = Inputs::read(path, level, options, read)?;
        let out = self
            .runner
            .run(&ImportStep, &inputs.step())
            .map_err(|e| ImportError::new(path, e.to_string()))?;
        Ok(CookedMap {
            bytes: out.bytes,
            warnings: out.warnings,
            cache_hit: out.cache_hit,
        })
    }

    /// Cooks the map twice past the cache, with one worker and with several, and says whether
    /// the bytes matched.
    pub fn double_cook(
        &self,
        path: &str,
        level: Option<&str>,
        options: &ImportOptions,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<bool, ImportError> {
        let inputs = Inputs::read(path, level, options, read)?;
        self.runner
            .double_cook(&ImportStep, &inputs.step())
            .map(|d| d.same())
            .map_err(|e| ImportError::new(path, e.to_string()))
    }
}

impl MapCooker<'_> {
    /// Cooks the map at `path` as [`cook`](Self::cook) does, then cuts it into chunks with
    /// `chunks` (TILE-05): the step `euc.tilemap.chunks`, keyed on the import's inputs and the
    /// chunk options. The bytes are the `.tilechunks` file a game writes beside its content.
    pub fn cook_chunked(
        &self,
        path: &str,
        level: Option<&str>,
        options: &ImportOptions,
        chunks: &ChunkOptions,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<CookedMap, ImportError> {
        chunks
            .validate()
            .map_err(|e| ImportError::new(path, e.to_string()))?;
        let inputs = Inputs::read(path, level, options, read)?;
        let chunks = chunks.to_ron();
        let out = self
            .runner
            .run(&ChunksStep, &inputs.step().with(CHUNKS, chunks.as_bytes()))
            .map_err(|e| ImportError::new(path, e.to_string()))?;
        Ok(CookedMap {
            bytes: out.bytes,
            warnings: out.warnings,
            cache_hit: out.cache_hit,
        })
    }

    /// [`double_cook`](Self::double_cook) for the chunked cook.
    pub fn double_cook_chunked(
        &self,
        path: &str,
        level: Option<&str>,
        options: &ImportOptions,
        chunks: &ChunkOptions,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<bool, ImportError> {
        let inputs = Inputs::read(path, level, options, read)?;
        let chunks = chunks.to_ron();
        self.runner
            .double_cook(&ChunksStep, &inputs.step().with(CHUNKS, chunks.as_bytes()))
            .map(|d| d.same())
            .map_err(|e| ImportError::new(path, e.to_string()))
    }
}

impl MapCooker<'_> {
    /// Cooks a whole world into one `.tilechunks` file (TILE-18): every map of the Tiled
    /// `.world` file at `path`, or every level of an LDtk project's world (`world` names one of
    /// several), as [`assemble_world`] joins them. The step `euc.tilemap.world`, keyed on every
    /// file the world reads and the options.
    pub fn cook_world(
        &self,
        path: &str,
        world: Option<&str>,
        options: &ImportOptions,
        chunks: &ChunkOptions,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<CookedMap, ImportError> {
        let inputs = Inputs::read_world(path, world, options, read)?;
        let chunks = chunks.to_ron();
        let out = self
            .runner
            .run(&WorldStep, &inputs.step().with(CHUNKS, chunks.as_bytes()))
            .map_err(|e| ImportError::new(path, e.to_string()))?;
        Ok(CookedMap {
            bytes: out.bytes,
            warnings: out.warnings,
            cache_hit: out.cache_hit,
        })
    }

    /// [`double_cook`](Self::double_cook) for the world cook.
    pub fn double_cook_world(
        &self,
        path: &str,
        world: Option<&str>,
        options: &ImportOptions,
        chunks: &ChunkOptions,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<bool, ImportError> {
        let inputs = Inputs::read_world(path, world, options, read)?;
        let chunks = chunks.to_ron();
        self.runner
            .double_cook(&WorldStep, &inputs.step().with(CHUNKS, chunks.as_bytes()))
            .map(|d| d.same())
            .map_err(|e| ImportError::new(path, e.to_string()))
    }
}

/// Everything a cook of one map is keyed on.
struct Inputs {
    path: String,
    source: Vec<u8>,
    level: String,
    options: String,
    files: BTreeMap<String, Vec<u8>>,
}

impl Inputs {
    fn read(
        path: &str,
        level: Option<&str>,
        options: &ImportOptions,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, ImportError> {
        let format = MapFormat::from_path(path)
            .filter(|f| *f != MapFormat::World)
            .ok_or_else(|| {
                ImportError::new(
                    path,
                    "not a .tmx, .tmj or .ldtk file (a .world file cooks as a world)",
                )
            })?;
        let source = read(path).map_err(|m| ImportError::new(path, m))?;
        let mut files = BTreeMap::new();
        for dep in dependencies(format, path, &source, level)? {
            let bytes = read(&dep).map_err(|m| ImportError::new(&dep, m))?;
            files.insert(format!("{FILE}{dep}"), bytes);
        }
        Ok(Self {
            path: path.to_string(),
            source,
            level: level.unwrap_or("").to_string(),
            options: options.to_ron(),
            files,
        })
    }

    fn read_world(
        path: &str,
        world: Option<&str>,
        options: &ImportOptions,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, ImportError> {
        let source = read(path).map_err(|m| ImportError::new(path, m))?;
        let files = world_files(path, &source, world, read)?;
        Ok(Self {
            path: path.to_string(),
            source,
            level: world.unwrap_or("").to_string(),
            options: options.to_ron(),
            files: files
                .into_iter()
                .map(|(name, bytes)| (format!("{FILE}{name}"), bytes))
                .collect(),
        })
    }

    fn step(&self) -> StepInputs<'_> {
        let mut inputs = StepInputs::new()
            .with(SOURCE, &self.source)
            .with(PATH, self.path.as_bytes())
            .with(LEVEL, self.level.as_bytes())
            .with(OPTIONS, self.options.as_bytes());
        for (name, bytes) in &self.files {
            inputs = inputs.with(name, bytes);
        }
        inputs
    }
}
