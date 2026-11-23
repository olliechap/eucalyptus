//! Entity and level payloads parsed once per activation (WPART-24). A cell or a data layer
//! of N entities spawns over about N / budget ticks; its payloads are checked once, when it
//! is staged, and their layouts kept until it is done, so no tick parses them again.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::entities::{parse_entities, EntityLayout, EntityPayload, ENTITIES_KIND};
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

/// Checks every entity and level payload among `payloads`, before anything is spawned, so a
/// damaged one fails the cell with nothing to undo. Adds the number parsed to `parses`.
pub(super) fn parse_payloads(
    cell: CellId,
    payloads: &[LoadedPayload],
    parses: &mut u64,
) -> Result<Parsed, WorldError> {
    let entities_hash = payload_kind_hash(ENTITIES_KIND);
    let level_hash = payload_kind_hash(LEVEL_KIND);
    let mut parsed = Parsed::new();
    for (at, payload) in payloads.iter().enumerate() {
        if payload.record.kind == entities_hash {
            *parses += 1;
            let entities = parse_entities(cell, &payload.bytes)?;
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
