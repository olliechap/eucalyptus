//! The import as a cook step: keyed on the map's bytes, its other files, the level and the
//! options, cached in the derived-data cache and checked by the double cook.

use std::collections::BTreeMap;

use euc_ddc::{CookCtx, CookStep, StepInputs, StepRunner};

use crate::{dependencies, ImportError, ImportOptions, MapFormat};

/// The step's name in the cache.
pub const IMPORT_STEP: &str = "euc.tilemap.import";
/// Bump when the same inputs cook to different bytes.
pub const IMPORT_STEP_VERSION: u32 = 1;

/// A cooked map: `TileMapAsset` RON, and what the import left out or changed.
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

/// Inputs other than the map's other files.
const SOURCE: &str = "source";
const PATH: &str = "path";
const LEVEL: &str = "level";
const OPTIONS: &str = "options";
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
        let text = |name: &str| -> Result<String, String> {
            String::from_utf8(ctx.input(name)?.to_vec()).map_err(|_| format!("{name} is not UTF-8"))
        };
        let path = text(PATH)?;
        let level = text(LEVEL)?;
        let options: ImportOptions =
            ron::from_str(&text(OPTIONS)?).map_err(|e| format!("import options: {e}"))?;
        let source = ctx.input(SOURCE)?;
        let mut files = BTreeMap::new();
        let names: Vec<&str> = ctx.input_names().filter(|n| n.starts_with(FILE)).collect();
        for name in names {
            files.insert(name[FILE.len()..].to_string(), ctx.input(name)?.to_vec());
        }
        let imported = match MapFormat::from_path(&path) {
            Some(MapFormat::Ldtk) => crate::import_ldtk(&path, source, &level, &files, &options),
            _ => crate::import_tiled(&path, source, &files, &options),
        }
        .map_err(|e| e.to_string())?;
        for warning in imported.warnings {
            ctx.warn(warning);
        }
        Ok(imported.asset.to_ron().into_bytes())
    }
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
            .ok_or_else(|| ImportError::new(path, "not a .tmx, .tmj or .ldtk file"))?;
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
