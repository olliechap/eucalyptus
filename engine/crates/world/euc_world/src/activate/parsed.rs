//! Entity and level payloads parsed once per activation (WPART-24). A cell or a data layer
//! of N entities spawns over about N / budget ticks; its payloads are checked once, when it
//! is staged, and their layouts kept until it is done, so no tick parses them again.

use std::collections::BTreeMap;
use std::ops::Range;

use euc_ecs::World;

use crate::entities::{
    component_layout_hash, parse_entities, EntityLayout, EntityPayload, ENTITIES_KIND,
    LAYOUT_UNRECORDED,
};
use crate::instance::{instance_layout::LEVEL_HEADER_LEN, LevelPayload, LEVEL_KIND};
use crate::{payload_kind_hash, CellId, LoadedPayload, WorldError};

/// Where the entities of one payload are among its bytes, and their layout: the whole of an
/// entity payload, or the entity section of a cooked level.
#[derive(Clone, Debug, Default)]
pub(super) struct ParsedEntities {
    range: Range<usize>,
    layout: EntityLayout,
}

impl ParsedEntities {
    /// The entities again over `bytes`, the payload this was parsed from.
    pub(super) fn payload<'a>(&'a self, bytes: &'a [u8]) -> EntityPayload<'a> {
        EntityPayload::with_layout(
            bytes.get(self.range.clone()).unwrap_or_default(),
            &self.layout,
        )
    }
}

/// The parsed entity and level payloads of a cell or layer, by position among its payloads.
pub(super) type Parsed = BTreeMap<usize, ParsedEntities>;

/// The layout hashes of the components this build has, by registered path, worked out once
/// each (WPART-26).
pub(super) type LayoutCache = BTreeMap<&'static str, u64>;

/// Checks every entity and level payload among `payloads`, before anything is spawned, so a
/// damaged one fails the cell with nothing to undo: its structure, and that every component
/// it records a layout for has that layout in `world` (WPART-26). Adds the number parsed to
/// `parses`.
pub(super) fn parse_payloads(
    cell: CellId,
    payloads: &[LoadedPayload],
    parses: &mut u64,
    world: &World,
    layouts: &mut LayoutCache,
) -> Result<Parsed, WorldError> {
    let entities_hash = payload_kind_hash(ENTITIES_KIND);
    let level_hash = payload_kind_hash(LEVEL_KIND);
    let mut parsed = Parsed::new();
    for (at, payload) in payloads.iter().enumerate() {
        if payload.record.kind == entities_hash {
            *parses += 1;
            let entities = parse_entities(cell, &payload.bytes)?;
            check_layouts(cell, ENTITIES_KIND, &entities, world, layouts)?;
            parsed.insert(
                at,
                ParsedEntities {
                    range: 0..payload.bytes.len(),
                    layout: entities.into_layout(),
                },
            );
        } else if payload.record.kind == level_hash {
            *parses += 1;
            let level = LevelPayload::parse(&payload.bytes).map_err(|reason| {
                WorldError::PayloadDecode {
                    cell,
                    kind: LEVEL_KIND,
                    reason,
                }
            })?;
            let entities = level.into_entities();
            check_layouts(cell, LEVEL_KIND, &entities, world, layouts)?;
            parsed.insert(
                at,
                ParsedEntities {
                    range: LEVEL_HEADER_LEN..LEVEL_HEADER_LEN + entities.byte_len(),
                    layout: entities.into_layout(),
                },
            );
        }
    }
    Ok(parsed)
}

/// Refuses `entities` when a component it records a layout for has another layout in this
/// build. A path the world does not know is left to the spawn, which fails on it as before.
fn check_layouts(
    cell: CellId,
    kind: &'static str,
    entities: &EntityPayload<'_>,
    world: &World,
    layouts: &mut LayoutCache,
) -> Result<(), WorldError> {
    for (path, cooked) in entities.type_layouts() {
        if cooked == LAYOUT_UNRECORDED {
            continue;
        }
        let Ok(info) = world.reflected_info(path) else {
            continue;
        };
        let current = *layouts
            .entry(info.path)
            .or_insert_with(|| component_layout_hash(info));
        if cooked != current {
            return Err(WorldError::PayloadDecode {
                cell,
                kind,
                reason: format!(
                    "component `{path}` was cooked for another layout of it ({cooked:016x}; this \
                     build has {current:016x}): cook the world again"
                ),
            });
        }
    }
    Ok(())
}
