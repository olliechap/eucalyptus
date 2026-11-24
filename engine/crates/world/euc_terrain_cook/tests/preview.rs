//! TERR-27: scatter rule preview. A change to the rules previews exactly what a document with
//! the change cooks in the region, and the document is left alone.

use std::collections::BTreeMap;

use euc_diagnostics::DebugDraw;
use euc_math::WorldPos;
use euc_terrain::{FoliageInstances, ScatterRule, Terrain};
use euc_terrain_cook::forest::forest_document;
use euc_terrain_cook::{
    draw_rule_preview, PreviewChange, RuleChange, TerrainCookError, TerrainDocument,
};
use euc_world::CellId;

/// The 2 × 2 forest, cooked.
fn cooked() -> (TerrainDocument, Terrain, FoliageInstances) {
    let mut doc = forest_document(2);
    let mut terrain = Terrain::new(*doc.grid());
    let mut foliage = FoliageInstances::default();
    doc.recook(&mut terrain, &mut foliage).unwrap();
    (doc, terrain, foliage)
}

/// The document with `change` made to its rules, cooked into its own foliage lists.
fn changed(doc: &TerrainDocument, change: &RuleChange) -> FoliageInstances {
    let mut inputs = doc.foliage().unwrap().clone();
    match change {
        RuleChange::Add(rule) => inputs.rules.push(rule.clone()),
        RuleChange::Replace { index, rule } => inputs.rules[*index] = rule.clone(),
        RuleChange::Remove { index } => {
            inputs.rules.remove(*index);
        }
    }
    let mut other = TerrainDocument::new(
        doc.sources().clone(),
        doc.layers().to_vec(),
        doc.splines().cloned().collect(),
        Some(inputs),
    )
    .unwrap();
    let mut terrain = Terrain::new(*doc.grid());
    let mut foliage = FoliageInstances::default();
    other.recook(&mut terrain, &mut foliage).unwrap();
    foliage
}

/// The rectangle: 100 m square straddling the forest's four cells.
fn rect(doc: &TerrainDocument) -> ([f64; 2], [f64; 2]) {
    let cells: Vec<CellId> = doc.sources().cells().collect();
    let b = cells[0].bounds(doc.grid());
    let (x, z) = (b.max.0.x, b.max.0.z);
    ([x - 50.0, z - 50.0], [x + 50.0, z + 50.0])
}

/// Instances per type of `foliage` inside the rectangle.
fn counts(
    doc: &TerrainDocument,
    foliage: &FoliageInstances,
    min: [f64; 2],
    max: [f64; 2],
) -> BTreeMap<u16, u32> {
    let mut out = BTreeMap::new();
    for cell in doc.sources().cells() {
        let b = cell.bounds(doc.grid());
        let (cx, cz) = ((b.min.0.x + b.max.0.x) * 0.5, (b.min.0.z + b.max.0.z) * 0.5);
        for i in foliage.cell(cell) {
            let (x, z) = (cx + f64::from(i.offset[0]), cz + f64::from(i.offset[2]));
            if x >= min[0] && x <= max[0] && z >= min[1] && z <= max[1] {
                *out.entry(i.type_index).or_default() += 1;
            }
        }
    }
    out
}

fn before_after(by_type: &BTreeMap<u16, (u32, u32)>) -> (BTreeMap<u16, u32>, BTreeMap<u16, u32>) {
    let pick = |f: fn(&(u32, u32)) -> u32| {
        by_type
            .iter()
            .map(|(t, v)| (*t, f(v)))
            .filter(|(_, n)| *n > 0)
            .collect()
    };
    (pick(|v| v.0), pick(|v| v.1))
}

#[test]
fn a_change_previews_what_the_changed_document_cooks() {
    let (doc, terrain, now) = cooked();
    let (min, max) = rect(&doc);
    let rules = doc.foliage().unwrap().rules.clone();
    assert!(rules.len() >= 2, "the forest has rules to change");
    let mut thicker = rules[0].clone();
    thicker.density_per_m2 *= 3.0;
    let changes = [
        RuleChange::Add(ScatterRule::new(rules[1].type_index, 0.01, 0x51DE)),
        RuleChange::Replace {
            index: 0,
            rule: thicker,
        },
        RuleChange::Remove { index: 1 },
    ];
    let history = doc.history().len();
    for change in &changes {
        let preview = doc.preview_rule(&terrain, change, min, max).unwrap();
        assert_eq!(preview.cells.len(), 4, "the rectangle touches four cells");
        let (before, after) = before_after(&preview.by_type);
        assert_eq!(before, counts(&doc, &now, min, max), "{change:?}: now");
        let other = changed(&doc, change);
        assert_eq!(after, counts(&doc, &other, min, max), "{change:?}: after");
        // Kept and removed are what is there now; kept and added what is there after.
        let total = |m: &BTreeMap<u16, u32>| m.values().sum::<u32>() as usize;
        let (kept, added, removed) = (
            preview.count(PreviewChange::Kept),
            preview.count(PreviewChange::Added),
            preview.count(PreviewChange::Removed),
        );
        assert_eq!(kept + removed, total(&before));
        assert_eq!(kept + added, total(&after));
        eprintln!("{change:?}: kept {kept}, added {added}, removed {removed}");
        match change {
            RuleChange::Add(_) => assert!(added > 0),
            RuleChange::Replace { .. } => assert!(added > 0),
            RuleChange::Remove { .. } => assert!(removed > 0),
        }
        let mut draw = DebugDraw::new();
        let lines = draw_rule_preview(&preview, WorldPos::ORIGIN, &mut draw);
        assert_eq!(lines, kept + 2 * (added + removed));
    }
    // The document is as it was.
    assert_eq!(doc.history().len(), history);
    assert!(doc.stale_tiles().is_empty() && doc.stale_foliage().is_empty());
    assert_eq!(doc.foliage().unwrap().rules, rules);
}

#[test]
fn replacing_a_rule_with_itself_keeps_everything() {
    let (doc, terrain, _) = cooked();
    let (min, max) = rect(&doc);
    let rule = doc.foliage().unwrap().rules[0].clone();
    let preview = doc
        .preview_rule(&terrain, &RuleChange::Replace { index: 0, rule }, min, max)
        .unwrap();
    assert!(preview.count(PreviewChange::Kept) > 0);
    assert_eq!(preview.count(PreviewChange::Added), 0);
    assert_eq!(preview.count(PreviewChange::Removed), 0);
}

#[test]
fn bad_previews_are_refused() {
    let (doc, terrain, _) = cooked();
    let (min, max) = rect(&doc);
    let bad = |r: Result<_, TerrainCookError>| matches!(r, Err(TerrainCookError::BadEdit(_)));
    assert!(bad(doc.preview_rule(
        &terrain,
        &RuleChange::Remove { index: 99 },
        min,
        max
    )));
    assert!(bad(doc.preview_rule(
        &terrain,
        &RuleChange::Remove { index: 0 },
        max,
        min
    )));
    assert!(bad(doc.preview_rule(
        &terrain,
        &RuleChange::Remove { index: 0 },
        [f64::NAN, 0.0],
        max
    )));
    // A rule that does not validate.
    let mut broken = doc.foliage().unwrap().rules[0].clone();
    broken.density_per_m2 = -1.0;
    assert!(doc
        .preview_rule(&terrain, &RuleChange::Add(broken), min, max)
        .is_err());
    // More than 16 cells: a 5 × 5 forest's whole extent.
    let mut big = forest_document(5);
    let mut terrain = Terrain::new(*big.grid());
    big.recook(&mut terrain, &mut FoliageInstances::default())
        .unwrap();
    let cells: Vec<CellId> = big.sources().cells().collect();
    let (a, b) = (
        cells[0].bounds(big.grid()).min.0,
        cells[cells.len() - 1].bounds(big.grid()).max.0,
    );
    assert!(bad(big.preview_rule(
        &terrain,
        &RuleChange::Remove { index: 0 },
        [a.x + 1.0, a.z + 1.0],
        [b.x - 1.0, b.z - 1.0]
    )));
    // Without foliage there is nothing to preview.
    let bare = TerrainDocument::new(
        doc.sources().clone(),
        doc.layers().to_vec(),
        Vec::new(),
        None,
    )
    .unwrap();
    assert!(bad(bare.preview_rule(
        &terrain,
        &RuleChange::Remove { index: 0 },
        min,
        max
    )));
}
