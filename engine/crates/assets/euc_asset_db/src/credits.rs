//! A game's `CREDITS.md`, written from the database: every third-party asset once, under its
//! author, with its licence and the page it came from. `eucalyptus-cook provenance credits`
//! writes it.

use crate::db::AssetDb;
use crate::provenance::Origin;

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
}

/// Every source asset whose provenance is third party, once each, sorted by author (ignoring
/// case) and then path. An asset's entry for its current bytes is used, else its latest entry; sub-assets are
/// credited through their source.
pub fn credits(db: &AssetDb) -> Vec<Credit> {
    let mut out: Vec<Credit> = db
        .records()
        .filter(|record| record.parent.is_none())
        .filter_map(|record| {
            let asset = record.source_path.clone()?;
            let entry = record
                .source_hash
                .and_then(|hash| record.provenance.for_hash(hash))
                .or_else(|| record.provenance.latest())?;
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
            })
        })
        .collect();
    out.sort_by(|a, b| {
        (a.author.to_lowercase(), &a.asset).cmp(&(b.author.to_lowercase(), &b.asset))
    });
    out
}

/// The credits as Markdown, in the order [`credits`] gives: a section per author, a row per
/// asset. The same database gives
/// the same bytes.
pub fn credits_markdown(game: &str, credits: &[Credit]) -> String {
    let cell = |text: &str| text.replace('|', "\\|").replace('\n', " ");
    let mut by_author: Vec<(&str, Vec<&Credit>)> = Vec::new();
    for credit in credits {
        match by_author.last_mut() {
            Some((author, rows)) if *author == credit.author => rows.push(credit),
            _ => by_author.push((&credit.author, vec![credit])),
        }
    }
    let mut md = format!(
        "# Credits\n\n{game} uses {} third-party assets by {} authors. This file is generated from the asset database by `eucalyptus-cook provenance credits`; do not edit it by hand.\n",
        credits.len(),
        by_author.len()
    );
    for (author, rows) in by_author {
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
            md.push_str(&format!(
                "| {} | {} | {} |\n",
                cell(&row.asset),
                cell(&row.licence),
                source
            ));
        }
    }
    md
}
