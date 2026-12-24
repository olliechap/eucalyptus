//! The inverted index under full-text search ([`crate::TextIndex`]) and the fuzzy name index
//! ([`crate::fuzzy::NameIndex`]).
//!
//! Every document has a slot, and a term's postings are the slots that hold it in order. A
//! document that is set again takes a new slot at the end and its old postings are left with a
//! count of zero, so no change moves a long list; once half the slots are dead the index is
//! packed. A search adds scores up in slot order, with no map lookup per match (ADB-11).

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

use crate::id::AssetId;
use crate::search::Scored;

/// Dead slots an index may always hold.
const MIN_DEAD: usize = 1024;

/// The slots that hold one term.
#[derive(Clone, Debug, Default)]
pub(crate) struct Posting {
    /// Slot and term count, in slot order; a count of zero is a dead entry.
    entries: Vec<(u32, u32)>,
    live: u32,
}

impl Posting {
    /// Documents that hold the term.
    pub fn len(&self) -> usize {
        self.live as usize
    }

    /// The live entries (slot and term count), in slot order; with `among`, only those of its
    /// slots (sorted), or all of them when reading the list costs less than looking each up.
    pub fn entries<'a>(
        &'a self,
        among: Option<&'a [(u32, f32)]>,
    ) -> impl Iterator<Item = (u32, u32)> + 'a {
        let among = among.filter(|slots| slots.len() * 16 < self.entries.len());
        let whole: &[(u32, u32)] = match among {
            Some(_) => &[],
            None => &self.entries,
        };
        let looked_up = among.unwrap_or_default().iter().filter_map(|(slot, _)| {
            let at = self.entries.binary_search_by_key(slot, |(s, _)| *s);
            at.ok().map(|at| self.entries[at])
        });
        (whole.iter().copied().chain(looked_up)).filter(|(_, count)| *count > 0)
    }
}

#[derive(Clone, Debug)]
struct Doc<K> {
    id: AssetId,
    /// Its different terms; empty for a dead slot.
    terms: Box<[K]>,
    /// Its terms, repeats counted.
    len: u32,
}

/// An inverted index from terms to documents.
#[derive(Clone, Debug)]
pub(crate) struct Postings<K: Ord> {
    terms: BTreeMap<K, Posting>,
    by_id: BTreeMap<AssetId, u32>,
    docs: Vec<Doc<K>>,
    total_len: u64,
}

impl<K: Ord> Default for Postings<K> {
    fn default() -> Self {
        Self {
            terms: BTreeMap::new(),
            by_id: BTreeMap::new(),
            docs: Vec::new(),
            total_len: 0,
        }
    }
}

impl<K: Ord + Clone> Postings<K> {
    /// Replaces the terms of `id`; an empty list removes it.
    pub fn set(&mut self, id: AssetId, mut terms: Vec<K>) {
        terms.sort_unstable();
        // The same terms, none repeated: an asset's name when only its other text changed.
        if let Some(slot) = self.by_id.get(&id)
            && let doc = &self.docs[*slot as usize]
            && doc.len as usize == doc.terms.len()
            && *doc.terms == *terms
        {
            return;
        }
        self.remove(id);
        if terms.is_empty() {
            return;
        }
        let len = terms.len() as u32;
        let slot = self.docs.len() as u32;
        let mut unique: Vec<K> = Vec::with_capacity(terms.len());
        for run in terms.chunk_by(|a, b| a == b) {
            let posting = self.terms.entry(run[0].clone()).or_default();
            posting.entries.push((slot, run.len() as u32));
            posting.live += 1;
            unique.push(run[0].clone());
        }
        self.docs.push(Doc {
            id,
            terms: unique.into(),
            len,
        });
        self.by_id.insert(id, slot);
        self.total_len += u64::from(len);
    }

    pub fn remove(&mut self, id: AssetId) {
        let Some(slot) = self.by_id.remove(&id) else {
            return;
        };
        let doc = &mut self.docs[slot as usize];
        self.total_len -= u64::from(doc.len);
        for term in std::mem::take(&mut doc.terms) {
            let Some(posting) = self.terms.get_mut(&term) else {
                continue;
            };
            posting.live -= 1;
            if posting.live == 0 {
                self.terms.remove(&term);
            } else if let Ok(at) = posting.entries.binary_search_by_key(&slot, |(s, _)| *s) {
                posting.entries[at].1 = 0;
            }
        }
        let dead = self.docs.len() - self.by_id.len();
        if dead > MIN_DEAD.max(self.by_id.len()) {
            self.pack();
        }
    }

    /// Drops the dead slots. The live ones keep their order.
    fn pack(&mut self) {
        let mut moved = vec![0u32; self.docs.len()];
        let mut next = 0;
        for (slot, doc) in self.docs.iter().enumerate() {
            moved[slot] = next;
            next += u32::from(!doc.terms.is_empty());
        }
        for posting in self.terms.values_mut() {
            posting.entries.retain(|(_, count)| *count > 0);
            for (slot, _) in &mut posting.entries {
                *slot = moved[*slot as usize];
            }
        }
        for slot in self.by_id.values_mut() {
            *slot = moved[*slot as usize];
        }
        self.docs.retain(|doc| !doc.terms.is_empty());
    }
}

impl<K: Ord> Postings<K> {
    /// Documents in the index.
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// Slots, dead ones included: the size of an array indexed by slot.
    pub fn slots(&self) -> usize {
        self.docs.len()
    }

    /// Terms of all documents, repeats counted.
    pub fn total_len(&self) -> u64 {
        self.total_len
    }

    pub fn doc_len(&self, slot: u32) -> u32 {
        self.docs[slot as usize].len
    }

    pub fn get<Q: Ord + ?Sized>(&self, term: &Q) -> Option<&Posting>
    where
        K: Borrow<Q>,
    {
        self.terms.get(term)
    }

    /// The terms from `first` on, in order.
    pub fn from<Q: Ord + ?Sized>(&self, first: &Q) -> impl Iterator<Item = (&K, &Posting)>
    where
        K: Borrow<Q>,
    {
        use std::ops::Bound::{Included, Unbounded};
        self.terms.range::<Q, _>((Included(first), Unbounded))
    }

    /// The matches best first, ties by id. Only the matches taken are sorted.
    pub fn ranked(&self, scores: Vec<(u32, f32)>) -> impl Iterator<Item = Scored> {
        let mut heap: BinaryHeap<Ranked> = scores
            .into_iter()
            .map(|(slot, score)| {
                Ranked(Scored {
                    id: self.docs[slot as usize].id,
                    score,
                })
            })
            .collect();
        std::iter::from_fn(move || heap.pop().map(|ranked| ranked.0))
    }
}

/// Orders matches so the best is the greatest: the higher score, then the lower id.
struct Ranked(Scored);

impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .score
            .total_cmp(&other.0.score)
            .then(other.0.id.cmp(&self.0.id))
    }
}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Ranked {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seeded sets and removals agree with a map from ids to terms, through several packs.
    #[test]
    fn edits_agree_with_a_plain_map() {
        let mut index: Postings<u32> = Postings::default();
        let mut plain: BTreeMap<AssetId, Vec<u32>> = BTreeMap::new();
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let mut packs = 0;
        for step in 0..20_000 {
            let id = AssetId(u128::from(next(300)) + 1);
            let slots = index.slots();
            if next(4) == 0 {
                index.remove(id);
                plain.remove(&id);
            } else {
                let terms: Vec<u32> = (0..1 + next(6)).map(|_| next(40) as u32).collect();
                index.set(id, terms.clone());
                plain.insert(id, terms);
            }
            packs += usize::from(index.slots() < slots);
            if step % 500 != 0 {
                continue;
            }
            assert_eq!(index.len(), plain.len());
            assert_eq!(
                index.total_len(),
                plain.values().map(|t| t.len() as u64).sum::<u64>()
            );
            for term in 0..40u32 {
                let mut found = BTreeMap::new();
                let mut slots = Vec::new();
                if let Some(posting) = index.get(&term) {
                    posting.entries(None).for_each(|(slot, count)| {
                        assert_eq!(
                            index.doc_len(slot) as usize,
                            plain[&index.docs[slot as usize].id].len()
                        );
                        found.insert(index.docs[slot as usize].id, count as usize);
                        slots.push((slot, 0.0));
                    });
                    assert_eq!(posting.len(), found.len());
                    assert!(slots.is_sorted());
                    // One slot looked up gives what the whole list gives.
                    let mut one = posting.entries(Some(&slots[..1]));
                    assert!(one.any(|(slot, _)| slot == slots[0].0));
                }
                let expect: BTreeMap<AssetId, usize> = plain
                    .iter()
                    .map(|(id, terms)| (*id, terms.iter().filter(|t| **t == term).count()))
                    .filter(|(_, count)| *count > 0)
                    .collect();
                assert_eq!(found, expect, "step {step}, term {term}");
            }
        }
        assert!(packs > 3, "{packs} packs");
    }
}
