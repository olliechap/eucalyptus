//! Structured queries ([`AssetQuery`]) and full-text search ([`TextIndex`]).
//!
//! The text index is in-house and in memory: BM25 over names, paths, tags, type names and
//! descriptions, with prefix matching on the last word for search-as-you-type. No model runs
//! here (README D13); a harness that wants semantic ranking reranks these results itself.

use std::collections::{BTreeMap, BTreeSet};

use crate::id::AssetId;
use crate::provenance::OriginKind;
use crate::validate::Severity;

/// Filters for [`crate::AssetDb::query`]. Empty fields do not filter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssetQuery {
    /// Any of these type names.
    pub types: Vec<String>,
    /// Every one of these tags.
    pub tags_all: Vec<String>,
    /// At least one of these tags.
    pub tags_any: Vec<String>,
    /// Display path starts with this.
    pub path_prefix: Option<String>,
    /// Name or display path contains this, ignoring case.
    pub name_contains: Option<String>,
    /// The newest provenance entry has this origin (sub-assets use their parent's).
    pub origin: Option<OriginKind>,
    /// At least one stored validation result of at least this severity.
    pub validation: Option<Severity>,
    /// Assets that reference this one.
    pub references: Option<AssetId>,
    /// Assets this one references.
    pub referenced_by: Option<AssetId>,
    /// Skip this many matches.
    pub offset: usize,
    /// At most this many items; 0 means all.
    pub limit: usize,
}

/// One page of a query, sorted by display path.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryPage {
    pub items: Vec<AssetId>,
    pub total: usize,
    /// The `offset` of the next page, when there is one.
    pub next_offset: Option<usize>,
}

/// A full-text match.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scored {
    pub id: AssetId,
    pub score: f32,
}

/// Lower-case words of letters and digits. Splits paths, `snake_case` and `camelCase`.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut prev_lower = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if c.is_uppercase() && prev_lower && !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
            word.extend(c.to_lowercase());
        } else {
            prev_lower = false;
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Inverted index with BM25 ranking.
#[derive(Clone, Debug, Default)]
pub struct TextIndex {
    /// word -> (asset -> term frequency)
    postings: BTreeMap<String, BTreeMap<AssetId, u32>>,
    /// asset -> (its words, document length)
    docs: BTreeMap<AssetId, (BTreeSet<String>, u32)>,
    total_len: u64,
}

impl TextIndex {
    /// Replaces the text indexed for `id`.
    pub fn set(&mut self, id: AssetId, text: &str) {
        self.remove(id);
        let words = tokenize(text);
        if words.is_empty() {
            return;
        }
        let len = words.len() as u32;
        let mut unique = BTreeSet::new();
        for word in words {
            *self
                .postings
                .entry(word.clone())
                .or_default()
                .entry(id)
                .or_default() += 1;
            unique.insert(word);
        }
        self.total_len += u64::from(len);
        self.docs.insert(id, (unique, len));
    }

    pub fn remove(&mut self, id: AssetId) {
        let Some((words, len)) = self.docs.remove(&id) else {
            return;
        };
        self.total_len -= u64::from(len);
        for word in words {
            if let Some(posting) = self.postings.get_mut(&word) {
                posting.remove(&id);
                if posting.is_empty() {
                    self.postings.remove(&word);
                }
            }
        }
    }

    /// The `k` best matches for `text`, best first; ties by id. Every query word must match
    /// (the last one as a prefix).
    pub fn search(&self, text: &str, k: usize, filter: impl Fn(AssetId) -> bool) -> Vec<Scored> {
        let words = tokenize(text);
        if words.is_empty() || self.docs.is_empty() {
            return Vec::new();
        }
        let n = self.docs.len() as f32;
        let avg = (self.total_len as f32 / n).max(1.0);
        let (k1, b) = (1.2f32, 0.75f32);
        let mut scores: BTreeMap<AssetId, f32> = BTreeMap::new();
        for (index, word) in words.iter().enumerate() {
            let last = index + 1 == words.len();
            let mut matched: BTreeMap<AssetId, f32> = BTreeMap::new();
            let terms: Vec<(&String, &BTreeMap<AssetId, u32>)> = if last {
                self.postings
                    .range(word.clone()..)
                    .take_while(|(term, _)| term.starts_with(word.as_str()))
                    .collect()
            } else {
                self.postings.get_key_value(word).into_iter().collect()
            };
            for (term, posting) in terms {
                let df = posting.len() as f32;
                let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
                // An exact word scores above a prefix of a longer one.
                let exact = if term == word { 1.0 } else { 0.7 };
                for (id, tf) in posting {
                    let len = self.docs.get(id).map(|(_, len)| *len).unwrap_or(1) as f32;
                    let tf = *tf as f32;
                    let score = idf * tf * (k1 + 1.0) / (tf + k1 * (1.0 - b + b * len / avg));
                    let entry = matched.entry(*id).or_default();
                    *entry = entry.max(score * exact);
                }
            }
            if index == 0 {
                scores = matched;
            } else {
                scores.retain(|id, score| match matched.get(id) {
                    Some(add) => {
                        *score += add;
                        true
                    }
                    None => false,
                });
            }
        }
        let mut out: Vec<Scored> = scores
            .into_iter()
            .filter(|(id, _)| filter(*id))
            .map(|(id, score)| Scored { id, score })
            .collect();
        out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
        out.truncate(k);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_splits_paths_and_cases() {
        assert_eq!(
            tokenize("art/CraneJib_low.v2.glb"),
            ["art", "crane", "jib", "low", "v2", "glb"]
        );
    }

    #[test]
    fn bm25_ranks_and_prefix_matches() {
        let mut index = TextIndex::default();
        index.set(AssetId(1), "props/crane_jib.glb euc.scene crane steel");
        index.set(AssetId(2), "props/crane_hook.glb euc.scene crane crane");
        index.set(AssetId(3), "sfx/splash.wav euc.audio water");
        let found = index.search("crane", 10, |_| true);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].id, AssetId(2), "two mentions rank first");
        assert_eq!(
            index.search("crane ji", 10, |_| true)[0].id,
            AssetId(1),
            "prefix on the last word"
        );
        assert!(index.search("crane water", 10, |_| true).is_empty());
        assert_eq!(index.search("spla", 10, |_| true)[0].id, AssetId(3));
        assert!(index.search("crane", 10, |id| id != AssetId(2))[0].id == AssetId(1));
        index.remove(AssetId(3));
        assert!(index.search("splash", 10, |_| true).is_empty());
        index.set(AssetId(1), "renamed");
        assert_eq!(index.search("crane", 10, |_| true).len(), 1);
    }
}
