//! Crowd appearance from the agent seed (CHAR-26): a variant table per crowd archetype, and the
//! row a pedestrian's `appearance_seed` picks from it. The pick depends on the seed and the
//! table's row count only, so a pedestrian wears the same row as a crowd body, an impostor and a
//! character after promotion.
//!
//! A table is an asset: a game keeps it as RON among its own content and parses it with
//! [`CrowdVariantTable::from_ron`]. Format v1:
//!
//! ```ron
//! (
//!     version: 1,
//!     outfits: ["outfit_0", "outfit_1"],
//!     variants: [
//!         (outfit: 0, tint: (1.0, 1.0, 1.0)),
//!         (outfit: 1, tint: (0.8, 0.6, 0.5)),
//!     ],
//! )
//! ```
//!
//! The order of rows is part of a table's identity: reordering or removing rows changes most
//! pedestrians' clothes, while appending a row moves only about one in `rows + 1`, all to the
//! new row.

use serde::{Deserialize, Serialize};

use crate::CharacterError;

/// Mixed into the seed so appearance does not follow other uses of it ("appearan").
pub const APPEARANCE_SALT: u64 = 0x6170_7065_6172_616e;

/// The version of the variant table format [`CrowdVariantTable::from_ron`] reads.
pub const VARIANT_TABLE_VERSION: u32 = 1;

/// Most rows a variant table has (the spec's limit), and most outfits.
pub const MAX_VARIANTS: usize = 256;

/// The row of a table of `variants` rows that `seed` wears: Lamping and Veach's jump consistent
/// hash of the seed mixed with [`APPEARANCE_SALT`]. `None` for an empty table. The same on every
/// platform: integer steps and IEEE double products and quotients only.
pub fn appearance_variant(seed: u64, variants: u16) -> Option<u16> {
    if variants == 0 {
        return None;
    }
    let mut key = euc_math::mix64(seed ^ APPEARANCE_SALT);
    let (mut b, mut j) = (-1i64, 0i64);
    while j < i64::from(variants) {
        b = j;
        key = key.wrapping_mul(2_862_933_555_777_941_757).wrapping_add(1);
        j = ((b + 1) as f64 * ((1u64 << 31) as f64 / ((key >> 33) + 1) as f64)) as i64;
    }
    Some(b as u16)
}

/// One row of a variant table: an outfit and a tint.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrowdVariant {
    /// An index into [`CrowdVariantTable::outfits`].
    pub outfit: u16,
    /// Linear RGB multiplying the outfit's base colour, each component in 0..=1.
    pub tint: (f32, f32, f32),
}

/// A crowd archetype's variant table (CHAR-26): the outfits a game binds to materials, in order,
/// and up to 256 rows of an outfit and a tint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrowdVariantTable {
    pub version: u32,
    /// Binding keys: the game passes one `MaterialId` per name, in order, to
    /// `Crowds::add_variants`.
    pub outfits: Vec<String>,
    pub variants: Vec<CrowdVariant>,
}

impl CrowdVariantTable {
    /// Parses and validates a table.
    pub fn from_ron(text: &str) -> Result<Self, CharacterError> {
        let table: Self = ron::from_str(text)
            .map_err(|e| CharacterError::Variants(format!("variant table: {e}")))?;
        table.validate()?;
        Ok(table)
    }

    /// The table's one canonical text: `from_ron(to_ron(t)) == t`.
    pub fn to_ron(&self) -> Result<String, CharacterError> {
        let config = ron::ser::PrettyConfig::new()
            .depth_limit(4)
            .indentor("    ".to_string())
            .new_line("\n".to_string());
        ron::ser::to_string_pretty(self, config)
            .map_err(|e| CharacterError::Variants(format!("variant table: {e}")))
    }

    /// Checks the version, the outfit names and every row.
    pub fn validate(&self) -> Result<(), CharacterError> {
        let bad = |what: String| Err(CharacterError::Variants(what));
        if self.version != VARIANT_TABLE_VERSION {
            return bad(format!(
                "version {} (this engine reads {VARIANT_TABLE_VERSION})",
                self.version
            ));
        }
        if self.outfits.is_empty() || self.outfits.len() > MAX_VARIANTS {
            return bad(format!(
                "{} outfits (1 to {MAX_VARIANTS})",
                self.outfits.len()
            ));
        }
        for (k, name) in self.outfits.iter().enumerate() {
            if name.is_empty() {
                return bad(format!("outfit {k} has no name"));
            }
            if self.outfits[..k].contains(name) {
                return bad(format!("outfit {k} repeats the name {name:?}"));
            }
        }
        if self.variants.is_empty() || self.variants.len() > MAX_VARIANTS {
            return bad(format!(
                "{} variants (1 to {MAX_VARIANTS})",
                self.variants.len()
            ));
        }
        for (k, row) in self.variants.iter().enumerate() {
            if usize::from(row.outfit) >= self.outfits.len() {
                return bad(format!(
                    "variant {k} names outfit {} of {}",
                    row.outfit,
                    self.outfits.len()
                ));
            }
            let (r, g, b) = row.tint;
            if ![r, g, b]
                .iter()
                .all(|c| c.is_finite() && (0.0..=1.0).contains(c))
            {
                return bad(format!("variant {k}'s tint {:?} is not in 0..=1", row.tint));
            }
        }
        Ok(())
    }

    /// The row `seed` wears.
    pub fn pick(&self, seed: u64) -> Option<u16> {
        appearance_variant(seed, u16::try_from(self.variants.len()).ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeds(n: usize) -> Vec<u64> {
        let mut state = 0u64;
        (0..n).map(|_| euc_math::splitmix64(&mut state)).collect()
    }

    fn table(rows: usize) -> CrowdVariantTable {
        CrowdVariantTable {
            version: 1,
            outfits: (0..4).map(|k| format!("outfit_{k}")).collect(),
            variants: (0..rows)
                .map(|k| CrowdVariant {
                    outfit: (k % 4) as u16,
                    tint: (
                        0.1 + 0.9 * (k % 7) as f32 / 6.0,
                        0.25 + 0.5 * (k % 3) as f32 / 2.0,
                        0.1 + 0.9 * (k % 5) as f32 / 4.0,
                    ),
                })
                .collect(),
        }
    }

    #[test]
    fn seed_picks_are_stable_spread_and_grow_gently() {
        let seeds = seeds(10_000);
        for rows in [1u16, 7, 64, 256] {
            for &s in &seeds {
                let v = appearance_variant(s, rows).unwrap();
                assert!(v < rows);
                assert_eq!(appearance_variant(s, rows), Some(v));
            }
        }
        assert_eq!(appearance_variant(7, 0), None);
        let mut counts = [0u32; 64];
        for &s in &seeds {
            counts[usize::from(appearance_variant(s, 64).unwrap())] += 1;
        }
        assert!(counts.iter().all(|c| (100..=215).contains(c)), "{counts:?}");
        for (from, lo, hi) in [(64u16, 100, 215), (255, 15, 65)] {
            let mut moved = 0;
            for &s in &seeds {
                let (a, b) = (
                    appearance_variant(s, from).unwrap(),
                    appearance_variant(s, from + 1).unwrap(),
                );
                if a != b {
                    assert_eq!(b, from, "a moved seed goes to the new row");
                    moved += 1;
                }
            }
            assert!(
                (lo..=hi).contains(&moved),
                "{from} to {}: {moved}",
                from + 1
            );
        }
        // Pinned: changing these is a format change, which needs a person.
        let picks: Vec<u16> = (0..8)
            .map(|k| appearance_variant(k, 64).unwrap())
            .chain([appearance_variant(u64::MAX, 256).unwrap()])
            .collect();
        println!("pinned picks: {picks:?}");
        assert_eq!(picks, PINNED);
    }

    /// `appearance_variant(k, 64)` for k in 0..8, then `appearance_variant(u64::MAX, 256)`.
    const PINNED: [u16; 9] = [44, 31, 28, 41, 14, 21, 63, 27, 244];

    #[test]
    fn variant_tables_round_trip_and_refuse_bad_tables() {
        let t = table(64);
        let text = t.to_ron().unwrap();
        let back = CrowdVariantTable::from_ron(&text).unwrap();
        assert_eq!(back, t);
        assert_eq!(back.to_ron().unwrap(), text);
        let refused = |t: &CrowdVariantTable| {
            assert!(
                matches!(t.validate(), Err(CharacterError::Variants(_))),
                "{t:?}"
            );
            let text = ron::ser::to_string(t).unwrap();
            assert!(matches!(
                CrowdVariantTable::from_ron(&text),
                Err(CharacterError::Variants(_))
            ));
        };
        let mut v = t.clone();
        v.version = 2;
        refused(&v);
        for rows in [0, 257] {
            refused(&CrowdVariantTable {
                variants: (0..rows)
                    .map(|_| CrowdVariant {
                        outfit: 0,
                        tint: (1.0, 1.0, 1.0),
                    })
                    .collect(),
                ..t.clone()
            });
        }
        for outfits in [0, 257] {
            refused(&CrowdVariantTable {
                outfits: (0..outfits).map(|k| format!("outfit_{k}")).collect(),
                variants: vec![CrowdVariant {
                    outfit: 0,
                    tint: (1.0, 1.0, 1.0),
                }],
                ..t.clone()
            });
        }
        let mut v = t.clone();
        v.outfits[1] = String::new();
        refused(&v);
        let mut v = t.clone();
        v.outfits[1] = v.outfits[0].clone();
        refused(&v);
        let mut v = t.clone();
        v.variants[3].outfit = 4;
        refused(&v);
        for bad in [f32::NAN, -0.1, 1.1] {
            let mut v = t.clone();
            v.variants[5].tint.1 = bad;
            refused(&v);
        }
        let unknown = text.replacen("version: 1,", "version: 1,\n    hair: 3,", 1);
        assert_ne!(unknown, text);
        assert!(matches!(
            CrowdVariantTable::from_ron(&unknown),
            Err(CharacterError::Variants(_))
        ));
        // Seeded single-byte changes are refused or parse to a table that validates.
        let mut state = 26u64;
        let bytes = text.as_bytes();
        for _ in 0..2_000 {
            let r = euc_math::splitmix64(&mut state);
            let mut changed = bytes.to_vec();
            changed[(r % bytes.len() as u64) as usize] = (r >> 32) as u8;
            if let Ok(s) = std::str::from_utf8(&changed)
                && let Ok(table) = CrowdVariantTable::from_ron(s)
            {
                table.validate().unwrap();
            }
        }
    }
}
