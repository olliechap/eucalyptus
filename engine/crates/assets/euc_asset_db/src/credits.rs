//! A game's `CREDITS.md`, written from the database: every third-party asset once, under its
//! author, with its licence and the page it came from. `eucalyptus-cook provenance credits`
//! writes it.

use crate::db::AssetDb;
use crate::provenance::{Origin, ProvenanceEntry};

/// The file the credits go to, at the project root.
pub const CREDITS_FILE: &str = "CREDITS.md";

/// One third-party asset in the credits.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Credit {
    /// The entry's attribution, else the source's vendor, else `Unknown author`.
    pub author: String,
    /// Content-relative path.
    pub asset: String,
    pub licence: String,
    pub source_url: String,
    /// The current bytes are an edit of the third-party bytes (by a person or an agent), so the
    /// credit comes from the latest third-party entry and the asset is listed as adapted.
    pub adapted: bool,
}

/// Every source asset with a third-party entry anywhere in its provenance, once each, sorted by
/// author ignoring case, then by the author's exact spelling, then by path. The entry for the
/// asset's current bytes gives the credit when it is third party; otherwise the latest
/// third-party entry does and the credit is marked adapted, since an edit of downloaded content
/// still owes its author the credit (CC-BY and CC-BY-SA adaptations among them). Sub-assets are
/// credited through their source.
pub fn credits(db: &AssetDb) -> Vec<Credit> {
    let mut out: Vec<Credit> = db
        .records()
        .filter(|record| record.parent.is_none())
        .filter_map(|record| {
            let asset = record.source_path.clone()?;
            let is_third_party =
                |entry: &&ProvenanceEntry| matches!(entry.origin, Origin::ThirdParty { .. });
            let current = record
                .source_hash
                .and_then(|hash| record.provenance.for_hash(hash))
                .or_else(|| record.provenance.latest())
                .filter(is_third_party);
            let (entry, adapted) = match current {
                Some(entry) => (entry, false),
                None => (
                    record
                        .provenance
                        .entries
                        .iter()
                        .rev()
                        .find(is_third_party)?,
                    true,
                ),
            };
            let Origin::ThirdParty { source_url, vendor } = &entry.origin else {
                return None;
            };
            let author = entry
                .attribution
                .clone()
                .or_else(|| vendor.clone())
                .filter(|a| !a.trim().is_empty())
                .unwrap_or_else(|| "Unknown author".into());
            Some(Credit {
                author,
                asset,
                licence: entry.licence.clone(),
                source_url: source_url.trim().to_string(),
                adapted,
            })
        })
        .collect();
    out.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    out
}

/// Author ignoring case, then the exact spelling, then the path: total, because paths are unique,
/// and authors that differ only by case sit next to each other.
fn sort_key(credit: &Credit) -> (String, &str, &str) {
    (credit.author.to_lowercase(), &credit.author, &credit.asset)
}

/// A table cell: `|` escaped, and every control character (CR and LF among them, which end a
/// line in CommonMark) replaced by a space, so a provenance string cannot break its row.
fn cell(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '|' => out.push_str("\\|"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// The credits as Markdown, in the order [`credits`] gives: a section per author, a row per
/// asset. Authors that differ only by case share one section, headed by the spelling that sorts
/// first. The same database gives the same bytes.
pub fn credits_markdown(game: &str, credits: &[Credit]) -> String {
    let mut by_author: Vec<(&str, String, Vec<&Credit>)> = Vec::new();
    for credit in credits {
        let folded = credit.author.to_lowercase();
        match by_author.last_mut() {
            Some((_, key, rows)) if *key == folded => rows.push(credit),
            _ => by_author.push((&credit.author, folded, vec![credit])),
        }
    }
    let mut md = format!(
        "# Credits\n\n{game} uses {} third-party assets by {} authors. This file is generated from the asset database by `eucalyptus-cook provenance credits`; do not edit it by hand.\n",
        credits.len(),
        by_author.len()
    );
    for (author, _, rows) in by_author {
        md.push_str(&format!(
            "\n## {}\n\n| Asset | Licence | Source |\n|---|---|---|\n",
            cell(author)
        ));
        for row in rows {
            let source = if row.source_url.is_empty() {
                "not recorded".to_string()
            } else {
                cell(&row.source_url)
            };
            let adapted = if row.adapted { " (adapted)" } else { "" };
            md.push_str(&format!(
                "| {}{adapted} | {} | {} |\n",
                cell(&row.asset),
                cell(&row.licence),
                source
            ));
        }
    }
    md
}
