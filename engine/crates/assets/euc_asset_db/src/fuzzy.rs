//! Fuzzy name matching for the command palette (ADB-11): a trigram index over asset names.
//!
//! A name's trigrams are those of its letters and digits run together in lower case, and the
//! first one and two letters of each of its words, so `hdrsky`, `hdr sky` and `HDR_Sky` are
//! near the same name, a typo costs only the trigrams it touches, and one letter already
//! finds the words that start with it.

use crate::id::AssetId;
use crate::postings::Postings;
use crate::search::Scored;
use crate::tokenize::plain_words;

/// The least share of the query's trigrams a match has, as a ratio: 3 in 10.
const MIN_SHARED: (usize, usize) = (3, 10);

type Trigram = [char; 3];

/// The trigrams of every asset's name.
#[derive(Clone, Debug, Default)]
pub(crate) struct NameIndex {
    names: Postings<Trigram>,
}

/// The different trigrams of `text`, sorted.
fn trigrams(text: &str) -> Vec<Trigram> {
    let words = plain_words(text);
    let mut out = Vec::new();
    let mut joined: Vec<char> = Vec::new();
    for word in &words {
        let mut chars = word.whole.chars();
        if let Some(first) = chars.next() {
            out.push([' ', ' ', first]);
            if let Some(second) = chars.next() {
                out.push([' ', first, second]);
            }
        }
        joined.extend(word.whole.chars());
    }
    out.extend(joined.windows(3).map(|w| [w[0], w[1], w[2]]));
    out.sort_unstable();
    out.dedup();
    out
}

impl NameIndex {
    /// Replaces the name indexed for `id`.
    pub fn set(&mut self, id: AssetId, name: &str) {
        self.names.set(id, trigrams(name));
    }

    pub fn remove(&mut self, id: AssetId) {
        self.names.remove(id);
    }

    /// The names near `text`, best first, ties by id. A score is the mean of the share of the
    /// query's trigrams the name has and how alike the two sets are (Dice), so it is 1 for
    /// the same name and a short name beats a long one that also holds the query.
    pub fn search(&self, text: &str) -> impl Iterator<Item = Scored> {
        let query = trigrams(text);
        let mut shared = vec![0u32; self.names.slots()];
        let mut seen = Vec::new();
        for posting in query.iter().filter_map(|gram| self.names.get(gram)) {
            posting.entries(None).for_each(|(slot, _)| {
                let count = &mut shared[slot as usize];
                if *count == 0 {
                    seen.push(slot);
                }
                *count += 1;
            });
        }
        let scores = seen
            .into_iter()
            .filter_map(|slot| {
                let count = shared[slot as usize] as usize;
                if count * MIN_SHARED.1 < query.len() * MIN_SHARED.0 {
                    return None;
                }
                let held = count as f32 / query.len() as f32;
                let alike =
                    2.0 * count as f32 / (query.len() + self.names.doc_len(slot) as usize) as f32;
                Some((slot, (held + alike) / 2.0))
            })
            .collect();
        self.names.ranked(scores)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> NameIndex {
        let mut index = NameIndex::default();
        for (id, name) in [
            (1, "HDRDawnSky"),
            (2, "CraneJib_low"),
            (3, "crane_hook"),
            (4, "WaterTower"),
        ] {
            index.set(AssetId(id), name);
        }
        index
    }

    fn first(index: &NameIndex, text: &str) -> Option<u128> {
        index.search(text).next().map(|hit| hit.id.0)
    }

    #[test]
    fn typos_joined_words_and_first_letters_match() {
        let index = index();
        for (text, id) in [
            ("hdrdawnsky", 1),
            ("hdr dwn sky", 1),
            ("dawnsky", 1),
            ("cranejib", 2),
            ("crane jbi", 2),
            ("jib crane", 2),
            ("cranne hook", 3),
            ("wtaertower", 4),
            ("w", 4),
            ("to", 4),
        ] {
            assert_eq!(first(&index, text), Some(id), "{text}");
        }
        assert_eq!(first(&index, "zebra"), None);
        assert_eq!(first(&index, ""), None);
        assert_eq!(first(&index, "_/"), None);
    }

    #[test]
    fn the_same_name_scores_one_and_first() {
        let mut index = index();
        index.set(AssetId(9), "crane_hook_and_chain");
        let hits: Vec<Scored> = index.search("Crane Hook").collect();
        assert_eq!((hits[0].id, hits[0].score), (AssetId(3), 1.0));
        assert_eq!(hits[1].id, AssetId(9), "the longer name that holds it");
        index.remove(AssetId(3));
        assert_eq!(first(&index, "crane hook"), Some(9));
        index.set(AssetId(9), "renamed");
        assert_eq!(first(&index, "crane hook"), Some(2), "only crane is left");
    }
}
