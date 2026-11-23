//! The cached cell entity cook (WPART-26): a cell's entity payload is a cook step
//! ([`euc_ddc::CookStep`]) keyed by the cell's authored entities **and by the reflected layout
//! of every component they use**, so a build whose component changed shape cooks the cell again
//! instead of serving bytes written for the old shape.
//!
//! The step's inputs, and so its key:
//!
//! - `entities`: the cell's entities as the [`EntityPayloadBuilder`] holds them, in its order:
//!   guid, then each component's path and `euc_reflect::to_binary` value.
//! - `layouts`: each component path the entities use with its [`component_layout_hash`] in the
//!   cook's [`TypeRegistry`], ascending by path.
//!
//! The step checks every value against its component's current layout as it cooks: a struct
//! value lacking a field the component requires (one without `#[reflect(default)]`) is a content
//! error at cook time, naming the entity and the component, never a cell refused at activation.
//! The authored source is the cook's caller's: a source kept in a versioned form migrates to the
//! current layout before it is handed here ([`euc_reflect::decode_versioned`]). The payload
//! records the same layout hashes, so activation in a build with other layouts refuses it before
//! it spawns anything.

use euc_ddc::{CookCtx, CookStep, StepError, StepInputs, StepRunner};
use euc_reflect::{TypeInfo, TypeKind, TypeRegistry, Value};
use euc_world::{component_layout_hash, CellId};

use crate::entities::{EntityPayloadBuilder, EntityPayloadError};

/// The name of the cell entity step in cache keys and cook reports.
pub const CELL_ENTITIES_STEP_NAME: &str = "euc.world.cell_entities";
/// The step's version. Bump it on any change to a payload's bytes for the same inputs.
pub const CELL_ENTITIES_STEP_VERSION: u32 = 1;

/// Why a cell's entities could not be cooked.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CellCookError {
    /// The entities use a component the registry lacks, or cannot be written.
    #[error("cell {cell}: {source}")]
    Payload {
        cell: CellId,
        source: EntityPayloadError,
    },
    /// The step refused the content (a value that does not fit its component) or the cache
    /// failed; the reason says which.
    #[error("cell {cell}: {reason}")]
    Step { cell: CellId, reason: String },
}

/// Cooks cells' entity payloads through the derived-data cache.
#[derive(Clone, Copy)]
pub struct CellEntityCooker<'a> {
    /// The components the cook knows: the build's reflected types.
    pub registry: &'a TypeRegistry,
    /// The cook's step runner (`Cooker::step_runner`).
    pub runner: &'a StepRunner,
}

/// One cell's cooked entity payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellCook {
    /// The payload, with each component's layout recorded.
    pub bytes: Vec<u8>,
    /// Whether the cache answered; `false` when the step was cooked this time.
    pub cache_hit: bool,
}

impl CellEntityCooker<'_> {
    /// Cooks the entity payload of `cell` from `entities`, reading from the cache whatever
    /// it holds for these entities and these layouts.
    pub fn cook(
        &self,
        cell: CellId,
        entities: &EntityPayloadBuilder,
    ) -> Result<CellCook, CellCookError> {
        let layouts = encode_layouts(self.registry, entities)
            .map_err(|source| CellCookError::Payload { cell, source })?;
        let source = encode_entities(entities);
        let step = CellEntitiesStep {
            registry: self.registry,
        };
        let inputs = StepInputs::new()
            .with("entities", &source)
            .with("layouts", &layouts);
        let output = self
            .runner
            .run(&step, &inputs)
            .map_err(|err| CellCookError::Step {
                cell,
                reason: step_error(err),
            })?;
        Ok(CellCook {
            bytes: output.bytes,
            cache_hit: output.cache_hit,
        })
    }
}

fn step_error(err: StepError) -> String {
    match err {
        StepError::Failed { reason, .. } => reason,
        other => other.to_string(),
    }
}

/// `layouts`: count u32, then per path ascending: len u16, path, layout u64.
fn encode_layouts(
    registry: &TypeRegistry,
    entities: &EntityPayloadBuilder,
) -> Result<Vec<u8>, EntityPayloadError> {
    let paths = entities.type_paths();
    let mut out = Vec::new();
    out.extend_from_slice(&(paths.len() as u32).to_le_bytes());
    for path in paths {
        let info = registry
            .get(path)
            .ok_or_else(|| EntityPayloadError::UnregisteredType(path.to_string()))?;
        let Ok(len) = u16::try_from(path.len()) else {
            return Err(EntityPayloadError::TooMany("65,535 bytes in a type path"));
        };
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&component_layout_hash(info).to_le_bytes());
    }
    Ok(out)
}

/// `entities`: count u64, then per entity: guid u64, component count u64, and per component
/// path length u64, path, value length u64, value, all little-endian.
fn encode_entities(entities: &EntityPayloadBuilder) -> Vec<u8> {
    let mut out = Vec::new();
    let all = entities.entities();
    out.extend_from_slice(&(all.len() as u64).to_le_bytes());
    for (guid, components) in all {
        out.extend_from_slice(&guid.to_le_bytes());
        out.extend_from_slice(&(components.len() as u64).to_le_bytes());
        for (path, value) in components {
            out.extend_from_slice(&(path.len() as u64).to_le_bytes());
            out.extend_from_slice(path.as_bytes());
            out.extend_from_slice(&(value.len() as u64).to_le_bytes());
            out.extend_from_slice(value);
        }
    }
    out
}

/// Reads [`encode_entities`] back. The step's own input, so a failure is a bug, reported as
/// a content error rather than a panic.
fn decode_entities(bytes: &[u8]) -> Result<EntityPayloadBuilder, String> {
    struct Reader<'a> {
        bytes: &'a [u8],
        at: usize,
    }
    impl<'a> Reader<'a> {
        fn take(&mut self, n: u64) -> Option<&'a [u8]> {
            let n = usize::try_from(n).ok()?;
            let slice = self.bytes.get(self.at..self.at.checked_add(n)?)?;
            self.at += n;
            Some(slice)
        }
        fn u64(&mut self) -> Option<u64> {
            Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
        }
    }
    let mut read = Reader { bytes, at: 0 };
    let mut builder = EntityPayloadBuilder::new();
    let mut fill = || -> Option<()> {
        for _ in 0..read.u64()? {
            let guid = read.u64()?;
            builder.add_entity(guid);
            for _ in 0..read.u64()? {
                let len = read.u64()?;
                let path = std::str::from_utf8(read.take(len)?).ok()?;
                let len = read.u64()?;
                builder.add_component(guid, path, read.take(len)?);
            }
        }
        (read.at == bytes.len()).then_some(())
    };
    fill().ok_or_else(|| "the step's `entities` input is damaged".to_string())?;
    Ok(builder)
}

/// The cook step of one cell's entity payload.
struct CellEntitiesStep<'a> {
    registry: &'a TypeRegistry,
}

impl CookStep for CellEntitiesStep<'_> {
    fn name(&self) -> &'static str {
        CELL_ENTITIES_STEP_NAME
    }

    fn version(&self) -> u32 {
        CELL_ENTITIES_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        // The layouts are in the key; the registry they came from is what is read here.
        ctx.input("layouts")?;
        let builder = decode_entities(ctx.input("entities")?)?;
        for (guid, components) in builder.entities() {
            for (path, value) in components {
                let info = self
                    .registry
                    .get(path)
                    .ok_or_else(|| format!("component `{path}` is not in the type registry"))?;
                let value = euc_reflect::from_binary(value)
                    .map_err(|err| format!("entity {guid:016x} component `{path}`: {err}"))?;
                check_fits(info, &value, 0).map_err(|why| {
                    format!("entity {guid:016x} component `{path}` does not fit its layout: {why}")
                })?;
            }
        }
        builder
            .finish_with_layouts(self.registry)
            .map_err(|err| err.to_string())
    }
}

/// Deepest nesting checked; below it values are taken as they are.
const MAX_CHECK_DEPTH: usize = 32;

/// Checks that `value` has the shape `info` describes as far as the derive recorded it: a
/// struct's value is a struct holding every field the type requires, and each field whose
/// type is recorded fits that type. Other kinds are left to the component's own decode.
fn check_fits(info: &TypeInfo, value: &Value, depth: usize) -> Result<(), String> {
    if depth >= MAX_CHECK_DEPTH {
        return Ok(());
    }
    match info.kind {
        TypeKind::Struct | TypeKind::TupleStruct => {
            let Value::Struct { fields, .. } = value else {
                return Err(format!(
                    "{} is a struct, not {}",
                    info.path,
                    value.kind_name()
                ));
            };
            for field in info.fields {
                match fields.iter().find(|(name, _)| name == field.name) {
                    Some((_, nested)) => {
                        if let Some(nested_info) = field.field_type() {
                            check_fits(nested_info, nested, depth + 1)?;
                        }
                    }
                    None if field.optional => {}
                    None => {
                        return Err(format!("{} has no field `{}`", info.path, field.name));
                    }
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
