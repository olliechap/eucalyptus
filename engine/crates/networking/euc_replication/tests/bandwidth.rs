//! REPL-07's bandwidth golden and staleness report (review R2 and R6): a seeded spatial scene
//! at the default byte budget, saturated, with every client's bytes a send per channel and the
//! entities sent pinned as text, and the age of what each client lacks reported by class.

mod common;

use std::fmt::Write as _;

use common::*;
use euc_ecs::Entity;

const CLIENTS: usize = 8;
const PROPS: usize = 900;
const PAWNS: usize = 100;
const SIDE: f64 = 400.0;
const WARM: u64 = 60;
const TICKS: u64 = 120;

fn spatial_builder() -> euc_replication::ReplicationRegistryBuilder {
    let mut b = builder();
    b.register_class(euc_replication::NetClassDesc::new("golden_prop", 150.0))
        .unwrap();
    b.register_class(euc_replication::NetClassDesc::new("golden_pawn", 1_000.0))
        .unwrap();
    b
}

fn origin(x: f64, z: f64) -> euc_replication::NetOrigin {
    euc_replication::NetOrigin(euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z)))
}

fn view_at(x: f64, z: f64) -> euc_replication::ViewPoint {
    euc_replication::ViewPoint {
        position: euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z)),
        direction: euc_math::Vec3::new(1.0, 0.0, 0.0),
    }
}

/// `x` in [0, side].
fn at(rng: &mut Rng, side: f64) -> f64 {
    (f64::from(rng.unit()) * 0.5 + 0.5) * side
}

/// p99 and the maximum of `ages`.
fn p99_max(ages: &mut [u64]) -> (u64, u64) {
    if ages.is_empty() {
        return (0, 0);
    }
    ages.sort_unstable();
    let p99 = ages[(ages.len() * 99).div_ceil(100) - 1];
    (p99, ages[ages.len() - 1])
}

/// What one run of the scene reports: the pinned text, and the ages by class.
struct Run {
    text: String,
    deferred: u64,
    props: Vec<u64>,
    pawns: Vec<u64>,
    near_pawns: Vec<u64>,
    /// Snapshot bytes a second summed over the clients, by component and by class (REPL-11).
    components: Vec<euc_replication::ByteCount>,
    classes: Vec<euc_replication::ByteCount>,
}

fn run() -> Run {
    let mut s = Session::with_builder(CLIENTS, |_| None, &spatial_builder());
    s.server
        .core
        .set_relevancy_mode(euc_replication::RelevancyMode::Spatial);
    s.connect_all();
    let mut rng = Rng(707);
    let (prop, pawn) = (s.class("golden_prop"), s.class("golden_pawn"));
    let mut all: Vec<Entity> = Vec::new();
    // (entity, x, z) for every pawn.
    let mut pawns: Vec<(Entity, f64, f64)> = Vec::new();
    for k in 0..PAWNS + PROPS {
        let w = &mut s.server.world;
        let e = w.spawn();
        let class = if k < PAWNS { pawn } else { prop };
        w.insert(
            e,
            euc_replication::NetReplicate {
                class,
                template: None,
            },
        )
        .unwrap();
        w.insert(e, Position { x: 0.0, y: 0.0 }).unwrap();
        w.insert(e, Pose { lean: 0.0 }).unwrap();
        let (x, z) = (at(&mut rng, SIDE), at(&mut rng, SIDE));
        w.insert(e, origin(x, z)).unwrap();
        if k < PAWNS {
            pawns.push((e, x, z));
        }
        all.push(e);
    }
    let conns: Vec<_> = (0..CLIENTS).map(|i| s.server_conn(i).unwrap()).collect();
    let mut views: Vec<(f64, f64)> = (0..CLIENTS)
        .map(|_| (at(&mut rng, SIDE), at(&mut rng, SIDE)))
        .collect();
    let mut out = Run {
        text: String::new(),
        deferred: 0,
        props: Vec::new(),
        pawns: Vec::new(),
        near_pawns: Vec::new(),
        components: Vec::new(),
        classes: Vec::new(),
    };
    for t in 0..WARM + TICKS {
        for (c, v) in conns.iter().zip(views.iter_mut()) {
            v.0 = (v.0 + f64::from(rng.unit()) * 4.0).clamp(0.0, SIDE);
            v.1 = (v.1 + f64::from(rng.unit()) * 4.0).clamp(0.0, SIDE);
            s.server.core.set_view(*c, Some(view_at(v.0, v.1)));
        }
        // Pawns move and change every tick; 300 random entities change too.
        for p in &mut pawns {
            p.1 = (p.1 + f64::from(rng.unit())).clamp(0.0, SIDE);
            p.2 = (p.2 + f64::from(rng.unit())).clamp(0.0, SIDE);
            let w = &mut s.server.world;
            w.insert(p.0, origin(p.1, p.2)).unwrap();
            w.insert(
                p.0,
                Position {
                    x: p.1 as f32,
                    y: p.2 as f32,
                },
            )
            .unwrap();
        }
        for _ in 0..300 {
            let e = all[rng.below(all.len() as u64) as usize];
            s.server
                .world
                .insert(
                    e,
                    Position {
                        x: rng.unit() * 500.0,
                        y: rng.unit() * 500.0,
                    },
                )
                .unwrap();
        }
        s.record = t >= WARM;
        s.step();
        // The scene's entities enter every view at the first tick, after the joins: a mass
        // enter, paced through catch-up (REPL-31). Steady play after it paces nothing.
        if t > 0 {
            assert_eq!(
                (s.last_send.mass_enter_paced, s.last_send.mass_enter_held),
                (0, 0),
                "tick {t}"
            );
        }
        if t < WARM {
            continue;
        }
        out.deferred += u64::from(s.last_send.budget_deferred);
        let r = &s.last_send;
        let _ = write!(
            out.text,
            "{:>3} sent {:>4} deferred {:>4} due-missed {} |",
            t - WARM,
            r.deltas + r.full_states,
            r.budget_deferred,
            r.deadline_misses
        );
        for c in &s.clients {
            let msgs = c.received.last().map_or(&[][..], |m| &m[..]);
            let bytes = |ch: euc_transport::ChannelId| -> usize {
                msgs.iter()
                    .filter(|(id, _)| *id == ch.0)
                    .map(|(_, p)| p.len())
                    .sum()
            };
            let _ = write!(
                out.text,
                " {}/{}",
                bytes(s.channels.snapshot),
                bytes(s.channels.events)
            );
        }
        out.text.push('\n');
        // What each client lacks, by class; pawns within 100 m of its view apart.
        for (i, c) in conns.iter().enumerate() {
            let v = views[i];
            let near: Vec<Option<euc_replication::NetEntity>> = pawns
                .iter()
                .filter(|p| (p.1 - v.0).hypot(p.2 - v.1) <= 100.0)
                .map(|p| s.server.core.net_entity(p.0))
                .collect();
            let pawn_nets: Vec<Option<euc_replication::NetEntity>> = pawns
                .iter()
                .map(|p| s.server.core.net_entity(p.0))
                .collect();
            s.server.core.held_ages(*c, |net, age| {
                if near.contains(&Some(net)) {
                    out.near_pawns.push(age);
                }
                if pawn_nets.contains(&Some(net)) {
                    out.pawns.push(age);
                } else {
                    out.props.push(age);
                }
            });
        }
    }
    let lines = [
        ("props", &mut out.props),
        ("pawns", &mut out.pawns),
        ("pawns within 100 m", &mut out.near_pawns),
    ]
    .map(|(name, ages)| {
        let n = ages.len();
        let (p99, max) = p99_max(ages);
        format!("{name}: {n} waiting, age p99 {p99} max {max} ticks\n")
    });
    for line in lines {
        out.text.push_str(&line);
    }
    for c in &conns {
        let stats = s.server.core.client_stats(*c).unwrap();
        sum_into(&mut out.components, &stats.bytes_by_component);
        sum_into(&mut out.classes, &stats.bytes_by_class);
    }
    out
}

fn sum_into(into: &mut Vec<euc_replication::ByteCount>, from: &[euc_replication::ByteCount]) {
    for c in from {
        match into.iter_mut().find(|i| i.name == c.name) {
            Some(i) => i.bytes += c.bytes,
            None => into.push(c.clone()),
        }
    }
    into.sort_by(|a, b| a.name.cmp(&b.name));
}

/// `kind name bytes` lines.
fn counts_text(run: &Run) -> String {
    let mut text = String::new();
    for (kind, list) in [("component", &run.components), ("class", &run.classes)] {
        for c in list {
            let _ = writeln!(text, "{kind} {} {}", c.name, c.bytes);
        }
    }
    text
}

fn parse_counts(text: &str, kind: &str) -> Vec<euc_replication::ByteCount> {
    text.lines()
        .filter_map(|l| {
            let mut parts = l.split(' ');
            (parts.next()? == kind).then_some(())?;
            Some(euc_replication::ByteCount {
                name: parts.next()?.to_string(),
                bytes: parts.next()?.parse().ok()?,
            })
        })
        .collect()
}

/// REPL-11's per-component bandwidth golden: the scene's snapshot bytes a second by component
/// and by class, summed over its clients, against `tests/golden/bandwidth_components.txt`. A
/// rise of more than 10% ([`euc_replication::GOLDEN_RISE`]), or a component or class the golden
/// lacks, fails and names it; `EUC_BLESS=1` approves it by rewriting the golden.
#[test]
fn per_component_bandwidth_golden_names_outliers() {
    let run = run();
    assert!(
        run.components
            .iter()
            .any(|c| c.name.ends_with("::Position") && c.bytes > 0),
        "no Position bytes counted: {:?}",
        run.components
    );
    assert_eq!(
        run.classes
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["golden_pawn", "golden_prop"]
    );
    let text = counts_text(&run);
    print!("{text}");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/bandwidth_components.txt");
    if std::env::var_os("EUC_BLESS").is_some_and(|v| v == "1") {
        std::fs::write(&path, &text).unwrap();
    }
    let golden = std::fs::read_to_string(&path).unwrap_or_default();
    let mut outliers = Vec::new();
    for kind in ["component", "class"] {
        outliers.extend(euc_replication::bandwidth_outliers(
            &parse_counts(&golden, kind),
            &parse_counts(&text, kind),
            euc_replication::GOLDEN_RISE,
        ));
    }
    let named: Vec<String> = outliers.iter().map(ToString::to_string).collect();
    assert!(
        named.is_empty(),
        "bandwidth outliers (run with EUC_BLESS=1 to approve): {}",
        named.join("; ")
    );
}

/// The golden: two runs give the same text, which matches `tests/golden/bandwidth.txt`
/// (`EUC_BLESS=1` rewrites it). The scene saturates the default budget, and the ages meet the
/// spec's staleness rows: anything relevant 1 s (60 ticks) hard, as every class's `min_hz` is 1;
/// pawns within 100 m within 2 sends hard.
#[test]
fn bandwidth_golden() {
    let mut first = run();
    let second = run();
    assert_eq!(first.text, second.text, "the scene is not deterministic");
    print!("{}", first.text);
    assert!(
        first.deferred > 0,
        "the scene does not saturate the default budget"
    );
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/bandwidth.txt");
    if std::env::var_os("EUC_BLESS").is_some_and(|v| v == "1") {
        std::fs::write(&path, &first.text).unwrap();
    }
    let golden = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(first.text == golden, "run with EUC_BLESS=1 to bless");
    let (_, props_max) = p99_max(&mut first.props);
    let (_, pawns_max) = p99_max(&mut first.pawns);
    let (_, near_max) = p99_max(&mut first.near_pawns);
    assert!(
        props_max <= 61 && pawns_max <= 61,
        "an entity waited over 1 s"
    );
    assert!(near_max <= 2, "a pawn within 100 m waited {near_max} ticks");
}
