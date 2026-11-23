//! Entity and level payloads parsed once per activation (WPART-24). A cell or a data layer
//! of N entities spawns over about N / budget ticks; its payloads are checked once, when it
//! is staged, and their layouts kept until it is done, so no tick parses them again.
//!
//! A cell's layouts are kept in the cell's arena (WPART-22), which goes with the cell in one
//! call; a data layer switched on later keeps its own on the heap, since the arena cannot give
//! back what a layer switched off again would leave in it.

use std::collections::BTreeMap;
use std::ops::Range;

use euc_ecs::World;
use euc_memory::{ArenaSlice, CellArena};

use crate::entities::{
    component_layout_hash, parse_entities, EntityLayout, EntityPayload, ENTITIES_KIND,
    LAYOUT_UNRECORDED,
};
use crate::instance::{instance_layout::LEVEL_HEADER_LEN, LevelPayload, LEVEL_KIND};
use crate::{payload_kind_hash, CellId, LoadedPayload, WorldError};

/// Plain data kept for a cell or a layer: in the cell's arena, or on the heap.
#[derive(Clone, Debug)]
pub(super) enum Staged<T> {
    Arena(ArenaSlice<T>),
    Heap(Vec<T>),
}

impl<T: Copy> Staged<T> {
    /// Keeps `values` in `arena` when there is one, else on the heap. A refused store is a
    /// budget error for `cell`: the cell fails and is tried again later.
    pub(super) fn keep(
        cell: CellId,
        values: Vec<T>,
        arena: Option<&CellArena>,
    ) -> Result<Self, WorldError> {
        match arena {
            None => Ok(Staged::Heap(values)),
            Some(arena) => arena
                .store_slice(&values)
                .map(Staged::Arena)
                .map_err(|err| {
                    WorldError::Budget(format!(
                        "cell {cell}'s arena refused its staged data: {err}"
                    ))
                }),
        }
    }

    /// The values. An arena slice read without its own arena gives none, which no caller
    /// does: the cell's arena lives as long as everything staged for the cell.
    pub(super) fn get<'a>(&'a self, arena: Option<&'a CellArena>) -> &'a [T] {
        match self {
            Staged::Heap(values) => values,
            Staged::Arena(slice) => arena.and_then(|arena| arena.slice(*slice)).unwrap_or(&[]),
        }
    }
}

/// Where the entities of one payload are among its bytes, and their layout: the whole of an
/// entity payload, or the entity section of a cooked level.
#[derive(Clone, Debug)]
pub(super) struct ParsedEntities {
    range: Range<usize>,
    types: Staged<(u32, u16)>,
    entities: Staged<u32>,
}

impl ParsedEntities {
    fn keep(
        cell: CellId,
        range: Range<usize>,
        layout: EntityLayout,
        arena: Option<&CellArena>,
    ) -> Result<Self, WorldError> {
        Ok(Self {
            range,
            types: Staged::keep(cell, layout.types, arena)?,
            entities: Staged::keep(cell, layout.entities, arena)?,
        })
    }

    /// The entities again over `bytes`, the payload this was parsed from, with `arena`, the
    /// cell's arena they were kept in.
    pub(super) fn payload<'a>(
        &'a self,
        bytes: &'a [u8],
        arena: Option<&'a CellArena>,
    ) -> EntityPayload<'a> {
        EntityPayload::with_layout(
            bytes.get(self.range.clone()).unwrap_or_default(),
            self.types.get(arena),
            self.entities.get(arena),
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
/// it records a layout for has that layout in `world` (WPART-26). Keeps the layouts in
/// `arena`, the cell's, when given one. Adds the number parsed to `parses`.
pub(super) fn parse_payloads(
    cell: CellId,
    payloads: &[LoadedPayload],
    parses: &mut u64,
    world: &World,
    layouts: &mut LayoutCache,
    arena: Option<&CellArena>,
) -> Result<Parsed, WorldError> {
    let entities_hash = payload_kind_hash(ENTITIES_KIND);
    let level_hash = payload_kind_hash(LEVEL_KIND);
    let mut parsed = Parsed::new();
    for (at, payload) in payloads.iter().enumerate() {
        if payload.record.kind == entities_hash {
            *parses += 1;
            let entities = parse_entities(cell, &payload.bytes)?;
            check_layouts(cell, ENTITIES_KIND, &entities, world, layouts)?;
            let range = 0..payload.bytes.len();
            parsed.insert(
                at,
                ParsedEntities::keep(cell, range, entities.into_layout(), arena)?,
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
            let range = LEVEL_HEADER_LEN..LEVEL_HEADER_LEN + entities.byte_len();
            parsed.insert(
                at,
                ParsedEntities::keep(cell, range, entities.into_layout(), arena)?,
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
