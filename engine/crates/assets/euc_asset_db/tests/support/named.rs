//! The seeded record corpus of the search tests and `bench_search_text` (ADB-11): sources with
//! made-up names built from known parts, so a query's right answers are known without a person
//! naming them. Every word is made of random syllables; none is a game's content.

use std::collections::BTreeSet;

use euc_asset_db::{metrics, types, AssetDb, AssetId, ImporterMeta, NewAsset};
use euc_reflect::settings::SettingValue;

/// A small xorshift, seeded, never zero.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self((seed ^ 0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }
}

/// The parts one asset was made from: its label for every query.
#[derive(Clone, Debug)]
pub struct Made {
    pub id: AssetId,
    pub adjective: String,
    pub noun: String,
    pub part: String,
    /// An upper-case run before the noun: `QTRMevolu`.
    pub acronym: Option<String>,
    pub lod: Option<usize>,
    /// A size in the name: `2048px`, `4k` or `1024x1024`.
    pub size: Option<&'static str>,
    /// Extracted width and height, set as the cook sets them.
    pub pixels: Option<(u32, u32)>,
    pub ext: &'static str,
    pub tag: String,
}

/// A corpus: the database and what each source was made from.
pub struct Named {
    pub db: AssetDb,
    pub made: Vec<Made>,
}

/// `n` different words of `syllables` syllables, none of them in `taken`.
fn words(rng: &mut Rng, n: usize, syllables: usize, taken: &mut BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        let mut word = String::new();
        for _ in 0..syllables {
            word.push(*rng.pick(&['b', 'd', 'f', 'g', 'l', 'm', 'n', 'p', 'r', 's', 't', 'v']));
            word.push(*rng.pick(&['a', 'e', 'i', 'o', 'u']));
        }
        if taken.insert(word.clone()) {
            out.push(word);
        }
    }
    out
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// `count` sources from `seed`, a quarter in each naming style: `AdjNounPart`,
/// `adj_noun_part`, `QTRNoun_part` and `nounPart`, two in five with a level of detail, one in
/// five with a size in the name, and textures of the rest with extracted pixels.
pub fn named(count: usize, seed: u64) -> Named {
    let mut rng = Rng::new(seed);
    let mut taken = BTreeSet::new();
    let adjectives = words(&mut rng, 64, 3, &mut taken);
    let nouns = words(&mut rng, 512, 4, &mut taken);
    let parts = words(&mut rng, 48, 3, &mut taken);
    let tags = words(&mut rng, 40, 3, &mut taken);
    let acronyms = ["QTR", "XPB", "ZDF", "KRW", "JHN", "WQX"];
    let mut db = AssetDb::new();
    let mut made = Vec::with_capacity(count);
    let mut start = 0;
    while start < count {
        let end = (start + 50_000).min(count);
        let mut txn = db.write();
        for i in start..end {
            let adjective = rng.pick(&adjectives).clone();
            let noun = rng.pick(&nouns).clone();
            let part = rng.pick(&parts).clone();
            let tag = rng.pick(&tags).clone();
            let style = i % 4;
            let acronym = (style == 2).then(|| rng.pick(&acronyms).to_string());
            let mut name = match style {
                0 => format!(
                    "{}{}{}",
                    capital(&adjective),
                    capital(&noun),
                    capital(&part)
                ),
                1 => format!("{adjective}_{noun}_{part}"),
                2 => format!(
                    "{}{}_{part}",
                    acronym.as_deref().unwrap_or_default(),
                    capital(&noun)
                ),
                _ => format!("{noun}{}", capital(&part)),
            };
            let lod = (rng.below(5) < 2).then(|| rng.below(4));
            if let Some(lod) = lod {
                name += &match rng.below(3) {
                    0 => format!("LOD{lod}"),
                    1 => format!("_lod{lod}"),
                    _ => format!("_lod_{lod}"),
                };
            }
            let size = (rng.below(5) == 0).then(|| *rng.pick(&["2048px", "4k", "1024x1024"]));
            if let Some(size) = size {
                name += &format!("_{size}");
            }
            let (ext, type_id) = *rng.pick(&[
                ("png", types::TEXTURE),
                ("ktx2", types::TEXTURE),
                ("glb", types::SCENE),
                ("mp3", types::AUDIO),
            ]);
            let pixels = (type_id == types::TEXTURE && size.is_none())
                .then(|| *rng.pick(&[(512, 256), (4096, 4096), (1024, 2048)]));
            let id = txn.create(NewAsset {
                path: format!("{}/{}/{name}.{ext}", rng.pick(&tags), i / 4),
                type_id: type_id.into(),
                importer: ImporterMeta {
                    name: ext.into(),
                    version: 1,
                    ..Default::default()
                },
                tags: vec![tag.clone()],
                ..Default::default()
            });
            made.push(Made {
                id,
                adjective: if style < 2 { adjective } else { String::new() },
                noun,
                part,
                acronym,
                lod,
                size,
                pixels,
                ext,
                tag,
            });
        }
        // The database has no folder, so nothing is written.
        txn.commit().expect("in-memory sources");
        start = end;
    }
    for one in &made {
        if let Some((w, h)) = one.pixels {
            let px = [
                (metrics::WIDTH, w),
                (metrics::HEIGHT, h),
                (metrics::TEXTURE_PX, w.max(h)),
            ];
            db.set_metadata(
                one.id,
                px.into_iter()
                    .map(|(key, v)| (key.to_string(), SettingValue::Float(f64::from(v))))
                    .collect(),
            );
        }
    }
    Named { db, made }
}
