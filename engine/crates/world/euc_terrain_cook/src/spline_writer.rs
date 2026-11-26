//! Writes splines into a world from outside the editor: roads, rivers, paths and rail a
//! generator such as a procgen bake made (PROC-20). The spline half of the module spec's
//! `TerrainSourceWriter`, beside [`TerrainSourceWriter`](crate::TerrainSourceWriter).
//!
//! A writer takes [`SplineRoad`]s under keys its caller chooses and knows nothing of where
//! they came from. It owns what it wrote and nothing else, by the same rule as the tile
//! writer: the [`SourceWriteRecord`] names every spline it wrote (key, world id, hash), and a
//! spline is replaced or removed only when it still has that hash. A spline a person edited or
//! deleted since is left as the person left it and reported ([`KeptSpline`]); a spline the
//! record does not name is never touched.
//!
//! The writer assigns world ids. A key keeps its id for as long as the record names it, so a
//! road's lane records (which carry the id) keep it across re-bakes; a new key takes the
//! lowest id above every id in the world and in the record.
//!
//! The result is a function of the inputs alone: keys and ids are visited in ascending order
//! and nothing is hashed into a container.

use std::collections::{BTreeMap, BTreeSet};

use euc_terrain::SplineRoad;

use crate::edit::TerrainEdit;
use crate::source_writer::{bad, good_source, hex};
use crate::{encode_edits, SourceWriteRecord, TerrainCookError};

/// The longest key.
const MAX_KEY: usize = 256;

/// A key the record can hold: 1 to 256 printable ASCII characters, no quote or backslash.
pub(crate) fn good_key(key: &str) -> bool {
    good_source(key) && key.len() <= MAX_KEY
}

/// The spline's BLAKE3, 64 hex digits, over the bytes of its `PlaceSpline` edit in an edit
/// log (TERR-12): every field, id included, in a fixed little-endian layout.
pub fn spline_hash(spline: &SplineRoad) -> String {
    let edit = TerrainEdit::PlaceSpline(spline.clone());
    hex(&blake3::hash(&encode_edits([&edit])))
}

/// A spline a writer owns: the key its caller gave it, the world id the writer gave it, and
/// its hash after the write.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WrittenSpline {
    pub key: String,
    pub id: u32,
    pub hash: String,
}

/// Why a writer left one of its splines as it was.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeptSplineBecause {
    /// It has changed since the writer wrote it: someone edited it.
    Edited,
    /// It is gone from the world: someone deleted it, and it stays deleted.
    Deleted,
}

/// One of the writer's splines a write left alone.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct KeptSpline {
    pub key: String,
    pub id: u32,
    pub because: KeptSplineBecause,
}

/// What a spline write did. The id lists are ascending; `kept` is ascending by key.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SplineWriteReport {
    /// New splines, under new ids.
    pub added: Vec<u32>,
    /// The writer's splines now holding the new ones.
    pub replaced: Vec<u32>,
    /// The writer's splines that already held these.
    pub unchanged: Vec<u32>,
    /// The writer's splines the generator no longer makes, taken out.
    pub removed: Vec<u32>,
    pub kept: Vec<KeptSpline>,
}

/// The world's splines after a write.
#[derive(Clone, Debug)]
pub struct SplineWrite {
    /// Every spline, hand and written, ascending by id.
    pub splines: Vec<SplineRoad>,
    /// The record to keep for the next write: the previous one with its splines replaced.
    pub record: SourceWriteRecord,
    pub report: SplineWriteReport,
}

/// Writes splines into a world under ids it assigns.
#[derive(Clone, Debug)]
pub struct TerrainSplineWriter {
    source: String,
    splines: BTreeMap<String, SplineRoad>,
}

impl TerrainSplineWriter {
    /// A writer named `source`, the name its record carries (as the tile writer's: at most 256
    /// printable ASCII characters, no quote or backslash).
    pub fn new(source: &str) -> Result<Self, TerrainCookError> {
        if !good_source(source) {
            return Err(bad(
                "spline writer",
                "the source name is empty, too long or not printable ASCII",
            ));
        }
        Ok(Self {
            source: source.to_string(),
            splines: BTreeMap::new(),
        })
    }

    /// Adds a spline under `key`. Its own id is ignored: the writer assigns one. Refuses a
    /// key that is empty, longer than 256 bytes, not printable ASCII or given before, and a
    /// spline [`SplineRoad::validate`] refuses.
    pub fn spline(mut self, key: &str, mut spline: SplineRoad) -> Result<Self, TerrainCookError> {
        if !good_key(key) {
            return Err(bad(
                "spline writer",
                "a key is empty, too long or not printable ASCII",
            ));
        }
        if self.splines.contains_key(key) {
            return Err(bad("spline writer", "a key is given twice"));
        }
        spline.id = 0;
        spline.validate().map_err(TerrainCookError::Spline)?;
        self.splines.insert(key.to_string(), spline);
        Ok(self)
    }

    /// How many splines the writer holds.
    pub fn len(&self) -> usize {
        self.splines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.splines.is_empty()
    }

    /// Writes into a world whose splines are `splines`. `previous` is this writer's record
    /// from its last write, or `None` the first time (then it owns nothing and only adds).
    /// Refuses splines with a repeated id, a record of another writer, and a world with no id
    /// left to give.
    pub fn write(
        &self,
        splines: &[SplineRoad],
        previous: Option<&SourceWriteRecord>,
    ) -> Result<SplineWrite, TerrainCookError> {
        let mut world: BTreeMap<u32, SplineRoad> = BTreeMap::new();
        for spline in splines {
            if world.insert(spline.id, spline.clone()).is_some() {
                return Err(bad("splines", "two splines have the same id"));
            }
        }
        let mut record = match previous {
            Some(record) => {
                if record.source != self.source {
                    return Err(bad("record", "the record is another writer's"));
                }
                record.clone()
            }
            None => SourceWriteRecord::empty(&self.source),
        };
        let owned: BTreeMap<String, WrittenSpline> = std::mem::take(&mut record.splines)
            .into_iter()
            .map(|s| (s.key.clone(), s))
            .collect();

        // New ids start above every id in use, the record's included, so a deleted spline's
        // id is never given to another.
        let in_use = world
            .keys()
            .chain(owned.values().map(|s| &s.id))
            .copied()
            .max();
        let mut next: Option<u32> = match in_use {
            Some(max) => max.checked_add(1),
            None => Some(0),
        };

        let keys: BTreeSet<&String> = owned.keys().chain(self.splines.keys()).collect();
        let mut report = SplineWriteReport::default();
        let mut written: Vec<WrittenSpline> = Vec::with_capacity(keys.len());
        for key in keys {
            let new = self.splines.get(key);
            let Some(mine) = owned.get(key) else {
                let new = new.expect("a key is the record's or the writer's");
                let Some(id) = next else {
                    return Err(bad("splines", "no spline id is left to give"));
                };
                next = id.checked_add(1);
                let mut spline = new.clone();
                spline.id = id;
                written.push(WrittenSpline {
                    key: key.clone(),
                    id,
                    hash: spline_hash(&spline),
                });
                world.insert(id, spline);
                report.added.push(id);
                continue;
            };
            let kept = |because| KeptSpline {
                key: key.clone(),
                id: mine.id,
                because,
            };
            match world.get(&mine.id) {
                None => {
                    // Deleted: it stays deleted while the generator still makes it.
                    if new.is_some() {
                        report.kept.push(kept(KeptSplineBecause::Deleted));
                        written.push(mine.clone());
                    }
                }
                Some(current) if spline_hash(current) != mine.hash => {
                    report.kept.push(kept(KeptSplineBecause::Edited));
                    written.push(mine.clone());
                }
                Some(current) => match new {
                    None => {
                        world.remove(&mine.id);
                        report.removed.push(mine.id);
                    }
                    Some(new) => {
                        let mut spline = new.clone();
                        spline.id = mine.id;
                        if &spline == current {
                            report.unchanged.push(mine.id);
                            written.push(mine.clone());
                        } else {
                            written.push(WrittenSpline {
                                key: key.clone(),
                                id: mine.id,
                                hash: spline_hash(&spline),
                            });
                            world.insert(mine.id, spline);
                            report.replaced.push(mine.id);
                        }
                    }
                },
            }
        }
        for ids in [
            &mut report.added,
            &mut report.replaced,
            &mut report.unchanged,
            &mut report.removed,
        ] {
            ids.sort_unstable();
        }
        record.splines = written;
        Ok(SplineWrite {
            splines: world.into_values().collect(),
            record,
            report,
        })
    }
}
