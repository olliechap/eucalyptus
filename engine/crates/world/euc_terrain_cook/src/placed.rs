//! What is placed on a world's terrain, its splines, foliage placements and erased zones, as an
//! edit log on its own (TERR-43): a document writes it from the state it is in, since its history
//! forgets its oldest edits, and the cook commands read it back.

use std::collections::BTreeMap;

use euc_terrain::{FoliagePlacement, SplineRoad};

use crate::{
    ScatterExclusion, TerrainCookError, TerrainDocument, TerrainEdit, MAX_EDIT_PLACEMENTS,
};

/// The splines, placements and erased zones an edit log leaves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainPlaced {
    /// Ascending by id.
    pub splines: Vec<SplineRoad>,
    pub placements: Vec<FoliagePlacement>,
    pub exclusions: Vec<ScatterExclusion>,
}

impl TerrainPlaced {
    /// Plays `edits` in order, as a document does. Refuses a stroke and an erosion: they change the
    /// source tiles, and saved tiles hold them already.
    pub fn replay(edits: Vec<TerrainEdit>) -> Result<TerrainPlaced, TerrainCookError> {
        let mut splines = BTreeMap::new();
        let mut placed = TerrainPlaced::default();
        for edit in edits {
            match edit {
                TerrainEdit::Stroke(_) | TerrainEdit::Erode(_) => {
                    return Err(TerrainCookError::BadEdit(
                        "a log of what is placed holds no strokes and no erosion: the saved tiles \
                         have them",
                    ))
                }
                TerrainEdit::PlaceSpline(spline) => {
                    splines.insert(spline.id, spline);
                }
                TerrainEdit::RemoveSpline { id } => {
                    splines
                        .remove(&id)
                        .ok_or(TerrainCookError::BadEdit("no spline has that id"))?;
                }
                TerrainEdit::PlaceFoliage(list) => placed.placements.extend(list),
                TerrainEdit::EraseFoliage(zone) => {
                    placed
                        .placements
                        .retain(|p| !zone.contains(p.position.0.x, p.position.0.z));
                    placed.exclusions.push(zone);
                }
            }
        }
        placed.splines = splines.into_values().collect();
        Ok(placed)
    }
}

impl TerrainDocument {
    /// The edits that place what the document holds now on the same tiles, whatever its history
    /// still remembers: what [`TerrainPlaced::replay`] reads. [`crate::encode_edits`] writes them.
    pub fn placed_edits(&self) -> Vec<TerrainEdit> {
        let mut edits: Vec<TerrainEdit> = self
            .splines()
            .cloned()
            .map(TerrainEdit::PlaceSpline)
            .collect();
        if let Some(foliage) = self.foliage() {
            // First: an erase takes away the placements before it.
            edits.extend(
                foliage
                    .exclusions
                    .iter()
                    .map(|zone| TerrainEdit::EraseFoliage(*zone)),
            );
            edits.extend(
                foliage
                    .placements
                    .chunks(MAX_EDIT_PLACEMENTS)
                    .map(|some| TerrainEdit::PlaceFoliage(some.to_vec())),
            );
        }
        edits
    }
}
