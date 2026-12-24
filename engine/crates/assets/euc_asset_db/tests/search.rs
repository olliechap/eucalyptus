//! Asset search on a corpus of generated names (ADB-11): the labelled query sets behind the
//! module spec's search-quality row, and `bench_search_text` on a million records
//! (`#[ignore]`d; `--release`).

#[path = "support/named.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::{AssetId, AssetQuery, Scored};
use support::{named, Made, Named, Rng};

const SEED: u64 = 0x0adb_0011;
/// The labelled corpus.
const SMALL: usize = 20_000;
/// Labelled queries in each set (module spec, Testing: 500).
const QUERIES: usize = 500;
/// The spec's floor for text search.
const MIN_NDCG: f64 = 0.8;

/// Normalised discounted cumulative gain of the first ten hits, each right or wrong.
fn ndcg_at_10(hits: &[Scored], right: &BTreeSet<AssetId>) -> f64 {
    let gain = |at: usize| 1.0 / (at as f64 + 2.0).log2();
    let got: f64 = (hits.iter().take(10).enumerate())
        .filter(|(_, hit)| right.contains(&hit.id))
        .map(|(at, _)| gain(at))
        .sum();
    let ideal: f64 = (0..right.len().min(10)).map(gain).sum();
    got / ideal
}

/// One labelled query: its kind, its text, and which assets are right.
type Labelled = (&'static str, String, Box<dyn Fn(&Made) -> bool>);

/// The `i`th labelled query, about an asset the corpus holds.
fn labelled(corpus: &Named, rng: &mut Rng, i: usize) -> Labelled {
    let mut about = |wanted: &dyn Fn(&Made) -> bool| loop {
        let one = rng.pick(&corpus.made);
        if wanted(one) {
            return one.clone();
        }
    };
    match i % 8 {
        0 => {
            let one = about(&|m| !m.adjective.is_empty());
            let text = format!("{} {}", one.adjective, one.noun);
            let right = move |m: &Made| m.adjective == one.adjective && m.noun == one.noun;
            ("words", text, Box::new(right))
        }
        1 => {
            let one = about(&|m| m.acronym.is_some());
            let acronym = one.acronym.clone().unwrap_or_default().to_lowercase();
            let text = format!("{acronym} {}", one.noun);
            let right = move |m: &Made| m.acronym == one.acronym && m.noun == one.noun;
            ("acronym", text, Box::new(right))
        }
        2 => {
            let one = about(&|m| m.lod.is_some());
            let lod = one.lod.unwrap_or_default();
            let text = format!("{} lod{lod}", one.noun);
            let right = move |m: &Made| m.lod == one.lod && m.noun == one.noun;
            ("joined digits", text, Box::new(right))
        }
        3 => {
            let one = about(&|m| m.lod.is_some());
            let lod = one.lod.unwrap_or_default();
            let text = format!("lod {lod} {}", one.noun);
            let right = move |m: &Made| m.lod == one.lod && m.noun == one.noun;
            ("split digits", text, Box::new(right))
        }
        4 => {
            let one = about(&|m| m.size.is_some());
            let size = one.size.unwrap_or_default();
            let text = format!("{size} {}", one.noun);
            // 4k is also what a 4,096-pixel texture's metadata says.
            let right = move |m: &Made| {
                m.noun == one.noun
                    && (m.size == Some(size) || (size == "4k" && m.pixels == Some((4096, 4096))))
            };
            ("size", text, Box::new(right))
        }
        5 => {
            let one = about(&|m| m.ext.ends_with(['2', '3']));
            let text = format!("{}.{}", one.noun, one.ext);
            let right = move |m: &Made| m.noun == one.noun && m.ext == one.ext;
            ("extension", text, Box::new(right))
        }
        6 => {
            let one = about(&|m| m.pixels.is_some());
            let (w, h) = one.pixels.unwrap_or_default();
            let text = format!("{} {w}x{h}", one.noun);
            let right = move |m: &Made| m.noun == one.noun && m.pixels == one.pixels;
            ("metadata", text, Box::new(right))
        }
        _ => {
            let one = about(&|_| true);
            let typed = one.noun[..one.noun.len() - 1].to_string();
            let text = format!("{} {typed}", one.tag);
            let right = move |m: &Made| m.tag == one.tag && m.noun.starts_with(&typed);
            ("as you type", text, Box::new(right))
        }
    }
}

/// Mean nDCG@10 by kind of query, printed.
fn report(what: &str, scores: &BTreeMap<&str, Vec<f64>>) -> BTreeMap<String, f64> {
    let mean = |list: &[f64]| list.iter().sum::<f64>() / list.len() as f64;
    let all: Vec<f64> = scores.values().flatten().copied().collect();
    let mut means: BTreeMap<String, f64> = scores
        .iter()
        .map(|(kind, list)| (kind.to_string(), mean(list)))
        .collect();
    means.insert("all".into(), mean(&all));
    println!("{what}: nDCG@10 {means:.3?} over {} queries", all.len());
    means
}

/// Every kind of query the tokenizer was built for reaches the spec's floor, not only the mean.
#[test]
fn text_search_answers_the_labelled_queries() {
    let corpus = named(SMALL, SEED);
    let mut rng = Rng::new(500);
    let mut scores: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for i in 0..QUERIES {
        let (kind, text, is_right) = labelled(&corpus, &mut rng, i);
        let right = (corpus.made.iter().filter(|m| is_right(m)).map(|m| m.id)).collect();
        let hits = corpus.db.search_text(&text, &AssetQuery::default(), 10);
        scores
            .entry(kind)
            .or_default()
            .push(ndcg_at_10(&hits, &right));
    }
    for (kind, score) in report("text", &scores) {
        assert!(score >= MIN_NDCG, "{kind}: {score}");
    }
}

/// `text` with one typing mistake after its first letter.
fn mistyped(rng: &mut Rng, text: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    let at = 1 + rng.below(chars.len() - 2);
    match rng.below(4) {
        0 => drop(chars.remove(at)),
        1 => chars.swap(at, at + 1),
        2 => chars.insert(at, chars[at]),
        _ => chars[at] = 'z',
    }
    chars.into_iter().collect()
}

#[test]
fn fuzzy_search_finds_mistyped_names() {
    let corpus = named(SMALL, SEED);
    let mut rng = Rng::new(501);
    let mut scores: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for i in 0..QUERIES {
        let one = rng.pick(&corpus.made).clone();
        let (kind, typed) = match i % 3 {
            0 => ("joined", format!("{}{}", one.noun, one.part)),
            1 => ("one mistake", format!("{} {}", one.noun, one.part)),
            _ => ("one mistake, swapped", format!("{} {}", one.part, one.noun)),
        };
        let typed = match i % 3 {
            0 => typed,
            _ => mistyped(&mut rng, &typed),
        };
        let right = (corpus.made.iter())
            .filter(|m| m.noun == one.noun && m.part == one.part)
            .map(|m| m.id)
            .collect();
        let hits = corpus.db.search_fuzzy(&typed, &AssetQuery::default(), 10);
        scores
            .entry(kind)
            .or_default()
            .push(ndcg_at_10(&hits, &right));
    }
    for (kind, score) in report("fuzzy", &scores) {
        assert!(score >= MIN_NDCG, "{kind}: {score}");
    }
}

/// Wall time of `body` in milliseconds.
#[allow(clippy::disallowed_methods)] // Times a bench on the wall clock; not sim code.
fn timed_ms<T>(body: impl FnOnce() -> T) -> (T, f64) {
    let started = std::time::Instant::now();
    let out = std::hint::black_box(body());
    (out, started.elapsed().as_secs_f64() * 1e3)
}

/// `bench_search_text`: the 50 best matches for a query over 1,000,000 records, as the mean ms
/// of 60 queries a sample: words of a name, one word, a tag and an extension, a level of
/// detail, three letters of a word, and a size. Also prints, unrecorded, the slowest of them,
/// words nearly every asset has, and the same queries through the fuzzy search. Needs about
/// 3 GB.
#[test]
#[ignore = "a benchmark; about 3 GB"]
fn bench_search_text() {
    let _alone = euc_verify_harness::bench::exclusive();
    let (corpus, ms) = timed_ms(|| named(1_000_000, SEED));
    println!("1M records built in {:.1} s", ms / 1e3);
    let mut rng = Rng::new(60);
    let queries: Vec<String> = (0..60)
        .map(|i| {
            let one = rng.pick(&corpus.made);
            match i % 6 {
                0 => format!("{} {}", one.noun, one.part),
                1 => one.noun.clone(),
                2 => format!("{} {}", one.tag, one.ext),
                3 => format!("{} lod0", one.noun),
                4 => one.part[..3].to_string(),
                _ => format!("{} 2048px", one.part),
            }
        })
        .collect();
    let all = AssetQuery::default();
    let text = |q: &str| {
        let hits = std::hint::black_box(corpus.db.search_text(q, &all, 50));
        assert!(!hits.is_empty(), "{q}");
    };
    let fuzzy = |q: &str| drop(std::hint::black_box(corpus.db.search_fuzzy(q, &all, 50)));
    for (name, search) in [("text", &text as &dyn Fn(&str)), ("fuzzy", &fuzzy)] {
        let times: Vec<f64> = queries.iter().map(|q| timed_ms(|| search(q)).1).collect();
        let slowest = (0..times.len())
            .max_by(|a, b| times[*a].total_cmp(&times[*b]))
            .expect("60 queries");
        println!(
            "{name}: mean {:.2} ms, slowest {:.2} ms (`{}`)",
            times.iter().sum::<f64>() / times.len() as f64,
            times[slowest],
            queries[slowest]
        );
        for q in ["euc", "euc texture", "png"] {
            println!("{name}: `{q}` {:.2} ms", timed_ms(|| search(q)).1);
        }
    }
    let samples: Vec<f64> = (0..euc_verify_harness::bench::sample_count())
        .map(|_| timed_ms(|| queries.iter().for_each(|q| text(q))).1 / queries.len() as f64)
        .collect();
    euc_verify_harness::bench::record(
        &format!("{}::bench_search_text", env!("CARGO_PKG_NAME")),
        "ms",
        &samples,
    );
}
