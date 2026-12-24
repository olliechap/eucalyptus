//! Structured queries ([`AssetQuery`]) and full-text search ([`TextIndex`]).
//!
//! The text index is in-house and in memory: BM25 over names, paths, tags, type names,
//! descriptions and extracted metadata, split into words by the asset-aware tokenizer
//! ([`crate::tokenize`]), with prefix matching on the last word for search-as-you-type. No
//! model runs here (README D13); a harness that wants semantic ranking reranks these results itself.

use std::sync::Arc;

use crate::id::AssetId;
use crate::postings::{Posting, Postings};
use crate::provenance::OriginKind;
use crate::tokenize::{plain_words, tokenize, Word};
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

/// Okapi BM25's term saturation and length weight.
const K1: f32 = 1.2;
const B: f32 = 0.75;
/// What a match is worth beside an exact one: a longer word the query's last word starts, or a
/// word of letters and digits found only in its runs.
const INEXACT: f32 = 0.7;

/// Slots and their scores, in slot order.
type Scores = Vec<(u32, f32)>;

/// Inverted index with BM25 ranking.
#[derive(Clone, Debug, Default)]
pub struct TextIndex {
    words: Postings<Arc<str>>,
}

impl TextIndex {
    /// Replaces the text indexed for `id`.
    pub fn set(&mut self, id: AssetId, text: &str) {
        let words = tokenize(text).into_iter().map(Arc::from).collect();
        self.words.set(id, words);
    }

    pub fn remove(&mut self, id: AssetId) {
        self.words.remove(id);
    }

    /// The `k` best matches for `text`, best first; ties by id. Every query word must match
    /// (the last one as a prefix). A word of letters and digits matches whole or as its runs:
    /// `lod0` finds `LOD0` first, then `lod_0`.
    pub fn search(&self, text: &str, k: usize, filter: impl Fn(AssetId) -> bool) -> Vec<Scored> {
        let mut words: Vec<(Word, bool)> = plain_words(text)
            .into_iter()
            .map(|word| (word, false))
            .collect();
        let Some(last) = words.last_mut() else {
            return Vec::new();
        };
        last.1 = true;
        // The rarest word first, so the common ones are only looked up among its matches.
        words.sort_by_cached_key(|(word, last)| self.matches(&word.whole, *last));
        let mut found: Option<Scores> = None;
        for (word, last) in &words {
            let scores = self.word_scores(word, *last, found.as_deref());
            found = Some(match found {
                Some(found) => both(&found, &scores),
                None => scores,
            });
        }
        self.words
            .ranked(found.unwrap_or_default())
            .filter(|hit| filter(hit.id))
            .take(k)
            .collect()
    }

    /// The indexed words `word` matches: itself, and with `prefix` every word it starts.
    fn terms<'a>(
        &'a self,
        word: &'a str,
        prefix: bool,
    ) -> impl Iterator<Item = (&'a Arc<str>, &'a Posting)> {
        self.words
            .from(word)
            .take_while(move |(term, _)| ***term == *word || (prefix && term.starts_with(word)))
    }

    /// Documents that match `word`, counted once for each word they match it with.
    fn matches(&self, word: &str, prefix: bool) -> usize {
        self.terms(word, prefix).map(|(_, p)| p.len()).sum()
    }

    /// Scores for a query word: whole, or every one of its runs.
    fn word_scores(&self, word: &Word, last: bool, among: Option<&[(u32, f32)]>) -> Scores {
        let whole = self.term_scores(&word.whole, last, among);
        let Some((end, runs)) = word.parts.split_last() else {
            return whole;
        };
        let mut split = self.term_scores(end, last, among);
        for run in runs {
            split = both(&split, &self.term_scores(run, false, Some(&split)));
        }
        for (_, score) in &mut split {
            *score *= INEXACT / word.parts.len() as f32;
        }
        either(&whole, &split)
    }

    /// BM25 scores for one indexed word, or with `prefix` the best of those it starts. With
    /// `among`, slots outside it may be left out.
    fn term_scores(&self, word: &str, prefix: bool, among: Option<&[(u32, f32)]>) -> Scores {
        let n = self.words.len() as f32;
        let average = (self.words.total_len() as f32 / n).max(1.0);
        let mut one = Vec::new();
        // The best score by slot, once a second word matches.
        let mut best: Vec<f32> = Vec::new();
        for (at, (term, posting)) in self.terms(word, prefix).enumerate() {
            if at == 1 {
                best = vec![0.0; self.words.slots()];
                for (slot, score) in &one {
                    best[*slot as usize] = *score;
                }
            }
            let df = posting.len() as f32;
            let idf = ((n - df + 0.5) / (df + 0.5) + 1.0).ln();
            // An exact word scores above a prefix of a longer one.
            let weight = if **term == *word { idf } else { idf * INEXACT };
            posting.entries(among).for_each(|(slot, tf)| {
                let tf = tf as f32;
                let len = self.words.doc_len(slot) as f32;
                let score = weight * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * len / average));
                if at == 0 {
                    one.push((slot, score));
                    return;
                }
                let best = &mut best[slot as usize];
                if *best == 0.0 {
                    one.push((slot, 0.0));
                }
                *best = best.max(score);
            });
        }
        if !best.is_empty() {
            one.sort_unstable_by_key(|(slot, _)| *slot);
            for (slot, score) in &mut one {
                *score = best[*slot as usize];
            }
        }
        one
    }
}

/// The slots in both, with the sum of their scores.
fn both(a: &[(u32, f32)], b: &[(u32, f32)]) -> Scores {
    let mut b = b.iter().peekable();
    a.iter()
        .filter_map(|(slot, score)| {
            while b.next_if(|(other, _)| other < slot).is_some() {}
            b.next_if(|(other, _)| other == slot)
                .map(|(_, add)| (*slot, score + add))
        })
        .collect()
}

/// The slots in either, with the better of their scores.
fn either(a: &[(u32, f32)], b: &[(u32, f32)]) -> Scores {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let mut b = b.iter().copied().peekable();
    for (slot, score) in a.iter().copied() {
        while let Some(only) = b.next_if(|(other, _)| *other < slot) {
            out.push(only);
        }
        let other = b.next_if(|(other, _)| *other == slot);
        out.push((slot, other.map_or(score, |(_, other)| score.max(other))));
    }
    out.extend(b);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn letters_and_digits_match_whole_or_split() {
        let mut index = TextIndex::default();
        index.set(AssetId(1), "box_lod_0");
        index.set(AssetId(2), "BoxLOD0");
        index.set(AssetId(3), "BoxLOD1");
        index.set(AssetId(4), "HDRBox_4K");
        let ids = |text: &str| -> Vec<u128> {
            let hits = index.search(text, 10, |_| true);
            hits.iter().map(|hit| hit.id.0).collect()
        };
        assert_eq!(ids("lod0"), [2, 1], "the joined form first");
        assert_eq!(ids("lod0 box").len(), 2);
        assert_eq!(ids("lod box").len(), 3);
        assert_eq!(ids("box lod 0").len(), 2);
        assert_eq!(ids("hdr box"), [4]);
        assert_eq!(ids("box 4k"), [4]);
        assert_eq!(ids("4 box"), [0; 0], "a size is one word");
        assert_eq!(index.search("box", 0, |_| true), []);
    }
}
