//! The node palette's search and ranking: fuzzy matches on title, keywords, category and docs,
//! then favourites, recent picks and what the project usually puts after the node a wire
//! comes from (`.eucalyptus/graph_usage.ron`, local only and never committed).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::types::NodeDesc;

/// Node-kind counts, pair counts, favourites and recent picks, per project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageStats {
    /// Kinds the person starred.
    #[serde(default)]
    pub favourites: BTreeSet<String>,
    /// Kinds added lately, newest first.
    #[serde(default)]
    pub recents: Vec<String>,
    /// How often each kind was added.
    #[serde(default)]
    pub kinds: BTreeMap<String, u32>,
    /// How often a kind was added on a wire from another: `(from, added)`.
    #[serde(default)]
    pub pairs: BTreeMap<String, BTreeMap<String, u32>>,
}

impl UsageStats {
    /// Where the studio keeps them in a project.
    pub const FILE: &'static str = ".eucalyptus/graph_usage.ron";
    /// How many recent picks are kept.
    pub const RECENTS: usize = 12;

    pub fn record(&mut self, after: Option<&str>, kind: &str) {
        *self.kinds.entry(kind.to_string()).or_default() += 1;
        self.recents.retain(|known| known != kind);
        self.recents.insert(0, kind.to_string());
        self.recents.truncate(Self::RECENTS);
        if let Some(after) = after {
            *self
                .pairs
                .entry(after.to_string())
                .or_default()
                .entry(kind.to_string())
                .or_default() += 1;
        }
    }

    /// Stars or unstars a kind. Returns whether it is now a favourite.
    pub fn toggle_favourite(&mut self, kind: &str) -> bool {
        if self.favourites.remove(kind) {
            false
        } else {
            self.favourites.insert(kind.to_string());
            true
        }
    }

    pub fn kind(&self, kind: &str) -> u32 {
        self.kinds.get(kind).copied().unwrap_or(0)
    }

    pub fn after(&self, after: &str, kind: &str) -> u32 {
        self.pairs
            .get(after)
            .and_then(|next| next.get(kind))
            .copied()
            .unwrap_or(0)
    }

    pub fn to_ron(&self) -> String {
        euc_reflect::to_ron(self).unwrap_or_default()
    }

    /// Reads the file's text; anything unreadable is an empty record.
    pub fn from_ron(text: &str) -> Self {
        euc_reflect::from_ron(text).unwrap_or_default()
    }
}

/// What the palette knows besides the query.
#[derive(Clone, Debug, Default)]
pub struct Context<'a> {
    pub favourites: Option<&'a BTreeSet<String>>,
    /// Newest first.
    pub recents: &'a [String],
    pub usage: Option<&'a UsageStats>,
    /// The kind of the node a wire is being dragged from.
    pub after: Option<&'a str>,
}

/// One ranked entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub kind: String,
    pub score: i64,
}

/// How well `query` matches `text`, both lower case: a substring at a word start scores
/// highest, any substring next, then the letters in order. `None` when a letter is missing.
pub fn fuzzy(query: &str, text: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    if let Some(at) = text.find(query) {
        let word_start = at == 0 || !text.as_bytes()[at - 1].is_ascii_alphanumeric();
        return Some(if word_start { 1000 } else { 800 } - at as i64);
    }
    let mut score = 500;
    let mut last: Option<usize> = None;
    let mut chars = text.char_indices();
    for wanted in query.chars() {
        let (at, _) = chars.by_ref().find(|(_, c)| *c == wanted)?;
        if let Some(last) = last {
            score -= (at - last - 1) as i64 * 4;
        }
        last = Some(at);
    }
    Some(score.max(1))
}

fn text_score(desc: &NodeDesc, query: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut total = 0;
    for word in words {
        let title = fuzzy(word, &desc.title.to_lowercase());
        let keyword = desc
            .keywords
            .iter()
            .filter_map(|k| {
                let k = k.to_lowercase();
                if k == word {
                    Some(900)
                } else if k.starts_with(word) {
                    Some(700)
                } else {
                    None
                }
            })
            .max();
        let category = desc
            .category
            .iter()
            .filter_map(|c| c.to_lowercase().contains(word).then_some(400))
            .max();
        let kind = desc.kind.to_lowercase().contains(word).then_some(350);
        let docs = desc.docs.to_lowercase().contains(word).then_some(200);
        total += [title, keyword, category, kind, docs]
            .into_iter()
            .flatten()
            .max()?;
    }
    Some(total)
}

/// The descs that match `query`, best first.
pub fn search(descs: &[&NodeDesc], query: &str, ctx: &Context<'_>) -> Vec<Hit> {
    let query = query.trim().to_lowercase();
    let mut hits: Vec<(Hit, &str, &str)> = descs
        .iter()
        .filter_map(|desc| {
            let mut score = text_score(desc, &query)?;
            if ctx.favourites.is_some_and(|f| f.contains(&desc.kind)) {
                score += 300;
            }
            if let Some(at) = ctx.recents.iter().position(|k| *k == desc.kind) {
                score += 150 - (at as i64 * 15).min(140);
            }
            if let Some(usage) = ctx.usage {
                score += i64::from(usage.kind(&desc.kind)).min(100);
                if let Some(after) = ctx.after {
                    score += (i64::from(usage.after(after, &desc.kind)) * 40).min(400);
                }
            }
            Some((
                Hit {
                    kind: desc.kind.clone(),
                    score,
                },
                desc.category.first().map_or("", String::as_str),
                desc.title.as_str(),
            ))
        })
        .collect();
    hits.sort_by(|a, b| {
        b.0.score
            .cmp(&a.0.score)
            .then_with(|| a.1.cmp(b.1))
            .then_with(|| a.2.cmp(b.2))
    });
    hits.into_iter().map(|(hit, _, _)| hit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::GraphDomainAdapter;

    fn descs() -> Vec<NodeDesc> {
        crate::math::MathAdapter::new().catalogue().to_vec()
    }

    #[test]
    fn titles_beat_keywords_beat_docs() {
        let all = descs();
        let refs: Vec<&NodeDesc> = all.iter().collect();
        let hits = search(&refs, "add", &Context::default());
        assert_eq!(hits[0].kind, "math.add", "title match first");
        let hits = search(&refs, "plus", &Context::default());
        assert_eq!(hits[0].kind, "math.add", "keyword");
        let hits = search(&refs, "magnitude", &Context::default());
        assert_eq!(hits[0].kind, "math.length");
        let hits = search(&refs, "mlt", &Context::default());
        assert_eq!(hits[0].kind, "math.multiply", "letters in order");
        assert!(search(&refs, "zzz", &Context::default()).is_empty());
    }

    #[test]
    fn favourites_recents_and_usage_after_a_kind_lift_a_match() {
        let all = descs();
        let refs: Vec<&NodeDesc> = all.iter().collect();
        let plain = search(&refs, "", &Context::default());
        assert_eq!(plain.len(), all.len());
        let mut usage = UsageStats::default();
        for _ in 0..5 {
            usage.record(Some("math.vector"), "math.length");
        }
        let ctx = Context {
            usage: Some(&usage),
            after: Some("math.vector"),
            ..Default::default()
        };
        assert_eq!(
            search(&refs, "", &ctx)[0].kind,
            "math.length",
            "suggested next node"
        );
        let favourites = BTreeSet::from(["math.round".to_string()]);
        let ctx = Context {
            favourites: Some(&favourites),
            ..Default::default()
        };
        assert_eq!(search(&refs, "", &ctx)[0].kind, "math.round");
        let recents = vec!["math.splat".to_string()];
        let ctx = Context {
            recents: &recents,
            ..Default::default()
        };
        assert_eq!(search(&refs, "", &ctx)[0].kind, "math.splat");
        assert_eq!(usage.recents, vec!["math.length".to_string()]);
        usage.toggle_favourite("math.add");
        let text = usage.to_ron();
        assert_eq!(UsageStats::from_ron(&text), usage);
        assert!(!usage.toggle_favourite("math.add") && usage.favourites.is_empty());
        assert_eq!(UsageStats::from_ron("nonsense"), UsageStats::default());
    }
}
